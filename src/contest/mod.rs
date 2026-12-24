//! A contest: several sources do the same job, each in its own copy of the
//! project, and the project's own checks run on every result.
//!
//! The project itself is not touched until the user keeps a result. What a source
//! says about its work decides nothing: checks, changed files and time do. The
//! record (`contests/<id>.json`) stays; the copies go when the contest is closed.
pub mod copy;
mod place;
mod run;
mod weaken;

pub use run::{Ask, Contest, News, Order, Start, local};

use crate::{
    project::{Policy, Project},
    store::Store,
    turns::Turn,
};
use anyhow::{Context, Result, ensure};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const MOST: usize = 4;
/// The folder with the copies. Not part of a backup.
pub const COPIES: &str = "copies";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// For its copy, or for the other local model to finish.
    #[default]
    Waiting,
    Connecting,
    Working,
    Checking,
    Done,
    Stopped,
    Failed(String),
}
impl State {
    pub fn over(&self) -> bool {
        matches!(self, Self::Done | Self::Stopped | Self::Failed(_))
    }
}

/// One of the project's checks, on one result.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checked {
    pub name: String,
    pub passed: bool,
    /// The end of what it printed, or why it could not run.
    pub said: String,
    /// It never started, so it says nothing about the result.
    #[serde(default)]
    pub not_run: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub source: String,
    pub state: State,
    pub copy: PathBuf,
    #[serde(default)]
    pub session: Option<String>,
    /// From sending the job to the end of the answer, without the time it waited
    /// for the user.
    #[serde(default)]
    pub seconds: u64,
    /// As the source reported it.
    #[serde(default)]
    pub cost: Option<(f64, String)>,
    #[serde(default)]
    pub turn: Turn,
    #[serde(default)]
    pub checks: Vec<Checked>,
    /// Existing tests, or files a check runs, that this result changed.
    #[serde(default)]
    pub touched: Vec<String>,
    #[serde(default)]
    pub answer: String,
}
impl Entry {
    /// What to call a source that was done without a file Alt can show or keep.
    pub fn nothing(&self) -> &'static str {
        if self.turn.problem.is_some() {
            "changes unknown"
        } else if self.turn.unrestorable.is_empty() {
            "changed nothing"
        } else {
            "nothing to keep"
        }
    }
    pub fn passed(&self) -> usize {
        self.checks.iter().filter(|c| c.passed).count()
    }
    fn passed_all(&self) -> bool {
        !self.checks.is_empty() && self.passed() == self.checks.len()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    pub entry: usize,
    /// The turn in the project's journal, for undo and redo.
    pub turn: String,
    pub undone: bool,
    /// Only some of its files are in the project: writing broke off, or the user
    /// took single ones out on Task progress.
    #[serde(default)]
    pub partly: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub project: PathBuf,
    pub goal: String,
    /// Seconds since 1970.
    pub started: u64,
    pub access: Policy,
    pub entries: Vec<Entry>,
    /// The names of the project's checks when it started.
    #[serde(default)]
    pub checks: Vec<String>,
    /// The same checks on the untouched project, once they ran.
    #[serde(default)]
    pub before: Option<Vec<Checked>>,
    /// The project's files as they were, to notice later changes.
    #[serde(default)]
    pub snapshot: Option<String>,
    /// Copies that Alt could not delete, because something in them is not the user's.
    #[serde(default)]
    pub left: Vec<PathBuf>,
    /// Places no copy has, because Alt could not read them.
    #[serde(default)]
    pub unread: Vec<String>,
    /// Bytes in one copy.
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub finished: bool,
    #[serde(default)]
    pub kept: Option<Kept>,
    /// The copies are gone.
    #[serde(default)]
    pub closed: bool,
}

impl Record {
    fn class(&self, entry: &Entry) -> usize {
        match &entry.state {
            State::Done if entry.turn.files.is_empty() => 4,
            State::Done if entry.checks.is_empty() => 3,
            State::Done if !entry.passed_all() => 2,
            State::Done if !entry.touched.is_empty() => 1,
            State::Done => 0,
            State::Failed(_) => 6,
            _ => 5,
        }
    }
    /// Best first: passed every check, without changing the tests it was checked
    /// by, with the fewest failures, soonest.
    pub fn ranking(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.entries.len()).collect();
        order.sort_by_key(|at| {
            let e = &self.entries[*at];
            (self.class(e), e.checks.len() - e.passed(), e.seconds)
        });
        order
    }
    /// The result the checks speak for, and why. Nobody wins without checks, and
    /// nobody wins by changing them.
    pub fn winner(&self) -> Option<(usize, String)> {
        let first = *self.ranking().first()?;
        if !self.finished || self.class(&self.entries[first]) != 0 {
            return None;
        }
        let others = self.entries.iter().filter(|e| self.class(e) == 0).count() - 1;
        let why = if others == 0 {
            "The only one to pass every check with unchanged tests".into()
        } else {
            format!(
                "Passed every check, sooner than the {} that did too",
                if others == 1 {
                    "one".into()
                } else {
                    others.to_string()
                }
            )
        };
        Some((first, why))
    }
    /// Something that did not go as planned, and the way out.
    pub fn note(&self) -> Option<String> {
        if let Some(kept) = self.kept.as_ref().filter(|k| k.partly) {
            return Some(format!(
                "Only part of {}'s result is in your project. Undo takes it out again.",
                self.entries[kept.entry].source
            ));
        }
        let left: Vec<_> = self.left.iter().map(|p| p.display().to_string()).collect();
        (!left.is_empty()).then(|| {
            format!(
                "Alt could not delete {}: something in there belongs to another user. You can delete it yourself.",
                left.join(" and ")
            )
        })
    }
    /// What the reader must know before believing the ranking.
    pub fn caution(&self) -> Option<String> {
        if !self.finished {
            return None;
        }
        let ran = || self.entries.iter().flat_map(|e| &e.checks);
        if let Some(check) = ran().find(|c| c.not_run) {
            return Some(format!(
                "{} could not run, so it says nothing here: {}",
                check.name, check.said
            ));
        }
        if ran().next().is_none() {
            return Some(if self.entries.iter().all(|e| e.turn.files.is_empty()) {
                "Nobody changed a file that Alt can show.".into()
            } else if self.checks.is_empty() {
                "This project has no checks, so nothing here says who did better. Read the changes and decide.".into()
            } else {
                "Nobody was done, so no check ran.".into()
            });
        }
        if self.winner().is_none() {
            let touched = self.entries.iter().any(|e| self.class(e) == 1);
            return Some(if touched {
                "Nobody passed with the tests as they were. Read what was changed in the tests first.".into()
            } else {
                "Nobody passed every check.".into()
            });
        }
        let before = self.before.as_ref()?;
        (!before.is_empty() && before.iter().all(|c| c.passed)).then(|| {
            "The project passed these checks before the job too. They show that nothing broke, not that the job is done.".into()
        })
    }
    pub fn running(&self) -> bool {
        !self.finished && !self.closed
    }
}

/// The result as lines of text, best first.
pub fn table(record: &Record) -> String {
    let mut out = format!("{}\n\n", crate::workflow::one_line(&record.goal));
    for (place, at) in record.ranking().into_iter().enumerate() {
        let e = &record.entries[at];
        let state = match &e.state {
            State::Failed(why) => format!("dropped out: {why}"),
            State::Stopped => "stopped".into(),
            s if !s.over() => "not done yet".into(),
            _ if e.turn.files.is_empty() => e.nothing().into(),
            _ if e.checks.is_empty() => "not checked".into(),
            _ => format!("passed {} of {}", e.passed(), e.checks.len()),
        };
        let kept = record.kept.as_ref();
        let kept = kept.is_some_and(|k| k.entry == at && !k.undone);
        out.push_str(&format!(
            "{}. {:<24} {state} · {} s{} · {} file(s){}\n",
            place + 1,
            e.source,
            e.seconds,
            match &e.cost {
                Some((amount, currency)) => format!(" · {amount:.2} {currency}"),
                None => String::new(),
            },
            e.turn.files.len(),
            if kept { " · kept" } else { "" }
        ));
        for check in e.checks.iter().filter(|c| !c.passed) {
            let what = if check.not_run {
                "could not run"
            } else {
                "failed"
            };
            out.push_str(&format!("   {} {what}: {}\n", check.name, check.said));
        }
        if !e.touched.is_empty() {
            out.push_str(&format!(
                "   It changed what it was checked by: {}\n",
                e.touched.join(", ")
            ));
        }
        if !e.turn.unrestorable.is_empty() {
            out.push_str(&format!(
                "   Too large or not text, so it cannot be kept: {}\n",
                e.turn.unrestorable.join(", ")
            ));
        }
    }
    if let Some((at, why)) = record.winner() {
        out.push_str(&format!("\n{}: {why}.\n", record.entries[at].source));
    }
    if let Some(caution) = record.caution() {
        out.push_str(&format!("\n{caution}\n"));
    }
    if let Some(note) = record.note() {
        out.push_str(&format!("\n{note}\n"));
    }
    if !record.unread.is_empty() {
        out.push_str(&format!(
            "\nThe copies were made without what Alt could not read: {}\n",
            record.unread.join(", ")
        ));
    }
    out
}

fn folder(data: &Path) -> PathBuf {
    data.join("contests")
}
fn file(data: &Path, id: &str) -> Result<PathBuf> {
    ensure!(
        !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
        "That is no contest"
    );
    Ok(folder(data).join(format!("{id}.json")))
}
fn save(data: &Path, record: &Record) -> Result<()> {
    crate::config::atomic_write(
        &file(data, &record.id)?,
        &serde_json::to_vec_pretty(record)?,
    )
}
/// Held while a contest runs, is kept or is closed, by whichever Alt does it.
struct Held(std::fs::File);
impl Drop for Held {
    fn drop(&mut self) {
        // Closing the file is not enough: a program that is just being started has it
        // open too, for a moment, and would keep the lock.
        let _ = FileExt::unlock(&self.0);
    }
}
fn hold(data: &Path, id: &str) -> Result<Held> {
    crate::config::private_dir(&folder(data))?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(file(data, id)?.with_extension("lock"))?;
    lock.try_lock_exclusive()
        .context("This contest is running in another Alt")?;
    Ok(Held(lock))
}
pub fn load(data: &Path, id: &str) -> Result<Record> {
    let path = file(data, id)?;
    let bytes = std::fs::read(&path).with_context(|| format!("No contest {id}"))?;
    serde_json::from_slice(&bytes)
        .with_context(|| format!("{} is damaged; Alt left it as it is", path.display()))
}
/// Every saved contest, newest first.
pub fn all(data: &Path) -> Vec<Record> {
    let mut found: Vec<Record> = std::fs::read_dir(folder(data))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            load(data, name.strip_suffix(".json")?).ok()
        })
        .collect();
    found.sort_by_key(|r| std::cmp::Reverse(r.started));
    found
}
/// The project's contest that still has its copies. One that Alt could not end
/// itself, because it was killed, is ended here with what it had.
pub fn current(data: &Path, project: &Path) -> Result<Option<Record>> {
    let project = project.canonicalize()?;
    let Some(mut record) = all(data)
        .into_iter()
        .find(|r| !r.closed && r.project == project)
    else {
        return Ok(None);
    };
    if record.running()
        && let Ok(_held) = hold(data, &record.id)
    {
        // It may have ended between reading and holding it.
        record = load(data, &record.id)?;
        if record.running() {
            for entry in record.entries.iter_mut().filter(|e| !e.state.over()) {
                entry.state = State::Failed("Alt was closed before it was done".into());
            }
            record.finished = true;
            save(data, &record)?;
        }
    }
    // Only for showing it. While something else uses the project it can wait.
    if record.kept.is_some()
        && let Ok(project) = Project::open_waiting(data, &record.project)
    {
        settle_kept(&project, &mut record)?;
    }
    Ok(Some(record))
}

/// What one result changed, as a diff.
pub fn diff(data: &Path, id: &str, entry: usize) -> Result<String> {
    let record = load(data, id)?;
    let entry = record.entries.get(entry).context("No such result")?;
    ensure!(!record.closed, "The copies of this contest are deleted");
    ensure!(
        !entry.turn.files.is_empty(),
        "{} changed no file that Alt can show",
        entry.source
    );
    Project::open_waiting(data, &entry.copy)?.turn_diff(&entry.turn.id)
}

/// The project's journal knows what is really in it, also after a crash and when
/// the user undid something elsewhere.
fn settle_kept(project: &Project, record: &mut Record) -> Result<()> {
    let Some(kept) = &mut record.kept else {
        return Ok(());
    };
    match project.turn_state(&kept.turn)? {
        (0, 0) => record.kept = None,
        (inside, out) => {
            kept.undone = inside == 0;
            kept.partly = inside > 0 && out > 0;
        }
    }
    Ok(())
}

/// Put one result into the project, as one step that can be undone. Nothing is
/// written when any of its files changed in the project meanwhile. The second
/// value says whether other files did.
pub fn keep(data: &Path, id: &str, at: usize) -> Result<(Record, bool)> {
    let _held = hold(data, id)?;
    let mut record = load(data, id)?;
    ensure!(!record.closed, "The copies of this contest are deleted");
    ensure!(
        record.finished,
        "Wait until every source is done, or stop them"
    );
    let project = Project::open_waiting(data, &record.project)?;
    settle_kept(&project, &mut record)?;
    if let Some(kept) = record.kept.as_ref().filter(|k| !k.undone) {
        anyhow::bail!(
            "The result of {} is in your project already. Undo it first",
            record.entries[kept.entry].source
        );
    }
    let entry = record.entries.get(at).context("No such result")?;
    ensure!(
        !entry.turn.files.is_empty(),
        "{} changed no file that Alt can bring over",
        entry.source
    );
    let changes = Project::open_waiting(data, &entry.copy)?.turn_files(&entry.turn.id)?;
    let same = record.snapshot.is_none() || project.fingerprint().ok() == record.snapshot;
    let source = entry.source.clone();
    let turn = uuid::Uuid::new_v4().to_string();
    // Known before anything is written, so that no crash can lose the way back.
    let last = record.kept.replace(Kept {
        entry: at,
        turn: turn.clone(),
        undone: true,
        partly: false,
    });
    save(data, &record)?;
    let done = project.adopt(&turn, &record.id, &record.goal, &source, changes);
    settle_kept(&project, &mut record)?;
    if record.kept.is_none() {
        record.kept = last;
    }
    save(data, &record)?;
    done?;
    Ok((record, !same))
}

/// Take the kept result out of the project again, or put it back.
pub fn undo(data: &Path, id: &str, undo: bool) -> Result<Record> {
    let _held = hold(data, id)?;
    let mut record = load(data, id)?;
    let project = Project::open_waiting(data, &record.project)?;
    settle_kept(&project, &mut record)?;
    let kept = record.kept.as_ref().context("Nothing was kept yet")?;
    ensure!(kept.partly || kept.undone != undo, "That is done already");
    let done = if undo {
        project.undo_turn(&kept.turn)
    } else {
        project.redo_turn(&kept.turn)
    };
    settle_kept(&project, &mut record)?;
    save(data, &record)?;
    done?;
    Ok(record)
}

/// Delete the copies and what Alt knew about them. The record stays, and says what
/// could not be deleted; that must not keep the user from a new contest.
pub fn close(data: &Path, id: &str) -> Result<Record> {
    let held = hold(data, id)?;
    let mut record = load(data, id)?;
    if !record.closed || !record.left.is_empty() {
        let copies = record.entries.iter().map(|e| &e.copy);
        let known = copies
            .filter(|c| !c.as_os_str().is_empty())
            .flat_map(|c| [Project::state_dir(data, c), crate::redteam::folder(data, c)]);
        record.left = std::iter::once(data.join(COPIES).join(&record.id))
            .chain(known)
            .filter(|folder| copy::remove(folder).is_err())
            .collect();
        for entry in record.entries.iter_mut().filter(|e| !e.state.over()) {
            entry.state = State::Failed("Alt was closed before it was done".into());
        }
        record.finished = true;
        record.closed = true;
        save(data, &record)?;
    }
    drop(held);
    let _ = std::fs::remove_file(file(data, id)?.with_extension("lock"));
    Ok(record)
}

/// Take a closed contest off the list.
pub fn forget(data: &Path, id: &str) -> Result<()> {
    let record = load(data, id)?;
    ensure!(record.closed, "Close this contest first");
    if !record.left.is_empty() {
        let _ = close(data, id);
    }
    std::fs::remove_file(file(data, id)?)?;
    Ok(())
}

/// Its conversations belong to the project, not to a folder that will be deleted,
/// and wait under Archived so they do not crowd the user's own.
fn settle(data: &Path, project: &Path, session: &str) -> Result<()> {
    let store = Store::open(data)?;
    store.move_to(session, project)?;
    store.archive(session, true)
}

#[cfg(test)]
mod tests;
