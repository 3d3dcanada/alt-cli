//! What one turn changed, whoever changed it.
//!
//! Alt's own edit tools journal each edit. A vendor's agent, or a terminal
//! command, writes files directly. A turn therefore starts with a baseline of the
//! project and ends by journalling every difference, so any source's work can be
//! reviewed and undone the same way.
use crate::project::{Change, Project, digest};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

/// Identity of a file's content without reading it: size, mtime, ctime.
pub(crate) type Stamp = (u64, i64, i64, i64, i64);

pub(crate) struct Kept {
    pub stamp: Stamp,
    pub mode: u32,
    /// `None` for something noticed but not restorable: a file too large, not text
    /// or never read by Alt, a link, or a folder Alt cannot open.
    pub text: Option<String>,
}

pub struct Baseline {
    pub(crate) files: BTreeMap<String, Kept>,
    /// Journal position when the turn began.
    pub(crate) seq: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TurnFile {
    /// The journal entry to open for its diff.
    pub change: String,
    pub path: String,
    pub added: usize,
    pub removed: usize,
    /// "new", "deleted", "changed" or "permissions".
    pub kind: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Turn {
    pub id: String,
    pub source: String,
    pub files: Vec<TurnFile>,
    /// Changed, but Alt cannot restore them (see `Kept::text`).
    #[serde(default)]
    pub unrestorable: Vec<String>,
    #[serde(default)]
    pub undone: bool,
    /// Files changed although the access mode was Review only.
    #[serde(default)]
    pub against_review: bool,
    /// Why nothing could be recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}
impl Turn {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty() && self.unrestorable.is_empty() && self.problem.is_none()
    }
    /// One line for a source that takes over the conversation.
    pub fn summary(&self) -> Option<String> {
        let names: Vec<&str> = self
            .files
            .iter()
            .take(20)
            .map(|f| f.path.as_str())
            .collect();
        (!names.is_empty()).then(|| {
            format!(
                "[{} changed these files{}: {}]",
                self.source,
                if self.undone {
                    ", and the user undid it"
                } else {
                    ""
                },
                names.join(", ")
            )
        })
    }
    pub fn totals(&self) -> (usize, usize) {
        self.files
            .iter()
            .fold((0, 0), |(a, r), f| (a + f.added, r + f.removed))
    }
}

pub async fn begin(data: PathBuf, cwd: PathBuf, task: String, goal: String) -> Result<Baseline> {
    tokio::task::spawn_blocking(move || {
        let project = Project::open_waiting(&data, &cwd)?;
        project.start_task(&task, &crate::project::bounded(&goal, 4000))?;
        Ok(Baseline {
            seq: project.journal_position()?,
            files: project.survey(None)?,
        })
    })
    .await?
}

pub async fn finish(
    data: PathBuf,
    cwd: PathBuf,
    task: String,
    source: String,
    before: Baseline,
) -> Result<Turn> {
    tokio::task::spawn_blocking(move || {
        Project::open_waiting(&data, &cwd)?.record_turn(&task, &source, &before)
    })
    .await?
}

impl Project {
    fn record_turn(&self, task: &str, source: &str, before: &Baseline) -> Result<Turn> {
        let mut turn = Turn {
            id: uuid::Uuid::new_v4().to_string(),
            source: source.into(),
            ..Turn::default()
        };
        let now = self.survey(Some(&before.files))?;
        self.journal_room()?;
        // All of it or none: a turn recorded by half could only be undone by half.
        let recording = rusqlite::Transaction::new_unchecked(
            &self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        // What Alt's own tools journalled during the turn, oldest first.
        let mut journalled = self.applied_since(before.seq, task)?;
        let mut paths: Vec<&String> = before.files.keys().chain(now.keys()).collect();
        paths.sort();
        paths.dedup();
        let mut found = Vec::new();
        for path in paths {
            let (old, new) = (before.files.get(path), now.get(path));
            if let (Some(a), Some(b)) = (old, new)
                && a.stamp == b.stamp
            {
                continue;
            }
            // Something Alt could not look into may have held the file before.
            let unseen = |files: &BTreeMap<String, Kept>| {
                path.match_indices('/')
                    .any(|(end, _)| files.get(&path[..end]).is_some_and(|k| k.text.is_none()))
            };
            let restorable = |side: Option<&Kept>, files| match side {
                Some(kept) => kept.text.is_some(),
                None => !unseen(files),
            };
            if !restorable(old, &before.files) || !restorable(new, &now) {
                turn.unrestorable.push(path.clone());
                continue;
            }
            let after = new.and_then(|k| k.text.clone());
            // Continue from the last journalled version, so undoing walks back
            // through every step and never counts one twice.
            let last = journalled.iter().rev().find(|c| &c.path == path);
            let start = match last {
                Some(change) => change.after.clone(),
                None => old.and_then(|k| k.text.clone()),
            };
            let modes = (
                old.or(new).map_or(0o644, |k| k.mode),
                new.or(old).map_or(0o644, |k| k.mode),
            );
            if start == after && modes.0 == modes.1 {
                continue;
            }
            found.push(self.journal(task, path, start, after, modes, source)?);
        }
        journalled.extend(found);
        // A step of Alt's own on a file that ended up unrestorable stays on Task
        // progress; as part of the turn it would keep the rest from being undone.
        journalled.retain(|c| !turn.unrestorable.contains(&c.path));
        for change in &mut journalled {
            change.turn = Some(turn.id.clone());
            self.save_change(change)?;
        }
        // One row per file, whatever the number of steps.
        let mut by_path: BTreeMap<&str, (&Change, &Change)> = BTreeMap::new();
        for change in &journalled {
            by_path
                .entry(&change.path)
                .and_modify(|e| e.1 = change)
                .or_insert((change, change));
        }
        let by_mode: BTreeMap<&str, (u32, u32)> = by_path
            .iter()
            .map(|(path, (first, last))| {
                (*path, (first.mode, last.mode_after.unwrap_or(last.mode)))
            })
            .collect();
        for (path, (first, last)) in &by_path {
            let path = *path;
            let modes = by_mode.get(path).copied().unwrap_or_default();
            if first.before == last.after && modes.0 == modes.1 {
                continue;
            }
            let (mut added, mut removed) = (0, 0);
            for op in similar::TextDiff::from_lines(
                first.before.as_deref().unwrap_or(""),
                last.after.as_deref().unwrap_or(""),
            )
            .iter_all_changes()
            {
                match op.tag() {
                    similar::ChangeTag::Insert => added += 1,
                    similar::ChangeTag::Delete => removed += 1,
                    similar::ChangeTag::Equal => {}
                }
            }
            turn.files.push(TurnFile {
                change: last.id.clone(),
                path: path.into(),
                added,
                removed,
                kind: match (&first.before, &last.after) {
                    (None, _) => "new",
                    (_, None) => "deleted",
                    (a, b) if a == b => "permissions",
                    _ => "changed",
                }
                .into(),
            });
        }
        if !turn.files.is_empty() {
            self.phase(
                task,
                "Test",
                "Run the configured checks against the changed files",
            )?;
        }
        recording.commit()?;
        Ok(turn)
    }

    /// Every file a turn changed, from what it was before to what it was after.
    pub(crate) fn turn_files(&self, turn: &str) -> Result<Vec<Change>> {
        let mut files: BTreeMap<String, Change> = BTreeMap::new();
        for change in self.turn_changes(turn)? {
            let mode = change.mode_after.unwrap_or(change.mode);
            files
                .entry(change.path.clone())
                .and_modify(|whole| {
                    whole.after = change.after.clone();
                    whole.after_hash = change.after_hash.clone();
                    whole.mode_after = (whole.mode != mode).then_some(mode);
                })
                .or_insert(change);
        }
        files.retain(|_, c| c.before != c.after || c.mode_after.is_some());
        Ok(files.into_values().collect())
    }

    /// The whole difference a turn made, one unified diff per file.
    pub fn turn_diff(&self, turn: &str) -> Result<String> {
        let mut out = String::new();
        for whole in self.turn_files(turn)? {
            out.push_str(&format!("File: {}\n{}\n", whole.path, whole.diff()));
        }
        ensure!(!out.is_empty(), "That turn is no longer in the journal");
        Ok(out)
    }

    /// Bring changes made in a copy of this project into it, as one turn that can be
    /// undone. Nothing is written when one of the files is no longer what the copy
    /// started from.
    pub(crate) fn adopt(
        &self,
        turn: &str,
        task: &str,
        goal: &str,
        source: &str,
        changes: Vec<Change>,
    ) -> Result<()> {
        ensure!(!changes.is_empty(), "There is nothing to bring over");
        let moved: Vec<&str> = changes
            .iter()
            .filter(|c| !self.current_hash(&c.path).is_ok_and(|h| h == c.before_hash))
            .map(|c| c.path.as_str())
            .collect();
        ensure!(
            moved.is_empty(),
            "Nothing was touched, because your project has a different version of {} by now",
            moved.join(", ")
        );
        self.journal_room()?;
        self.start_task(task, &crate::project::bounded(goal, 4000))?;
        let recording = rusqlite::Transaction::new_unchecked(
            &self.db,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        for change in changes {
            self.insert_change(&Change {
                id: uuid::Uuid::new_v4().to_string(),
                task: task.into(),
                // Written below the way an undone turn is put back: every file is
                // checked first, and a crash part way is settled later.
                status: "undone".into(),
                reason: format!("Kept from the contest: {source}"),
                matched: None,
                turn: Some(turn.into()),
                ..change
            })?;
        }
        recording.commit()?;
        let Err(error) = self.redo_turn(turn) else {
            return Ok(());
        };
        let failed = self.turn_changes(turn)?;
        let failed = failed.iter().find(|c| c.status != "applied");
        let what = format!(
            "Alt could not write {} ({})",
            failed.map_or("a file", |c| c.path.as_str()),
            error.root_cause()
        );
        // Half a result helps nobody: take out what was written already.
        if self.turn_state(turn)?.0 > 0 && self.undo_turn(turn).is_err() {
            anyhow::bail!("{what}. Part of the result is in your project now; Undo takes it out");
        }
        self.db.execute(
            "DELETE FROM changes WHERE json_extract(payload,'$.turn')=?1 AND status='undone'",
            [turn],
        )?;
        anyhow::bail!("{what}, so nothing was kept. Your project is as it was")
    }

    /// How many of a turn's changes are in the project, and how many are undone.
    pub(crate) fn turn_state(&self, turn: &str) -> Result<(usize, usize)> {
        let changes = self.turn_changes(turn)?;
        let count = |status: &str| changes.iter().filter(|c| c.status == status).count();
        Ok((count("applied"), count("undone")))
    }

    /// One value for the files as they are, to notice later changes. A file Alt has
    /// no text of counts by its size and time.
    pub(crate) fn fingerprint(&self) -> Result<String> {
        let mut all = String::new();
        for (path, kept) in self.survey(None)? {
            let what = match &kept.text {
                Some(text) => digest(text.as_bytes()),
                None => format!("{} {} {}", kept.stamp.0, kept.stamp.1, kept.stamp.2),
            };
            all.push_str(&format!("{path}\0{what}\0"));
        }
        Ok(digest(all.as_bytes()))
    }

    /// Restore every file a turn changed, or none if any was changed since.
    pub fn undo_turn(&self, turn: &str) -> Result<usize> {
        self.replay(turn, true)
    }
    pub fn redo_turn(&self, turn: &str) -> Result<usize> {
        self.replay(turn, false)
    }
    fn replay(&self, turn: &str, undo: bool) -> Result<usize> {
        let wanted = if undo { "applied" } else { "undone" };
        let mut files: BTreeMap<String, Vec<Change>> = BTreeMap::new();
        for change in self.turn_changes(turn)? {
            if change.status == wanted {
                files.entry(change.path.clone()).or_default().push(change);
            }
        }
        ensure!(
            !files.is_empty(),
            "Nothing from that turn is left to {}",
            if undo { "undo" } else { "redo" }
        );
        // Check every file first; a partial restore would be worse than none.
        // Edits and commands can interleave, so only the ends of a turn count.
        for (path, steps) in &files {
            let expected = if undo {
                &steps[steps.len() - 1].after_hash
            } else {
                &steps[0].before_hash
            };
            ensure!(
                &self.current_hash(path)? == expected,
                "{path} changed after that turn, so nothing was touched. {}",
                if undo {
                    "Undo the later turn first, or undo single edits on Task progress"
                } else {
                    "Review it on Task progress"
                }
            );
        }
        let total = files.len();
        for (done, steps) in files.values_mut().enumerate() {
            // A crash part way is settled when the project is opened again.
            for change in steps.iter_mut() {
                change.status = if undo { "turn-undoing" } else { "turn-redoing" }.into();
                self.save_change(change)?;
            }
            let (first, last) = (&steps[0], &steps[steps.len() - 1]);
            let modes = (first.mode, last.mode_after.unwrap_or(last.mode));
            // Permissions someone changed since then are theirs to keep.
            let now = self.mode(&first.path).ok();
            let written = if undo {
                let mode = now.filter(|now| *now != modes.1).unwrap_or(modes.0);
                self.write_image(last, first.before.as_deref(), mode)
            } else {
                let mode = now.filter(|now| *now != modes.0).unwrap_or(modes.1);
                self.write_image(first, last.after.as_deref(), mode)
            };
            self.settle(steps)?;
            if written.is_err() && steps[0].before_hash == steps[steps.len() - 1].after_hash {
                // Only permissions differ, so the content cannot tell.
                for change in steps.iter_mut() {
                    change.status = wanted.into();
                    self.save_change(change)?;
                }
            }
            written.with_context(|| {
                format!(
                    "Stopped at {}: {done} of {total} files were changed back. Fix that file and {} again for the rest",
                    steps[0].path,
                    if undo { "undo" } else { "redo" }
                )
            })?;
        }
        for task in files.values().flatten().map(|c| &c.task).take(1) {
            self.phase(task, "Test", "Files changed back; run checks again")?;
        }
        Ok(files.len())
    }

    fn journal(
        &self,
        task: &str,
        path: &str,
        before: Option<String>,
        after: Option<String>,
        (mode, mode_after): (u32, u32),
        source: &str,
    ) -> Result<Change> {
        let hash = |text: &Option<String>| text.as_ref().map(|t| digest(t.as_bytes()));
        let change = Change {
            id: uuid::Uuid::new_v4().to_string(),
            task: task.into(),
            path: path.into(),
            before_hash: hash(&before),
            after_hash: hash(&after),
            test_change: crate::project::touches_tests(path, &before, &after),
            before,
            after,
            status: "applied".into(),
            mode,
            mode_after: (mode != mode_after).then_some(mode_after),
            reason: format!("Changed while {source} was working"),
            matched: None,
            turn: None,
        };
        self.insert_change(&change)
            .context("Could not record this turn's changes")?;
        Ok(change)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Desk {
        data: tempfile::TempDir,
        work: tempfile::TempDir,
    }
    impl Desk {
        fn new(files: &[(&str, &str)]) -> Self {
            let desk = Self {
                data: tempfile::tempdir().unwrap(),
                work: tempfile::tempdir().unwrap(),
            };
            for (path, text) in files {
                desk.write(path, text);
            }
            desk
        }
        fn write(&self, path: &str, text: &str) {
            let path = self.work.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        fn read(&self, path: &str) -> Option<String> {
            fs::read_to_string(self.work.path().join(path)).ok()
        }
        fn project(&self) -> Project {
            Project::open(self.data.path(), self.work.path()).unwrap()
        }
        async fn begin(&self) -> Baseline {
            begin(
                self.data.path().into(),
                self.work.path().into(),
                "task".into(),
                "Change things".into(),
            )
            .await
            .unwrap()
        }
        async fn finish(&self, before: Baseline) -> Turn {
            finish(
                self.data.path().into(),
                self.work.path().into(),
                "task".into(),
                "Vendor".into(),
                before,
            )
            .await
            .unwrap()
        }
    }

    #[tokio::test]
    async fn a_turn_by_any_source_is_reviewed_undone_and_redone() {
        let desk = Desk::new(&[
            ("a.txt", "one\ntwo\n"),
            ("old/b.txt", "bye\n"),
            ("c", "x\n"),
        ]);
        let before = desk.begin().await;
        desk.write("a.txt", "one\n2\nthree\n");
        desk.write("new/deep/d.txt", "hi\n");
        fs::remove_file(desk.work.path().join("old/b.txt")).unwrap();
        desk.write(".env", "SECRET=1");
        let turn = desk.finish(before).await;
        let kinds: Vec<_> = turn
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.kind.as_str(), f.added, f.removed))
            .collect();
        assert_eq!(
            kinds,
            [
                ("a.txt", "changed", 2, 1),
                ("new/deep/d.txt", "new", 1, 0),
                ("old/b.txt", "deleted", 0, 1)
            ]
        );
        let project = desk.project();
        let diff = project.turn_diff(&turn.id).unwrap();
        assert!(diff.contains("-two") && diff.contains("+three"), "{diff}");
        assert!(!diff.contains("SECRET"));
        assert_eq!(project.undo_turn(&turn.id).unwrap(), 3);
        assert_eq!(desk.read("a.txt").unwrap(), "one\ntwo\n");
        assert_eq!(desk.read("old/b.txt").unwrap(), "bye\n");
        assert_eq!(desk.read("new/deep/d.txt"), None);
        assert!(project.undo_turn(&turn.id).is_err());
        assert_eq!(project.redo_turn(&turn.id).unwrap(), 3);
        assert_eq!(desk.read("a.txt").unwrap(), "one\n2\nthree\n");
        assert_eq!(desk.read("old/b.txt"), None);
        assert_eq!(desk.read("new/deep/d.txt").unwrap(), "hi\n");
    }

    #[tokio::test]
    async fn undo_touches_nothing_when_one_file_changed_later() {
        let desk = Desk::new(&[("a", "1\n"), ("b", "1\n")]);
        let before = desk.begin().await;
        desk.write("a", "2\n");
        desk.write("b", "2\n");
        let turn = desk.finish(before).await;
        desk.write("b", "mine\n");
        let error = desk.project().undo_turn(&turn.id).unwrap_err().to_string();
        assert!(error.contains("b changed after that turn"), "{error}");
        assert_eq!(desk.read("a").unwrap(), "2\n");
        assert_eq!(desk.read("b").unwrap(), "mine\n");
    }

    #[tokio::test]
    async fn journalled_edits_and_commands_in_one_turn_count_once() {
        let desk = Desk::new(&[("a", "0\n")]);
        let before = desk.begin().await;
        let edit = |old: &str, new: &str| {
            let project = desk.project();
            let current = project
                .survey(None)
                .unwrap()
                .remove("a")
                .and_then(|k| k.text)
                .unwrap();
            assert_eq!(current, old);
            let change = project
                .journal(
                    "task",
                    "a",
                    Some(old.into()),
                    Some(new.into()),
                    (0o644, 0o644),
                    "Alt",
                )
                .unwrap();
            drop(project);
            desk.write("a", new);
            change
        };
        edit("0\n", "1\n");
        desk.write("a", "2\n");
        edit("2\n", "3\n");
        desk.write("a", "4\n");
        let turn = desk.finish(before).await;
        assert_eq!(turn.files.len(), 1);
        assert_eq!((turn.files[0].added, turn.files[0].removed), (1, 1));
        assert_eq!(desk.project().undo_turn(&turn.id).unwrap(), 1);
        assert_eq!(desk.read("a").unwrap(), "0\n");
        desk.project().redo_turn(&turn.id).unwrap();
        assert_eq!(desk.read("a").unwrap(), "4\n");
    }

    #[tokio::test]
    async fn binary_and_large_files_are_reported_but_never_claimed_restorable() {
        let desk = Desk::new(&[("big.txt", &"x".repeat(1_100_000)), ("a", "1\n")]);
        fs::write(desk.work.path().join("image"), [0xff, 0xfe, 0]).unwrap();
        let before = desk.begin().await;
        fs::write(desk.work.path().join("image"), [0xff, 0xfe, 1, 2]).unwrap();
        desk.write("big.txt", &"y".repeat(1_100_001));
        desk.write("a", "2\n");
        let turn = desk.finish(before).await;
        assert_eq!(turn.unrestorable, ["big.txt", "image"]);
        assert_eq!(turn.files.len(), 1);
    }

    #[tokio::test]
    async fn a_turn_without_changes_leaves_no_trace_and_waits_for_the_lock() {
        let desk = Desk::new(&[("a", "1\n")]);
        let before = desk.begin().await;
        // Rewritten with the same content: a new stamp, no difference.
        desk.write("a", "1\n");
        let held = desk.project();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            drop(held);
        });
        assert!(desk.finish(before).await.is_empty());
        release.join().unwrap();
        assert!(desk.project().changes(None).unwrap().is_empty());
    }

    /// A link, a private folder or a file Alt never reads was there before; what
    /// replaced it is not a new file that undo may remove.
    #[cfg(unix)]
    #[tokio::test]
    async fn undo_never_removes_what_replaced_something_alt_could_not_read() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let desk = Desk::new(&[
            ("real/kept.txt", "kept\n"),
            ("a.txt", "1\n"),
            (".env", "KEY=1\n"),
        ]);
        let at = |path: &str| desk.work.path().join(path);
        symlink("real/kept.txt", at("link.txt")).unwrap();
        symlink("real", at("folder")).unwrap();
        let before = desk.begin().await;
        fs::remove_file(at("link.txt")).unwrap();
        desk.write("link.txt", "now a file\n");
        fs::remove_file(at("folder")).unwrap();
        desk.write("folder/inside.txt", "now a folder\n");
        desk.write(".env", "KEY=2\n");
        desk.write("a.txt", "2\n");
        let turn = desk.finish(before).await;
        assert_eq!(
            turn.unrestorable,
            [".env", "folder", "folder/inside.txt", "link.txt"]
        );
        assert_eq!(desk.project().undo_turn(&turn.id).unwrap(), 1);
        assert_eq!(desk.read("a.txt").unwrap(), "1\n");
        assert_eq!(desk.read("link.txt").unwrap(), "now a file\n");
        assert_eq!(desk.read("folder/inside.txt").unwrap(), "now a folder\n");
        assert_eq!(desk.read(".env").unwrap(), "KEY=2\n");
        let journal = format!("{:?}", desk.project().changes(None).unwrap());
        assert!(!journal.contains("KEY="), "a file Alt never reads was read");

        // Permissions belong to a change too.
        fs::set_permissions(at("a.txt"), fs::Permissions::from_mode(0o644)).unwrap();
        desk.write("run.sh", "echo 1\n");
        fs::set_permissions(at("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        let mode = |path: &str| fs::metadata(at(path)).unwrap().permissions().mode() & 0o777;
        let before = desk.begin().await;
        fs::remove_file(at("run.sh")).unwrap();
        desk.write("run.sh", "echo 2\n");
        fs::set_permissions(at("run.sh"), fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(at("a.txt"), fs::Permissions::from_mode(0o600)).unwrap();
        let turn = desk.finish(before).await;
        let kinds: Vec<_> = turn.files.iter().map(|f| f.kind.as_str()).collect();
        assert_eq!(kinds, ["permissions", "changed"]);
        let diff = desk.project().turn_diff(&turn.id).unwrap();
        assert!(diff.contains("Permissions 755 → 600"), "{diff}");
        desk.project().undo_turn(&turn.id).unwrap();
        assert_eq!((mode("run.sh"), mode("a.txt")), (0o755, 0o644));
        desk.project().redo_turn(&turn.id).unwrap();
        assert_eq!((mode("run.sh"), mode("a.txt")), (0o600, 0o600));
        // Someone's own choice since then stays.
        fs::set_permissions(at("run.sh"), fs::Permissions::from_mode(0o700)).unwrap();
        desk.project().undo_turn(&turn.id).unwrap();
        assert_eq!(desk.read("run.sh").unwrap(), "echo 1\n");
        assert_eq!(mode("run.sh"), 0o700);
    }

    #[tokio::test]
    async fn an_interrupted_undo_is_settled_by_what_is_on_disk() {
        let desk = Desk::new(&[("a", "0\n"), ("b", "0\n"), ("c", "0\n")]);
        let before = desk.begin().await;
        for name in ["a", "b", "c"] {
            desk.write(name, "2\n");
        }
        let turn = desk.finish(before).await;
        // A second step on each file, as Alt's own edits would leave.
        let project = desk.project();
        for change in project.turn_changes(&turn.id).unwrap() {
            let mut next = project
                .journal(
                    "task",
                    &change.path,
                    Some("2\n".into()),
                    Some("3\n".into()),
                    (0o644, 0o644),
                    "Alt",
                )
                .unwrap();
            next.turn = Some(turn.id.clone());
            next.status = "turn-undoing".into();
            project.save_change(&next).unwrap();
            project
                .save_change(&Change {
                    status: "turn-undoing".into(),
                    ..change
                })
                .unwrap();
        }
        drop(project);
        // The crash came after "a" was restored, before "b", and "c" is now a folder.
        desk.write("a", "0\n");
        desk.write("b", "3\n");
        fs::remove_file(desk.work.path().join("c")).unwrap();
        desk.write("c/d", "mine\n");
        let project = desk.project();
        let mut found: Vec<_> = project
            .turn_changes(&turn.id)
            .unwrap()
            .into_iter()
            .map(|c| (c.path, c.status))
            .collect();
        found.sort();
        found.dedup();
        let expected = [("a", "undone"), ("b", "applied"), ("c", "conflict")];
        assert_eq!(
            found,
            expected.map(|(p, s)| (p.to_owned(), s.to_owned())),
            "every step of a file settles the same way"
        );
        assert_eq!(project.undo_turn(&turn.id).unwrap(), 1);
        assert_eq!(desk.read("b").unwrap(), "0\n");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_file_that_cannot_be_written_leaves_the_others_as_recorded() {
        use std::os::unix::fs::PermissionsExt;
        let desk = Desk::new(&[("a", "0\n"), ("deep/b", "0\n")]);
        let before = desk.begin().await;
        desk.write("a", "1\n");
        desk.write("deep/b", "1\n");
        let turn = desk.finish(before).await;
        let deep = desk.work.path().join("deep");
        fs::set_permissions(&deep, fs::Permissions::from_mode(0o555)).unwrap();
        if fs::write(deep.join("probe"), "").is_ok() {
            return; // Permissions do not bind the administrator.
        }
        let error = format!("{:#}", desk.project().undo_turn(&turn.id).unwrap_err());
        assert!(error.contains("1 of 2 files"), "{error}");
        fs::set_permissions(&deep, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(desk.project().undo_turn(&turn.id).unwrap(), 1);
        assert_eq!(desk.read("deep/b").unwrap(), "0\n");
    }
}
