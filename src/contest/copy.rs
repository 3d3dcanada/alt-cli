//! A private copy of a project for one contestant.
//!
//! The whole folder is copied, installed packages and settings included, so that
//! the copy builds and runs like the project. What another program can make again
//! is left out. Nothing in a copy leads back to the project: files are never hard
//! links, links into the project point into the copy, and git cannot push from it.
use super::place::{Place, within_copy};
use crate::models::Cancel;
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::atomic::Ordering,
};

const FILES: usize = 200_000;
const BYTES: u64 = 4 << 30;
/// Room that stays free on the disk.
const RESERVE: u64 = 1 << 30;
/// An address no program answers. Git shows it when it refuses.
const PUSH_OFF: &str = "alt-contest-copy://push-is-off/";

enum Kind {
    Folder(fs::Permissions),
    File,
    Link(PathBuf),
}
/// What a copy will hold. Looked up once, used for every contestant.
pub struct Plan {
    pub place: Place,
    entries: Vec<(PathBuf, Kind)>,
    pub files: usize,
    pub bytes: u64,
    /// Places Alt could not read, so no copy has them.
    pub unread: Vec<String>,
}

fn cancelled(cancel: &Cancel) -> Result<()> {
    ensure!(!cancel.load(Ordering::Relaxed), "Stopped while copying");
    Ok(())
}
pub fn size(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} KB", bytes.div_ceil(1000)),
        1_000_000..1_000_000_000 => format!("{} MB", bytes / 1_000_000),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

/// The path with `.` and `..` worked out, without asking the disk.
pub(super) fn plain(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            part => out.push(part),
        }
    }
    out
}

/// Made again by whoever needs it. A Python environment is not, although some
/// tools mark it as a cache too.
fn disposable(folder: &Path, name: &str) -> bool {
    matches!(name, "__pycache__" | ".pytest_cache" | ".mypy_cache")
        || name == "target" && folder.with_file_name("Cargo.toml").is_file()
        || folder.join("CACHEDIR.TAG").is_file() && !folder.join("pyvenv.cfg").is_file()
}

/// Look at the project once: what to copy, how much, and whether it is too much.
pub fn plan(project: &Path, data: &Path, cancel: &Cancel) -> Result<Plan> {
    let place = Place::new(project)?;
    let root = place.root.clone();
    let data = data.canonicalize()?;
    ensure!(
        data != root,
        "This folder holds Alt's own data; choose a project folder"
    );
    let mut plan = Plan {
        place,
        entries: Vec::new(),
        files: 0,
        bytes: 0,
        unread: Vec::new(),
    };
    let mut sizes: BTreeMap<String, (u64, usize)> = BTreeMap::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        cancelled(cancel)?;
        let Ok(listing) = fs::read_dir(root.join(&folder)) else {
            plan.unread.push(folder.display().to_string());
            continue;
        };
        for entry in listing {
            let entry = entry?;
            let name = entry.file_name();
            let text = name.to_string_lossy();
            let (rel, from) = (folder.join(&name), entry.path());
            let Ok(meta) = entry.metadata() else {
                continue; // Gone since the folder was listed.
            };
            let kind = meta.file_type();
            if kind.is_symlink() {
                let Ok(target) = fs::read_link(&from) else {
                    continue;
                };
                plan.entries.push((rel, Kind::Link(target)));
            } else if kind.is_dir() {
                let of_git = folder.ends_with(".git") && text == "worktrees";
                if from == data || of_git || disposable(&from, &text) {
                    continue;
                }
                plan.entries
                    .push((rel.clone(), Kind::Folder(meta.permissions())));
                folders.push(rel);
            } else if kind.is_file() {
                // A lock would stop git in the copy for good. A `.git` file leads
                // to a repository elsewhere, which a copy must not touch.
                let git = folder.components().any(|c| c.as_os_str() == ".git");
                if git && text.ends_with(".lock") || text == ".git" && !stays(&root, &from) {
                    continue;
                }
                if !readable(&from, &meta) {
                    plan.unread.push(rel.display().to_string());
                    continue;
                }
                plan.files += 1;
                plan.bytes += meta.len();
                let first = rel
                    .components()
                    .next()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .filter(|_| !folder.as_os_str().is_empty())
                    .unwrap_or_else(|| "single files".into());
                let of = sizes.entry(first).or_default();
                *of = (of.0 + meta.len(), of.1 + 1);
                plan.entries.push((rel, Kind::File));
            }
        }
        // Enough to say which folder it is, without reading a whole disk.
        if plan.files > FILES * 4 {
            break;
        }
    }
    if plan.files > FILES || plan.bytes > BYTES {
        let many = plan.files > FILES;
        let largest = sizes
            .iter()
            .max_by_key(|(_, (bytes, files))| if many { *files as u64 } else { *bytes });
        let (name, (bytes, files)) = largest.context("Nothing to copy")?;
        bail!(
            "This project is too large to copy for each source: {} in {} files. Most of it is {name} ({}, {files} files). A copy can hold {} and {FILES} files",
            size(plan.bytes),
            plan.files,
            size(*bytes),
            size(BYTES)
        );
    }
    Ok(plan)
}

/// Only a file that not everybody may read has to be tried.
fn readable(file: &Path, meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o444 == 0o444 {
            return true;
        }
    }
    let _ = meta;
    !fs::File::open(file).is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
}

/// Whether a `.git` file (a submodule's) names a folder inside the project by a
/// relative path, so that it means the copy's own once copied.
fn stays(root: &Path, file: &Path) -> bool {
    let Ok(text) = fs::read_to_string(file) else {
        return false;
    };
    let Some(target) = text.trim().strip_prefix("gitdir:").map(str::trim) else {
        return false;
    };
    let folder = file.parent().unwrap_or(root);
    Path::new(target).is_relative() && plain(&folder.join(target)).starts_with(root)
}

impl Plan {
    /// Whether `count` copies fit on the disk that holds `folder`.
    pub fn room(&self, folder: &Path, count: usize) -> Result<()> {
        let free = fs2::available_space(folder)?;
        let wanted = self.bytes.saturating_mul(count as u64);
        ensure!(
            free >= wanted.saturating_add(RESERVE),
            "{count} copies of this project need {} and the disk has {} free. Tick fewer sources or make room",
            size(wanted),
            size(free)
        );
        Ok(())
    }

    /// Make one copy. `to` must not exist yet; its folder is private.
    pub fn copy(&self, to: &Path, cancel: &Cancel) -> Result<()> {
        ensure!(!to.exists(), "That copy exists already");
        crate::config::private_dir(to.parent().context("Copy folder")?)?;
        fs::create_dir(to)?;
        let to = &to.canonicalize()?;
        let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
        for (at, (rel, kind)) in self.entries.iter().enumerate() {
            if at % 256 == 0 {
                cancelled(cancel)?;
            }
            let (from, dest) = (self.place.root.join(rel), to.join(rel));
            let result = match kind {
                Kind::Folder(_) => fs::create_dir(&dest),
                Kind::File => copy_file(&from, &dest),
                Kind::Link(target) => link(&self.leads(rel, target, to), &dest),
            };
            match result {
                Err(e) if gone(&e) => {} // Removed while Alt was copying.
                result => result.with_context(|| format!("Could not copy {}", rel.display()))?,
            }
        }
        for (rel, _) in &self.entries {
            let name = rel.file_name().unwrap_or_default();
            if name == "config" && to.join(rel).with_file_name("HEAD").is_file() {
                close_git(&self.place, to, &to.join(rel))?;
            } else if name == "pyvenv.cfg" {
                move_python(&self.place, to, to.join(rel).parent().unwrap_or(to));
            }
        }
        // Last: a folder may forbid writing into it.
        for (rel, kind) in self.entries.iter().rev() {
            if let Kind::Folder(permissions) = kind {
                let _ = fs::set_permissions(to.join(rel), permissions.clone());
            }
        }
        Ok(())
    }

    /// Where a link leads in the copy. One that stays in the project stays in the
    /// copy; one that leaves it keeps leading to the same place.
    fn leads(&self, rel: &Path, target: &Path, to: &Path) -> PathBuf {
        let from = self.place.root.join(rel);
        let whole = plain(&from.parent().unwrap_or(&self.place.root).join(target));
        if target.is_relative() && whole.starts_with(&self.place.root) {
            return target.into();
        }
        match self.place.within(&whole) {
            Some(inside) => within_copy(to, &inside),
            None => whole,
        }
    }
}

fn copy_file(from: &Path, to: &Path) -> std::io::Result<()> {
    // Shares the blocks where the disk can, and copies the permissions too.
    fs::copy(from, to)?;
    // Build tools compare times to decide what to make again.
    if let Ok(time) = fs::metadata(from).and_then(|m| m.modified()) {
        let _ = fs::File::open(to).and_then(|f| f.set_modified(time));
    }
    Ok(())
}
#[cfg(unix)]
fn link(target: &Path, at: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}
#[cfg(not(unix))]
fn link(_: &Path, _: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Keep a copy's git to the copy: no push reaches a server, and no setting names
/// the project's own folder. A guard against accidents; commands are still asked.
fn close_git(place: &Place, copy: &Path, config: &Path) -> Result<()> {
    let folder = config.parent().context("Git folder")?;
    let git = |args: &[&str]| -> Result<Option<String>> {
        let out = std::process::Command::new("git")
            .args(["config", "--file"])
            .arg(config)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()?;
        Ok(out
            .status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned()))
    };
    let close = || -> Result<()> {
        if let Some(tree) = git(&["--get", "core.worktree"])? {
            let tree = Path::new(tree.trim());
            if let Some(inside) = tree.is_absolute().then(|| place.within(tree)).flatten() {
                let tree = copy.join(inside).display().to_string();
                git(&["core.worktree", &tree])?.context("git kept its folder")?;
            } else if tree.is_absolute() {
                git(&["--unset-all", "core.worktree"])?.context("git kept its folder")?;
            }
        }
        let rule = format!("url.{PUSH_OFF}.pushInsteadOf");
        git(&["--add", &rule, ""])?.context("git kept its push address")?;
        // An address of its own for pushing is not rewritten by that rule.
        let remotes = git(&["--name-only", "--get-regexp", r"^remote\..*\.url$"])?;
        for remote in remotes.iter().flat_map(|r| r.lines()) {
            let push = format!("{}.pushurl", remote.trim_end_matches(".url"));
            git(&["--replace-all", &push, PUSH_OFF])?.context("git kept its push address")?;
        }
        outbid(folder, config)
    };
    let Err(error) = close() else {
        return Ok(());
    };
    if error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return Ok(()); // Without git nothing can push either.
    }
    // Better no history than one that can reach the outside.
    ensure!(folder.starts_with(copy), "Git folder outside the copy");
    fs::remove_dir_all(folder)
        .with_context(|| format!("The copy's git settings could not be closed: {error:#}"))
}

/// Git follows the longest rule for a push address, so one in the user's own
/// settings would win over Alt's. Each of those gets one letter more here.
fn outbid(folder: &Path, config: &Path) -> Result<()> {
    let out = std::process::Command::new("git")
        .arg("--git-dir")
        .arg(folder)
        .args(["config", "-z", "--get-regexp", r"^url\..*\.pushinsteadof$"])
        .stdin(Stdio::null())
        .output()?;
    let mut rules = String::new();
    for rule in String::from_utf8_lossy(&out.stdout).split('\0') {
        let Some((key, address)) = rule.split_once('\n') else {
            continue;
        };
        if key.contains(PUSH_OFF) {
            continue;
        }
        let address = address.replace('\\', "\\\\").replace('"', "\\\"");
        let next = ('a'..='z').chain('A'..='Z').chain('0'..='9');
        for c in next.chain("/._-~%@:[".chars()) {
            rules.push_str(&format!("\tpushInsteadOf = \"{address}{c}\"\n"));
        }
    }
    if !rules.is_empty() {
        use std::io::Write;
        let mut file = fs::OpenOptions::new().append(true).open(config)?;
        write!(file, "\n[url \"{PUSH_OFF}\"]\n{rules}")?;
    }
    Ok(())
}

/// A Python environment names its own folder in small text files. Left alone, a
/// check in the copy would import the project's code instead of the copy's.
fn move_python(place: &Place, copy: &Path, env: &Path) {
    let mut files = vec![env.join("pyvenv.cfg")];
    let list = |folder: &Path| -> Vec<PathBuf> {
        fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect()
    };
    files.extend(list(&env.join("bin")));
    for version in list(&env.join("lib")) {
        files.extend(
            list(&version.join("site-packages"))
                .into_iter()
                .filter(|f| {
                    let name = f.file_name().unwrap_or_default().to_string_lossy();
                    name.ends_with(".pth")
                        || name.ends_with(".egg-link")
                        || name.starts_with("__editable__")
                }),
        );
    }
    for file in files {
        let small = fs::symlink_metadata(&file).is_ok_and(|m| m.is_file() && m.len() < 1024 * 1024);
        let Some(text) = small.then(|| fs::read_to_string(&file).ok()).flatten() else {
            continue;
        };
        let new: String = text
            .split_inclusive('\n')
            .map(|line| {
                let end = line.trim_end_matches(['\r', '\n']).len();
                place.moved(&line[..end], copy) + &line[end..]
            })
            .collect();
        if new != text {
            let _ = fs::write(&file, new);
        }
    }
}

/// Delete a copy. Folders that forbid writing are opened first.
pub fn remove(folder: &Path) -> Result<()> {
    if !folder.exists() {
        return Ok(());
    }
    if fs::remove_dir_all(folder).is_ok() {
        return Ok(());
    }
    // What belongs to somebody else must not keep the rest.
    let mut folders = vec![folder.to_owned()];
    let mut at = 0;
    while let Some(here) = folders.get(at).cloned() {
        at += 1;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&here, fs::Permissions::from_mode(0o700));
        }
        for entry in fs::read_dir(&here).into_iter().flatten().flatten() {
            // A link's own type: never follow one out of the copy.
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                folders.push(entry.path());
            } else {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    for here in folders.iter().rev() {
        let _ = fs::remove_dir(here);
    }
    ensure!(!folder.exists(), "Could not delete {}", folder.display());
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::sync::{Arc, atomic::AtomicBool};

    struct Desk {
        _root: tempfile::TempDir,
        project: PathBuf,
        data: PathBuf,
    }
    impl Desk {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let base = root.path().canonicalize().unwrap();
            let (project, data) = (base.join("work/app"), base.join("data"));
            fs::create_dir_all(&project).unwrap();
            fs::create_dir_all(&data).unwrap();
            Self {
                _root: root,
                project,
                data,
            }
        }
        fn write(&self, path: &str, text: &str) -> PathBuf {
            let path = self.project.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        }
        fn plan(&self) -> Result<Plan> {
            plan(&self.project, &self.data, &no())
        }
        fn copy(&self) -> PathBuf {
            let to = self.data.join("copies/one/1/app");
            self.plan().unwrap().copy(&to, &no()).unwrap();
            to
        }
        fn git(&self, folder: &Path, args: &[&str]) -> (bool, String) {
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=a", "-c", "user.email=a@example.invalid"])
                .args(args)
                .current_dir(folder)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            let said = [out.stdout, out.stderr].concat();
            (
                out.status.success(),
                String::from_utf8_lossy(&said).into_owned(),
            )
        }
    }
    fn no() -> Cancel {
        Arc::new(AtomicBool::new(false))
    }

    #[test]
    fn a_copy_runs_like_the_project_and_leads_nowhere_back() {
        let desk = Desk::new();
        let script = desk.write("run.sh", "#!/bin/sh\n");
        let private = desk.write("acme.json", "{}");
        fs::set_permissions(&private, fs::Permissions::from_mode(0o0)).unwrap();
        // The project's folder under a second name.
        let beside = desk.data.join("code");
        symlink(desk.project.parent().unwrap(), &beside).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        desk.write(".env", "TOKEN=made-up");
        desk.write("node_modules/pack/index.js", "1");
        desk.write("node_modules/pack/locked/a", "1");
        desk.write("Cargo.toml", "");
        desk.write("target/debug/big", "made again");
        desk.write("notes/target/plan.txt", "not a build folder");
        desk.write("cache/CACHEDIR.TAG", "");
        desk.write("src/__pycache__/a.pyc", "");
        fs::write(desk.project.parent().unwrap().join("shared.txt"), "outside").unwrap();
        for (name, target) in [
            ("inside-abs", desk.project.join("run.sh")),
            ("inside-rel", "node_modules/pack/index.js".into()),
            ("outside-rel", "../shared.txt".into()),
            ("system", "/bin/sh".into()),
            ("inside-linked", beside.join("app/run.sh")),
        ] {
            symlink(target, desk.project.join(name)).unwrap();
        }
        let locked = desk.project.join("node_modules/pack/locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
        fs::File::open(&script)
            .unwrap()
            .set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(9))
            .unwrap();

        let to = desk.copy();
        let here = |p: &str| to.join(p);
        assert_eq!(fs::read_to_string(here(".env")).unwrap(), "TOKEN=made-up");
        let meta = fs::metadata(here("run.sh")).unwrap();
        assert_eq!((meta.mode() & 0o777, meta.mtime()), (0o755, 9));
        assert_ne!(meta.ino(), fs::metadata(&script).unwrap().ino());
        for gone in ["target", "cache", "src/__pycache__"] {
            assert!(!here(gone).exists(), "{gone}");
        }
        assert!(here("notes/target/plan.txt").exists());
        assert_eq!(fs::read_link(here("inside-abs")).unwrap(), here("run.sh"));
        assert_eq!(
            fs::read_link(here("inside-linked")).unwrap(),
            here("run.sh")
        );
        // One file only somebody else may read must not end the contest.
        let unread = desk.plan().unwrap().unread.contains(&"acme.json".into());
        assert_eq!(unread, fs::File::open(&private).is_err());
        assert_eq!(unread, !here("acme.json").exists());
        assert!(
            fs::canonicalize(here("inside-rel"))
                .unwrap()
                .starts_with(&to)
        );
        assert_eq!(fs::read_to_string(here("outside-rel")).unwrap(), "outside");
        assert_eq!(fs::read_link(here("system")).unwrap(), Path::new("/bin/sh"));
        // Nobody else on this computer can look inside.
        assert_eq!(
            fs::metadata(to.parent().unwrap()).unwrap().mode() & 0o777,
            0o700
        );

        fs::write(here("run.sh"), "changed").unwrap();
        assert_eq!(fs::read_to_string(&script).unwrap(), "#!/bin/sh\n");
        remove(&desk.data.join("copies/one")).unwrap();
        assert!(!to.exists());
        assert!(desk.project.join("node_modules/pack/locked/a").exists());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn git_in_a_copy_keeps_its_history_and_cannot_push() {
        let desk = Desk::new();
        let server = desk.data.join("server.git");
        let at = server.display().to_string();
        desk.git(&desk.data, &["init", "-q", "--bare", &at]);
        desk.write("a", "1");
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "a"],
            &["commit", "-qm", "one"],
            &["remote", "add", "origin", &at],
            &["remote", "add", "other", &at],
            &["config", "remote.other.pushurl", &at],
            // The user's own rule, longer than Alt's.
            &[
                "config",
                &format!("url.{at}.pushInsteadOf"),
                "https://git.invalid/",
            ],
        ] {
            let (ok, said) = desk.git(&desk.project, args);
            assert!(ok, "{args:?}: {said}");
        }
        desk.write(".git/index.lock", "");
        desk.write(".git/worktrees/old/gitdir", "/elsewhere");
        // A setting that would make the copy's git work on the project itself.
        let own = desk.project.display().to_string();
        desk.git(&desk.project, &["config", "core.worktree", &own]);

        let to = desk.copy();
        fs::write(to.join("a"), "2").unwrap();
        let (ok, said) = desk.git(&to, &["commit", "-qam", "two"]);
        assert!(ok, "{said}");
        for place in ["origin", "other", &at, "https://git.invalid/me/app"] {
            let (ok, said) = desk.git(&to, &["push", place, "main"]);
            assert!(!ok && said.contains("alt-contest-copy"), "{place}: {said}");
        }
        assert!(desk.git(&to, &["fetch", "origin"]).0);
        assert_eq!(desk.git(&server, &["branch"]).1, "", "something was pushed");
        assert_eq!(fs::read_to_string(desk.project.join("a")).unwrap(), "1");
        assert!(!to.join(".git/worktrees").exists());
        // The project itself can still push.
        let _ = fs::remove_file(desk.project.join(".git/index.lock"));
        assert!(desk.git(&desk.project, &["push", "origin", "main"]).0);
    }

    #[test]
    fn a_linked_worktree_leaves_its_repository_alone() {
        let desk = Desk::new();
        desk.write(".git", "gitdir: /elsewhere/.git/worktrees/app\n");
        desk.write("a", "1");
        desk.write("sub/.git", "gitdir: ../.git/modules/sub\n");
        let to = desk.copy();
        assert!(!to.join(".git").exists() && to.join("a").exists());
        assert!(to.join("sub/.git").exists());
    }

    #[test]
    fn python_in_a_copy_imports_the_copy() {
        let desk = Desk::new();
        let own = desk.project.display().to_string();
        desk.write(".venv/pyvenv.cfg", "home = /usr/bin\n");
        desk.write(".venv/CACHEDIR.TAG", "");
        desk.write(".venv/bin/tool", &format!("#!{own}/.venv/bin/python\n"));
        let packages = ".venv/lib/python3.12/site-packages";
        desk.write(
            &format!("{packages}/app.pth"),
            &format!("{own}/src\n{own}\n{own}2/src\n"),
        );
        let to = desk.copy();
        let read = |p: String| fs::read_to_string(to.join(p)).unwrap();
        let new = to.display();
        assert_eq!(
            read(".venv/bin/tool".into()),
            format!("#!{new}/.venv/bin/python\n")
        );
        assert_eq!(
            read(format!("{packages}/app.pth")),
            format!("{new}/src\n{new}\n{own}2/src\n")
        );
    }

    #[test]
    fn a_stop_and_alts_own_data_end_a_copy_early() {
        let desk = Desk::new();
        desk.write("a", "1");
        let stop = Arc::new(AtomicBool::new(true));
        assert!(plan(&desk.project, &desk.data, &stop).is_err());
        // Alt's data inside the project does not copy itself.
        let inner = desk.project.join("state");
        fs::create_dir_all(inner.join("copies")).unwrap();
        fs::write(inner.join("sessions.db"), "").unwrap();
        let plan = plan(&desk.project, &inner, &no()).unwrap();
        assert_eq!(plan.files, 1);
        assert!(plan.room(&desk.data, usize::MAX / 2).is_err());
    }
}
