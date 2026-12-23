//! The project by every way its path can be written, to notice what leads back to
//! it from a copy: `..`, `~`, and links in front of it.
use super::copy::plain;
use anyhow::Result;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone)]
pub struct Place {
    pub root: PathBuf,
    /// The real path, the one the user opened and the one their shell shows.
    spelled: Vec<String>,
}

impl Place {
    pub fn new(given: &Path) -> Result<Self> {
        let root = given.canonicalize()?;
        let mut spelled = vec![root.display().to_string()];
        let opened = std::path::absolute(given)?;
        let shell = std::env::var_os("PWD").map(PathBuf::from);
        for path in std::iter::once(opened).chain(shell) {
            let text = plain(&path).display().to_string();
            if path.canonicalize().is_ok_and(|real| real == root) && !spelled.contains(&text) {
                spelled.push(text);
            }
        }
        Ok(Self { root, spelled })
    }

    /// Where in the project an absolute path leads, however it is written.
    pub fn within(&self, path: &Path) -> Option<PathBuf> {
        let path = plain(path);
        if let Ok(rest) = path.strip_prefix(&self.root) {
            return Some(rest.into());
        }
        // From the top, so that a link inside the project stays a link.
        let mut above: Vec<&Path> = path.ancestors().collect();
        above.reverse();
        above.into_iter().find_map(|at| {
            let real = at.canonicalize().ok()?;
            let inside = real.strip_prefix(&self.root).ok()?;
            Some(inside.join(path.strip_prefix(at).ok()?))
        })
    }

    /// The text with every mention of the project turned to its copy.
    pub fn moved(&self, text: &str, copy: &Path) -> String {
        if let Some(inside) = Path::new(text)
            .is_absolute()
            .then(|| self.within(Path::new(text)))
            .flatten()
        {
            return within_copy(copy, &inside).display().to_string();
        }
        let mut text = text.to_owned();
        for name in &self.spelled {
            let mut out = String::new();
            let mut rest = text.as_str();
            while let Some(at) = rest.find(name.as_str()) {
                let after = &rest[at + name.len()..];
                out.push_str(&rest[..at]);
                if ends(after) {
                    out.push_str(&copy.display().to_string());
                } else {
                    out.push_str(name);
                }
                rest = after;
            }
            out.push_str(rest);
            text = out;
        }
        text
    }

    /// Whether a request mentions the project itself rather than the copy. Of an
    /// edit only the paths count, not what is written into the file.
    pub fn named(&self, params: &Value, copy: &Path, edit: bool) -> bool {
        let mut texts = Vec::new();
        collect(&params["toolCall"], &mut texts);
        if edit {
            return texts
                .iter()
                .any(|t| !t.contains('\n') && self.leads_here(t, copy));
        }
        let home = std::env::var("HOME").unwrap_or_default();
        let mut seen = BTreeSet::new();
        texts.iter().any(|text| {
            let text = text
                .replace("${HOME}", &home)
                .replace("$HOME", &home)
                .replace('\\', "");
            // As a whole first, because a name can hold spaces.
            let rest = text.replace(&*copy.to_string_lossy(), "");
            let plainly = self.spelled.iter().any(|name| {
                rest.match_indices(name.as_str())
                    .any(|(at, _)| ends(&rest[at + name.len()..]))
            });
            plainly
                || text
                    .split(|c: char| c.is_whitespace() || "\"'`;&|()<>=,:{}[]".contains(c))
                    .any(|word| seen.insert(word.to_owned()) && self.leads_here(word, copy))
        })
    }

    fn leads_here(&self, word: &str, copy: &Path) -> bool {
        let word = word.trim_end_matches('.');
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let path = match (word.strip_prefix('~'), home) {
            (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
                home.join(rest.trim_start_matches('/'))
            }
            _ => PathBuf::from(word),
        };
        let up = |p: &Path| p.components().any(|c| c == std::path::Component::ParentDir);
        if !path.is_absolute() && !up(&path) || word.len() > 4096 {
            return false;
        }
        let path = copy.join(path);
        // What is not there yet leads where its nearest folder does.
        let real = path.ancestors().find_map(|a| a.canonicalize().ok());
        real.is_some_and(|real| real.starts_with(&self.root) && !real.starts_with(copy))
    }
}

/// Without a slash at the end when it is the copy itself.
pub fn within_copy(copy: &Path, inside: &Path) -> PathBuf {
    if inside.as_os_str().is_empty() {
        return copy.into();
    }
    copy.join(inside)
}

/// Not a neighbour whose name only starts the same.
fn ends(after: &str) -> bool {
    let mut next = after.chars();
    match next.next() {
        None => true,
        Some('.') => next.next().is_none_or(char::is_whitespace),
        Some(c) => !c.is_alphanumeric() && !matches!(c, '-' | '_'),
    }
}
fn collect(value: &Value, into: &mut Vec<String>) {
    match value {
        Value::String(text) => into.push(text.clone()),
        Value::Array(all) => all.iter().for_each(|v| collect(v, into)),
        Value::Object(all) => all.values().for_each(|v| collect(v, into)),
        _ => {}
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{fs, os::unix::fs::symlink};

    /// `code/app` is a link to `work/app`; the copy is elsewhere.
    fn desk() -> (tempfile::TempDir, Place, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let base = folder.path().canonicalize().unwrap();
        for at in ["work/app/src", "work/app-two", "code", "d/x/1/app/src"] {
            fs::create_dir_all(base.join(at)).unwrap();
        }
        symlink(base.join("work/app"), base.join("code/app")).unwrap();
        let place = Place::new(&base.join("code/app")).unwrap();
        (folder, place, base)
    }

    #[test]
    fn a_request_that_names_the_project_is_noticed_however_it_is_written() {
        let (_folder, place, base) = desk();
        let copy = base.join("d/x/1/app");
        let (b, c) = (base.display().to_string(), copy.display().to_string());
        let asks = |command: &str| {
            let call = json!({"toolCall":{"title":command,"rawInput":{"command":command}}});
            place.named(&call, &copy, false)
        };
        for command in [
            format!("cd {b}/work/app && make"),
            format!("cat \"{b}/work/app\""),
            format!("echo gone > {b}/code/app/answer.txt"),
            format!("make -C={b}/work/../code/app/src"),
            "cat ../../../../work/app/new.txt".into(),
            format!("see {b}/work/app."),
        ] {
            assert!(asks(&command), "{command}");
        }
        for command in [
            format!("cd {c} && make"),
            format!("ls {b}/work/app-two {b}/work/application"),
            "cat ../app/src/a.rs ../../1".into(),
            "make test".into(),
        ] {
            assert!(!asks(&command), "{command}");
        }
        // Alt's data inside the project: the copy's own path is still its own.
        let inner = base.join("work/app/data/1/app");
        fs::create_dir_all(&inner).unwrap();
        let call = json!({"toolCall":{"title":format!("ls {}/src", inner.display())}});
        assert!(!place.named(&call, &inner, false));
    }

    #[test]
    fn an_edit_is_judged_by_its_paths_and_not_by_its_text() {
        let (_folder, place, base) = desk();
        let copy = base.join("d/x/1/app");
        let edit = |path: PathBuf| {
            let text = format!("Installed in {}/work/app\n", base.display());
            json!({"toolCall":{"kind":"edit","rawInput":{"path":path,"text":text}}})
        };
        assert!(!place.named(&edit(copy.join("README.md")), &copy, true));
        assert!(place.named(&edit(base.join("code/app/README.md")), &copy, true));
    }

    #[test]
    fn commands_and_links_are_turned_to_the_copy() {
        let (_folder, place, base) = desk();
        let copy = Path::new("/c/app");
        let b = base.display();
        assert_eq!(
            place.moved(&format!("{b}/code/app/t.sh"), copy),
            "/c/app/t.sh"
        );
        assert_eq!(
            place.moved(&format!("cd {b}/work/app; ls {b}/work/app-two"), copy),
            format!("cd /c/app; ls {b}/work/app-two")
        );
        let link = base.join("code/app/src/x");
        assert_eq!(place.within(&link), Some("src/x".into()));
        assert_eq!(place.within(&base.join("work/app-two")), None);
    }
}
