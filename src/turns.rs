//! What one turn changed, whoever changed it.
//!
//! Alt's own edit tools journal each edit. A vendor's agent, or a terminal
//! command, writes files directly. A turn therefore starts with a baseline of the
//! project and ends by journalling every difference, so any source's work can be
//! reviewed and undone the same way.
use crate::project::{Change, Project, digest};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// Identity of a file's content without reading it: size, mtime, ctime.
pub(crate) type Stamp = (u64, i64, i64, i64, i64);

pub(crate) struct Kept {
    pub stamp: Stamp,
    pub mode: u32,
    /// `None` for a file too large or not text: noticed, but not restorable.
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
    /// "new", "deleted" or "changed".
    pub kind: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Turn {
    pub id: String,
    pub source: String,
    pub files: Vec<TurnFile>,
    /// Changed, but too large or not text, so Alt cannot restore them.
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

/// The project lock is held briefly by other Alt actions; wait for them.
fn open(data: &Path, cwd: &Path) -> Result<Project> {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        match Project::open(data, cwd) {
            Err(e) if Instant::now() < end && format!("{e:#}").contains("Another Alt action") => {
                std::thread::sleep(Duration::from_millis(50));
            }
            other => return other,
        }
    }
}

pub async fn begin(data: PathBuf, cwd: PathBuf, task: String, goal: String) -> Result<Baseline> {
    tokio::task::spawn_blocking(move || {
        let project = open(&data, &cwd)?;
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
    tokio::task::spawn_blocking(move || open(&data, &cwd)?.record_turn(&task, &source, &before))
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
            let restorable = |side: Option<&Kept>| side.is_none_or(|k| k.text.is_some());
            if !restorable(old) || !restorable(new) {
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
            if start == after {
                continue;
            }
            let mode = old.or(new).map_or(0o644, |k| k.mode);
            found.push(self.journal(task, path, start, after, mode, source)?);
        }
        journalled.extend(found);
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
        for (path, (first, last)) in by_path {
            if first.before == last.after {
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
        Ok(turn)
    }

    fn turn_changes(&self, turn: &str) -> Result<Vec<Change>> {
        Ok(self
            .changes(None)?
            .into_iter()
            .filter(|c| c.turn.as_deref() == Some(turn))
            .collect())
    }

    /// The whole difference a turn made, one unified diff per file.
    pub fn turn_diff(&self, turn: &str) -> Result<String> {
        let mut files: BTreeMap<String, (Change, Option<String>)> = BTreeMap::new();
        // Newest first: the last one seen for a path holds its original text.
        for change in self.turn_changes(turn)? {
            files
                .entry(change.path.clone())
                .and_modify(|e| e.0 = change.clone())
                .or_insert_with(|| (change.clone(), change.after.clone()));
        }
        let mut out = String::new();
        for (path, (first, after)) in files {
            out.push_str(&format!("File: {path}\n"));
            out.push_str(
                &Change {
                    after,
                    ..first.clone()
                }
                .diff(),
            );
            out.push('\n');
        }
        ensure!(!out.is_empty(), "That turn is no longer in the journal");
        Ok(out)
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
        for change in self.turn_changes(turn)?.into_iter().rev() {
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
        for steps in files.values_mut() {
            // A crash part way leaves "applying", which opening the project settles.
            for change in steps.iter_mut() {
                change.status = "applying".into();
                self.save_change(change)?;
            }
            let (first, last) = (&steps[0], &steps[steps.len() - 1]);
            if undo {
                self.write_image(last, first.before.as_deref())?;
            } else {
                self.write_image(first, last.after.as_deref())?;
            }
            for change in steps.iter_mut() {
                change.status = if undo { "undone" } else { "applied" }.into();
                self.save_change(change)?;
            }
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
        mode: u32,
        source: &str,
    ) -> Result<Change> {
        self.journal_room()?;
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
                    0o644,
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
            std::thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        assert!(desk.finish(before).await.is_empty());
        release.join().unwrap();
        assert!(desk.project().changes(None).unwrap().is_empty());
    }
}
