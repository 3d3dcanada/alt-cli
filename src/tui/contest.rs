//! The Contest page: who takes part, what happens meanwhile, and what to keep.
//! The work itself is in `crate::contest`; here it is only started, answered and
//! shown.
use super::app::*;
use crate::{
    config::Provider,
    contest::{self, Ask, Contest, MOST, News, Order, Record, Start, State},
    project::{Policy, Project},
    redteam::Untrusted,
};
use anyhow::{Context, Result, ensure};
use crossterm::event::{KeyCode, KeyEvent};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

/// What can be chosen below the job, by keyboard focus from 1.
pub const CHOICES: [&str; 4] = ["Sources", "Checks", "Time", "Access"];

/// What was read about a project's contests, away from the screen.
pub struct Look {
    of: PathBuf,
    open: Result<Option<Record>>,
    past: Vec<Record>,
    checks: Option<Vec<String>>,
}
pub enum Heard {
    News(Option<News>),
    Look(Box<Look>),
    /// A result was kept, undone or closed: the record now and what to say.
    Did(Box<Result<(Record, String)>>),
}

/// What only matters while a source works.
#[derive(Default)]
pub struct Live {
    pub doing: String,
    pub said: String,
    since: Option<Instant>,
    waited: Duration,
    waiting: Option<Instant>,
}
impl Live {
    pub fn seconds(&self) -> u64 {
        let now = self.waiting.map_or(Duration::ZERO, |w| w.elapsed());
        self.since.map_or(0, |s| {
            s.elapsed().saturating_sub(self.waited + now).as_secs()
        })
    }
    fn wait(&mut self, waiting: bool) {
        if waiting {
            self.waiting.get_or_insert_with(Instant::now);
        } else if let Some(since) = self.waiting.take() {
            self.waited += since.elapsed();
        }
    }
}

pub struct Arena {
    /// Saved connections the user ticked.
    pub picked: Vec<String>,
    /// The longest one source may work.
    pub minutes: u64,
    /// Before a contest: 0 is the job, then one of `CHOICES`.
    pub focus: usize,
    /// During and after one: the entry looked at.
    pub selected: usize,
    pub scroll: u16,
    /// The project's contest that is not closed yet.
    record: Option<Record>,
    /// A closed one the user looks at.
    old: Option<Record>,
    pub past: Vec<Record>,
    /// The project's checks; none while they are being read.
    pub checks: Option<Vec<String>>,
    pub asks: Vec<Ask>,
    pub live: Vec<Live>,
    /// Being looked at, copied, kept or deleted.
    pub busy: Option<&'static str>,
    pub problem: Option<String>,
    /// What the panel shows, laid out for one width.
    pub laid: Option<(u64, std::rc::Rc<Vec<ratatui::text::Line<'static>>>)>,
    run: Option<Contest>,
    /// The project the rest was read for.
    of: Option<PathBuf>,
    /// What was read may be out of date.
    stale: bool,
    looking: bool,
    tx: mpsc::UnboundedSender<Heard>,
    rx: mpsc::UnboundedReceiver<Heard>,
}
impl Default for Arena {
    fn default() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            picked: Vec::new(),
            minutes: 60,
            focus: 0,
            selected: 0,
            scroll: 0,
            record: None,
            old: None,
            past: Vec::new(),
            checks: None,
            asks: Vec::new(),
            live: Vec::new(),
            busy: None,
            problem: None,
            laid: None,
            run: None,
            of: None,
            stale: false,
            looking: false,
            tx,
            rx,
        }
    }
}
impl Arena {
    /// Whether this Alt runs one now.
    pub fn running(&self) -> bool {
        self.run.is_some()
    }
    /// What the page shows, or none when a new one can be set up.
    pub fn shown(&self) -> Option<&Record> {
        self.old
            .as_ref()
            .or_else(|| self.record.as_ref().filter(|r| !r.closed))
    }
    /// It runs, but in another Alt.
    pub fn elsewhere(&self) -> bool {
        self.run.is_none() && self.old.is_none() && self.shown().is_some_and(Record::running)
    }
    /// The next thing to react to; pending while nothing happens.
    pub async fn next(&mut self) -> Heard {
        std::future::poll_fn(|cx| {
            use std::task::Poll;
            if let Some(run) = &mut self.run
                && let Poll::Ready(news) = run.news.poll_recv(cx)
            {
                return Poll::Ready(Heard::News(news));
            }
            match self.rx.poll_recv(cx) {
                Poll::Ready(Some(heard)) => Poll::Ready(heard),
                _ => Poll::Pending,
            }
        })
        .await
    }
    /// End it and wait until what the sources changed is recorded.
    pub async fn stop(&mut self) {
        if let Some(mut run) = self.run.take() {
            return run.stop().await;
        }
        // A result that is just being kept or undone is written to its end.
        while self.busy.is_some() {
            match tokio::time::timeout(Duration::from_secs(30), self.rx.recv()).await {
                Ok(Some(Heard::News(_) | Heard::Look(_))) => {}
                _ => self.busy = None,
            }
        }
    }
    fn order(&self, order: Order) {
        if let Some(run) = &self.run {
            run.order(order);
        }
    }
    fn select(&mut self, at: usize) {
        self.selected = at;
        self.scroll = 0;
    }
}

fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}
pub fn files(n: usize) -> String {
    plural(n, "file")
}
pub fn clock(seconds: u64) -> String {
    match seconds / 3600 {
        0 => format!("{}:{:02}", seconds / 60, seconds % 60),
        h => format!("{h}:{:02}:{:02}", seconds / 60 % 60, seconds % 60),
    }
}

impl App {
    /// The page was opened: what is known about the project may be old.
    pub(super) fn contest_opened(&mut self) {
        self.contest.stale = true;
        self.contest_look();
    }

    /// Read the project's contests and checks when they are not known yet.
    pub fn contest_look(&mut self) {
        let project = self.preferences.project.clone();
        let arena = &mut self.contest;
        let settled = arena.run.is_none() && arena.busy.is_none();
        let known = arena.of.as_ref() == Some(&project) && !arena.stale;
        // Somebody else's contest goes on without telling this Alt.
        let other = arena.elsewhere() && self.page == Page::Contest;
        // The answer to an open question may change what there is to read.
        let asked = self.job.is_some() || self.dialog.is_some();
        if arena.looking || !settled || known && !other || arena.of.is_some() && asked {
            return;
        }
        arena.looking = true;
        arena.stale = false;
        if arena.of.as_ref() != Some(&project) {
            arena.of = Some(project.clone());
            (arena.record, arena.old, arena.checks) = (None, None, None);
            arena.past.clear();
        }
        let (root, tx) = (self.root.clone(), arena.tx.clone());
        std::thread::spawn(move || {
            let open = contest::current(&root, &project);
            let home = project.canonicalize().unwrap_or_else(|_| project.clone());
            let mut past = contest::all(&root);
            past.retain(|r| r.closed && r.project == home);
            past.truncate(5);
            let checks = Project::open_waiting(&root, &project)
                .and_then(|p| p.checks())
                .map(|all| all.into_iter().map(|c| c.name).collect())
                .ok();
            let _ = tx.send(Heard::Look(Box::new(Look {
                of: project,
                open,
                past,
                checks,
            })));
        });
    }

    pub fn contest_heard(&mut self, heard: Heard) {
        match heard {
            Heard::Look(look) => {
                self.contest.looking = false;
                // The project was changed, or a contest began, in the meantime.
                if self.contest.of.as_ref() != Some(&look.of) || self.contest.running() {
                    return;
                }
                self.contest.past = look.past;
                self.contest.checks = look.checks;
                match look.open {
                    Ok(open) => {
                        let new = open.as_ref().map(|r| &r.id)
                            != self.contest.record.as_ref().map(|r| &r.id);
                        let first = open.as_ref().and_then(|r| r.ranking().first().copied());
                        self.contest.record = open;
                        self.contest.problem = None;
                        if new {
                            self.contest.select(first.unwrap_or(0));
                        }
                    }
                    Err(error) => self.contest.problem = Some(format!("{error:#}")),
                }
            }
            Heard::Did(done) => {
                self.contest.busy = None;
                self.contest.stale = true;
                match *done {
                    Ok((record, say)) => {
                        if record.closed {
                            self.contest.past.insert(0, record);
                            self.contest.record = None;
                        } else {
                            self.contest.record = Some(record);
                        }
                        self.notify(say);
                    }
                    Err(error) => self.error(error),
                }
            }
            Heard::News(Some(news)) => self.contest_news(news),
            Heard::News(None) => {
                self.contest.run = None;
                self.contest.busy = None;
                self.contest.stale = true;
            }
        }
    }

    fn contest_news(&mut self, news: News) {
        let away = self.page != Page::Contest;
        let arena = &mut self.contest;
        let mut say = None;
        match news {
            News::Record(record) => {
                let record = *record;
                arena.busy = None;
                if arena.live.len() != record.entries.len() {
                    // It has begun, so the job is no longer an unsent text.
                    self.contest_editor.clear();
                    arena.live = record.entries.iter().map(|_| Live::default()).collect();
                    arena.old = None;
                    arena.select(0);
                    say = Some(format!(
                        "The contest has begun: {} sources, each in its own copy.",
                        record.entries.len()
                    ));
                }
                let before = arena.record.as_ref().filter(|r| r.id == record.id);
                for (at, entry) in record.entries.iter().enumerate() {
                    let was = before.map(|r| &r.entries[at].state);
                    if was == Some(&entry.state) {
                        continue;
                    }
                    let live = &mut arena.live[at];
                    live.doing.clear();
                    if entry.state == State::Working {
                        live.since = Some(Instant::now());
                    }
                    if let State::Failed(reason) = &entry.state {
                        say = Some(format!("{} dropped out: {reason}", entry.source));
                    }
                }
                if record.finished {
                    let best = record.winner();
                    arena.run = None;
                    arena.asks.clear();
                    arena.select(record.ranking().first().copied().unwrap_or(0));
                    say = Some(match best {
                        Some((at, _)) => {
                            format!("Contest finished. {} did best.", record.entries[at].source)
                        }
                        None => "Contest finished. Read the results and decide.".into(),
                    });
                }
                arena.record = Some(record);
            }
            News::Ask(ask) => {
                if let Some(live) = arena.live.get_mut(ask.entry) {
                    live.wait(true);
                }
                if arena.asks.is_empty() {
                    arena.scroll = 0;
                    let who = arena.record.as_ref().map(|r| &r.entries[ask.entry].source);
                    say = who
                        .filter(|_| away)
                        .map(|who| format!("{who} asks something in the contest (Alt+3)."));
                }
                arena.asks.push(ask);
            }
            News::Settled(at) => {
                arena.asks.retain(|a| a.entry != at);
                if let Some(live) = arena.live.get_mut(at) {
                    live.wait(false);
                }
            }
            News::Said(at, text) => {
                if let Some(live) = arena.live.get_mut(at)
                    && live.said.len() < 200_000
                {
                    live.said.push_str(&text);
                }
            }
            News::Doing(at, what) => {
                if let Some(live) = arena.live.get_mut(at) {
                    live.doing = what;
                }
            }
            News::Refused(error) => {
                arena.run = None;
                arena.busy = None;
                arena.stale = true;
                match error.downcast::<Untrusted>() {
                    Ok(asked) => self.ask_trust(asked, Some("contest-start")),
                    Err(error) => self.error(error),
                }
            }
        }
        if let Some(say) = say {
            self.notify(say);
        }
    }

    /// Something with the open contest that may take a while.
    fn contest_do<F>(&mut self, label: &'static str, work: F) -> Result<()>
    where
        F: FnOnce(&Path, &str) -> Result<(Record, String)> + Send + 'static,
    {
        ensure!(self.contest.busy.is_none(), "Wait for the current step");
        let record = self.contest.record.as_ref().context("No open contest")?;
        ensure!(
            record.finished,
            "Wait until every source is done, or stop them"
        );
        self.contest.busy = Some(label);
        let (root, id, tx) = (
            self.root.clone(),
            record.id.clone(),
            self.contest.tx.clone(),
        );
        std::thread::spawn(move || {
            let _ = tx.send(Heard::Did(Box::new(work(&root, &id))));
        });
        Ok(())
    }

    fn contest_start(&mut self) -> Result<()> {
        ensure!(
            !self.contest.running() && self.contest.busy.is_none(),
            "A contest is running already"
        );
        ensure!(
            self.contest.record.as_ref().is_none_or(|r| r.closed),
            "Close the last contest first"
        );
        // The copies must all start from the same files.
        ensure!(
            !self.busy && !self.connecting,
            "Wait for the current answer or stop it, then start the contest"
        );
        let goal = self.contest_editor.text.trim().to_owned();
        ensure!(!goal.is_empty(), "Say what should be done first");
        ensure!(
            self.config.profiles.len() >= 2,
            "A contest needs two sources. Add another one on Sources"
        );
        let sources: Vec<_> = self
            .contest
            .picked
            .iter()
            .filter_map(|n| Some((n.clone(), self.config.profiles.get(n)?.clone())))
            .collect();
        if sources.len() < 2 {
            self.contest_picker(0);
            self.notify("Tick two to four sources, then start.");
            return Ok(());
        }
        ensure!(
            self.engine_ready() || sources.iter().all(|(_, p)| p.provider == Provider::Agent),
            crate::runtime::ENGINE_MISSING
        );
        // Two models rarely fit on one computer. The open conversation connects again
        // with its next message.
        if self.active_profile().is_some_and(|p| contest::local(&p))
            && sources.iter().any(|(_, p)| contest::local(p))
        {
            self.workspace = None;
            self.connected = false;
        }
        self.set_page(Page::Contest);
        self.contest.live.clear();
        self.contest.asks.clear();
        self.contest.old = None;
        self.contest.of = Some(self.preferences.project.clone());
        self.contest.busy = Some("Looking at the project before copying it");
        self.contest.run = Some(Contest::start(Start {
            data: self.root.clone(),
            engine: self.requested_engine.clone(),
            preferences: self.preferences.clone(),
            sources,
            goal,
            brief: self.brief.clone(),
            limit: Duration::from_secs(self.contest.minutes * 60),
        }));
        Ok(())
    }

    /// Entry the user acts on: the one named, else the one looked at.
    fn contest_entry(&self, state: &Value) -> Result<(usize, &Record)> {
        let record = self.contest.shown().context("There is no contest yet")?;
        let at = state["index"]
            .as_u64()
            .map_or(self.contest.selected, |i| i as usize);
        ensure!(at < record.entries.len(), "No such result");
        Ok((at, record))
    }

    pub(super) fn manage_contest(&mut self, action: &str, state: Value) -> Result<()> {
        match action {
            "contest-open" => self.set_page(Page::Contest),
            "contest-focus" => {
                self.nav_focus = false;
                self.contest.focus = 0;
            }
            "contest-start" => self.contest_start()?,
            "contest-pick" => self.contest_picker(0),
            "contest-pick-toggle" | "contest-toggle" => {
                let name = state["name"].as_str().context("Missing source")?.to_owned();
                let picked = &mut self.contest.picked;
                if let Some(at) = picked.iter().position(|n| *n == name) {
                    picked.remove(at);
                } else {
                    ensure!(
                        picked.len() < MOST,
                        "A contest has at most {MOST} sources; untick one first"
                    );
                    picked.push(name);
                }
                if action == "contest-pick-toggle" {
                    self.contest_picker(state["index"].as_u64().unwrap_or(0) as usize);
                }
            }
            "contest-picked" => {}
            "contest-checks" => {
                self.contest.stale = true;
                self.task_action("task-configure")?;
            }
            "contest-time" => {
                let items = [15, 30, 60, 120, 240]
                    .map(|minutes| {
                        (
                            span(minutes),
                            if minutes == self.contest.minutes {
                                "Chosen now".into()
                            } else {
                                String::new()
                            },
                            "contest-minutes".to_owned(),
                            json!({"minutes":minutes}),
                        )
                    })
                    .into();
                self.manager_menu(
                    "How long may one source work?",
                    "Alt stops it then. Time it waits for your answer does not count.",
                    items,
                );
            }
            "contest-minutes" => {
                self.contest.minutes = state["minutes"].as_u64().unwrap_or(60);
            }
            "contest-access" => self.task_action("access")?,
            "contest-example" => {
                let text = state["text"].as_str().unwrap_or_default();
                self.contest_editor.replace(text);
                self.contest.focus = 0;
            }
            "contest-select" => {
                let (at, _) = self.contest_entry(&state)?;
                self.contest.select(at);
            }
            "contest-question" => self.contest_question()?,
            "contest-answer" => self.contest_answer(&state)?,
            "contest-allow-all" => self.manager_confirm(
                "Allow the rest of this contest?",
                "Every source may then run commands without asking, with your account's access, until this contest ends. Alt still asks when a request names your project itself instead of the copy.".into(),
                "contest-allow-all-yes",
                json!({}),
            ),
            "contest-allow-all-yes" => {
                self.contest.order(Order::AllowAll);
                self.contest.asks.retain(|a| a.outside);
                for (at, live) in self.contest.live.iter_mut().enumerate() {
                    live.wait(self.contest.asks.iter().any(|a| a.entry == at));
                }
            }
            "contest-stop" => {
                let (at, record) = self.contest_entry(&state)?;
                ensure!(self.contest.running(), "No contest is running");
                let entry = &record.entries[at];
                ensure!(!entry.state.over(), "{} is done already", entry.source);
                let say = format!("Stopping {}. What it changed so far stays readable.", entry.source);
                self.contest.order(Order::Stop(Some(at)));
                self.notify(say);
            }
            "contest-stop-all" => {
                ensure!(self.contest.running(), "No contest is running");
                self.manager_confirm(
                    "Stop the contest?",
                    "Every source that still works stops now. What each one changed so far stays readable, and your project stays as it is.".into(),
                    "contest-stop-yes",
                    json!({}),
                );
            }
            "contest-stop-yes" => {
                self.contest.order(Order::Stop(None));
                self.notify("Stopping the contest.");
            }
            "contest-changes" => {
                let (at, record) = self.contest_entry(&state)?;
                let (root, id) = (self.root.clone(), record.id.clone());
                let title = format!("Changes by {}", record.entries[at].source);
                self.launch_io("Reading the changes", move || {
                    Ok(JobResult::Notice(title, contest::diff(&root, &id, at)?))
                })?;
            }
            "contest-keep" => self.contest_keep(&state)?,
            "contest-undo" | "contest-redo" => {
                let undo = action == "contest-undo";
                self.contest_do("Changing your project", move |root, id| {
                    let record = contest::undo(root, id, undo)?;
                    let say = if undo {
                        "Undone. Your project is as it was before you kept the result."
                    } else {
                        "The result is back in your project."
                    };
                    Ok((record, say.into()))
                })?;
            }
            "contest-continue" => {
                let record = self.contest.shown().context("There is no contest yet")?;
                let kept = record.kept.as_ref().filter(|k| !k.undone);
                let kept = kept.context("Keep a result first, so the conversation finds its files")?;
                let entry = &record.entries[kept.entry];
                let messages = vec![
                    ("User".into(), record.goal.clone()),
                    ("Assistant".into(), entry.answer.clone()),
                ];
                let (name, id) = (entry.source.clone(), record.id.clone());
                self.carry_on(&name, messages, "the contest", id)?;
            }
            "contest-copy" => {
                let (at, record) = self.contest_entry(&state)?;
                let answer = record.entries[at].answer.clone();
                self.copy(answer);
            }
            "contest-close" => {
                let record = self.contest.record.as_ref().context("No open contest")?;
                ensure!(!record.running(), "Stop the contest first");
                let count = record.entries.len() as u64;
                let kept = record.kept.as_ref().filter(|k| !k.undone);
                self.manager_confirm(
                    "Close this contest?",
                    format!(
                        "The {count} copies are deleted; they hold about {}. {}\n\nThe goal, the results and the answers stay under Earlier contests.",
                        crate::models::human_bytes(record.size * count),
                        match kept {
                            Some(k) => format!(
                                "The result of {} stays in your project, but this page can no longer undo it.",
                                record.entries[k.entry].source
                            ),
                            None => "You kept no result, so the changes in them are gone after that.".into(),
                        }
                    ),
                    "contest-close-yes",
                    json!({}),
                );
            }
            "contest-close-yes" => self.contest_do("Deleting the copies", |root, id| {
                let record = contest::close(root, id)?;
                let say = match record.note().filter(|_| !record.left.is_empty()) {
                    Some(note) => format!("Contest closed. {note}"),
                    None => "Contest closed; its copies are deleted.".into(),
                };
                Ok((record, say))
            })?,
            "contest-past" => {
                let at = state["index"].as_u64().unwrap_or(0) as usize;
                let record = self.contest.past.get(at).context("That one is gone")?.clone();
                let first = record.ranking().first().copied().unwrap_or(0);
                self.contest.old = Some(record);
                self.contest.select(first);
            }
            "contest-back" => {
                self.contest.old = None;
                self.contest.select(0);
            }
            "contest-forget" => {
                let old = self.contest.old.as_ref().context("Open an earlier contest first")?;
                contest::forget(&self.root, &old.id)?;
                let id = old.id.clone();
                self.contest.past.retain(|r| r.id != id);
                self.contest.old = None;
                self.notify("Removed from the list. Its conversations stay under Archived.");
            }
            _ => anyhow::bail!("Unknown contest action {action}"),
        }
        Ok(())
    }

    /// Only the request the user saw is answered.
    fn contest_answer(&mut self, state: &Value) -> Result<()> {
        let arena = &mut self.contest;
        let at = arena
            .asks
            .iter()
            .position(|a| state["entry"] == a.entry && state["id"] == a.id)
            .context("That question is settled already")?;
        let Ask { entry, id, .. } = arena.asks.remove(at);
        let allow = state["allow"] == true;
        arena.scroll = 0;
        if !arena.asks.iter().any(|a| a.entry == entry)
            && let Some(live) = arena.live.get_mut(entry)
        {
            live.wait(false);
        }
        arena.order(Order::Answer { entry, id, allow });
        Ok(())
    }

    /// The question on screen, as what an answer to it needs.
    pub fn contest_asked(&self, allow: bool) -> Option<Value> {
        let ask = self.contest.asks.first()?;
        Some(json!({"entry":ask.entry,"id":ask.id,"allow":allow}))
    }
    fn contest_question(&mut self) -> Result<()> {
        let (Some(yes), Some(no)) = (self.contest_asked(true), self.contest_asked(false)) else {
            anyhow::bail!("Nobody asks anything now");
        };
        self.set_page(Page::Contest);
        let answer = || "contest-answer".to_owned();
        self.manager_menu(
            "What should Alt answer?",
            "The request is on the Contest page. It runs with your account's access.",
            vec![
                ("Allow it once".into(), String::new(), answer(), yes),
                (
                    "No".into(),
                    "The source goes on without it".into(),
                    answer(),
                    no,
                ),
                (
                    "Allow the rest of this contest…".into(),
                    "For every source".into(),
                    "contest-allow-all".into(),
                    json!({}),
                ),
            ],
        );
        Ok(())
    }

    fn contest_keep(&mut self, state: &Value) -> Result<()> {
        let (at, record) = self.contest_entry(state)?;
        ensure!(!record.closed, "The copies of this contest are deleted");
        ensure!(
            record.finished,
            "Wait until every source is done, or stop them"
        );
        // An answer that is being written right now would mix with it.
        ensure!(
            !self.busy && !self.connecting,
            "Wait for the current answer or stop it, then keep the result"
        );
        let entry = &record.entries[at];
        let name = entry.source.clone();
        let best = record.winner().map(|w| w.0);
        if best != Some(at) && state["sure"] != true {
            let why = match (&entry.state, best) {
                (State::Failed(reason), _) => format!("It dropped out: {reason}."),
                (State::Stopped, _) => "You stopped it before it was done.".into(),
                _ if entry.checks.is_empty() => {
                    "No check ran on it, so nobody but you can tell whether it is right.".into()
                }
                _ if entry.passed() < entry.checks.len() => format!(
                    "It passed {} of {}.",
                    entry.passed(),
                    plural(entry.checks.len(), "check")
                ),
                _ if !entry.touched.is_empty() => format!(
                    "It changed what it was checked by: {}.",
                    entry.touched.join(", ")
                ),
                (_, Some(best)) => {
                    format!("{} did better by the checks.", record.entries[best].source)
                }
                _ => "The checks do not speak for it.".into(),
            };
            self.manager_confirm(
                &format!("Keep the result of {name}?"),
                format!(
                    "{why}\n\nIts changes go into your project as one step that you can undo here."
                ),
                "contest-keep",
                json!({"index":at,"sure":true}),
            );
            return Ok(());
        }
        self.contest_do("Bringing the result into your project", move |root, id| {
            let (record, moved) = contest::keep(root, id, at)?;
            let mut say = format!(
                "Kept {}'s result: {} changed in your project. U undoes it.",
                name,
                files(record.entries[at].turn.files.len())
            );
            if moved {
                say.push_str(
                    " Other files changed since the contest began, so run your checks again.",
                );
            }
            Ok((record, say))
        })
    }

    fn contest_picker(&mut self, selected: usize) {
        if self.config.profiles.len() < 2 {
            self.set_page(Page::Connections);
            self.notify("Add two sources here first, then let them compete.");
            return;
        }
        self.set_page(Page::Contest);
        let picked = self.contest.picked.clone();
        self.tick_menu(
            "Who takes part?",
            &format!(
                "{} of {MOST} chosen. Enter ticks or unticks a source; a contest needs two. Each one counts against its own plan or key.",
                picked.len()
            ),
            &picked,
            "contest",
            selected,
        );
    }

    /// What the contest can do now, for the palette.
    pub(super) fn contest_commands(&self) -> Vec<(String, String, MenuAction)> {
        let mut found = Vec::new();
        let mut add = |label: String, hint: &str, action: &str, state: Value| {
            found.push((
                format!("Contest: {label}"),
                hint.to_owned(),
                MenuAction::Manager {
                    action: action.into(),
                    state,
                },
            ));
        };
        let Some(record) = self.contest.shown() else {
            return found;
        };
        if self.contest.running() {
            if !self.contest.asks.is_empty() {
                add(
                    "answer the question".into(),
                    "A source waits for you",
                    "contest-question",
                    json!({}),
                );
            }
            add("stop".into(), "Every source", "contest-stop-all", json!({}));
        }
        if !record.finished || record.closed {
            return found;
        }
        match &record.kept {
            Some(k) if !k.undone => {
                add(
                    "undo the kept result".into(),
                    "Your project as it was before",
                    "contest-undo",
                    json!({}),
                );
                add(
                    format!("go on with {}", record.entries[k.entry].source),
                    "Open the kept result as a conversation",
                    "contest-continue",
                    json!({}),
                );
            }
            _ => {
                for at in record.ranking() {
                    let entry = &record.entries[at];
                    if !entry.turn.files.is_empty() {
                        add(
                            format!("keep the result of {}", entry.source),
                            "Its changes go into your project; you can undo it",
                            "contest-keep",
                            json!({"index":at}),
                        );
                    }
                }
            }
        }
        add(
            "close".into(),
            "Deletes the copies",
            "contest-close",
            json!({}),
        );
        found
    }

    pub(super) fn contest_key(&mut self, key: KeyEvent) -> Result<()> {
        let Some(record) = self.contest.shown() else {
            return self.contest_setup_key(key);
        };
        let count = record.entries.len();
        let order: Vec<usize> = if record.finished {
            record.ranking()
        } else {
            (0..count).collect()
        };
        let old = record.closed;
        let kept = record.kept.clone();
        let running = self.contest.running();
        let writing = running
            && record
                .entries
                .get(self.contest.selected)
                .is_some_and(|e| !e.state.over());
        let action = match key.code {
            KeyCode::Up | KeyCode::Down => {
                let at = order
                    .iter()
                    .position(|i| *i == self.contest.selected)
                    .unwrap_or(0);
                let to = if key.code == KeyCode::Up {
                    at.saturating_sub(1)
                } else {
                    (at + 1).min(count.saturating_sub(1))
                };
                if to != at {
                    self.contest.select(order[to]);
                }
                return Ok(());
            }
            KeyCode::PageDown | KeyCode::PageUp => {
                let arena = &mut self.contest;
                // An answer that is still written is read from its end.
                let on = (key.code == KeyCode::PageDown) != (arena.asks.is_empty() && writing);
                arena.scroll = if on {
                    arena.scroll.saturating_add(6)
                } else {
                    arena.scroll.saturating_sub(6)
                };
                return Ok(());
            }
            KeyCode::Esc if old => "contest-back",
            KeyCode::Delete if old => "contest-forget",
            KeyCode::Char('p') => "contest-copy",
            _ if old => return Ok(()),
            KeyCode::Char(c @ ('a' | 'n')) if running => {
                return match self.contest_asked(c == 'a') {
                    Some(state) => self.manager_action("contest-answer", state),
                    None => Ok(()),
                };
            }
            KeyCode::Char('l') if running && !self.contest.asks.is_empty() => "contest-allow-all",
            KeyCode::Enter if running && !self.contest.asks.is_empty() => "contest-question",
            KeyCode::Char('x') if running => "contest-stop",
            KeyCode::Esc if running => "contest-stop-all",
            _ if running || self.contest.elsewhere() => return Ok(()),
            KeyCode::Enter | KeyCode::Char('d') => "contest-changes",
            KeyCode::Char('k') => "contest-keep",
            KeyCode::Char('u') => match kept {
                Some(k) if k.undone => "contest-redo",
                _ => "contest-undo",
            },
            KeyCode::Char('g') => "contest-continue",
            KeyCode::Char('c') | KeyCode::Delete => "contest-close",
            _ => return Ok(()),
        };
        self.manager_action(action, json!({}))
    }

    fn contest_setup_key(&mut self, key: KeyEvent) -> Result<()> {
        let editor = &self.contest_editor;
        let last_line = !editor.text[editor.cursor..].contains('\n');
        let last = CHOICES.len() + self.contest.past.len();
        let focus = self.contest.focus.min(last);
        match key.code {
            KeyCode::F(2) => return self.manager_action("contest-pick", json!({})),
            KeyCode::Enter if focus > CHOICES.len() => {
                let index = focus - CHOICES.len() - 1;
                return self.manager_action("contest-past", json!({"index":index}));
            }
            KeyCode::Enter if focus > 0 => {
                return self.manager_action(choice_action(focus - 1), json!({}));
            }
            KeyCode::Enter if key.modifiers.is_empty() => {
                return self.manager_action("contest-start", json!({}));
            }
            KeyCode::Down if focus > 0 || last_line => self.contest.focus = (focus + 1).min(last),
            KeyCode::Up if focus > 0 => self.contest.focus = focus - 1,
            KeyCode::Esc => self.contest.focus = 0,
            _ => {
                self.contest.focus = 0;
                self.contest_editor.key(key, true);
            }
        }
        Ok(())
    }

    /// What each of `CHOICES` is set to, and whether that needs attention.
    pub fn contest_choice(&self, at: usize) -> (String, bool) {
        match CHOICES[at] {
            "Sources" => match self.contest.picked.as_slice() {
                [] => ("tick two to four".into(), true),
                [one] => (format!("{one} · one more at least"), true),
                all => (all.join(" · "), false),
            },
            "Checks" => match self.contest.checks.as_deref() {
                None => ("reading…".into(), false),
                Some([]) => ("none yet, so you decide · set one up".into(), true),
                Some([one]) => (format!("{one} decides"), false),
                Some(all) => (format!("{} decide", all.join(", ")), false),
            },
            "Time" => (format!("up to {} each", span(self.contest.minutes)), false),
            _ => match self.preferences.access_policy {
                Policy::Guided => (
                    "Guided changes · more than editing the copy asks you".into(),
                    false,
                ),
                Policy::Trusted => (
                    "Full access · a terminal too; its commands ask you".into(),
                    false,
                ),
                Policy::ReviewOnly => ("Review only · nobody could change a file".into(), true),
            },
        }
    }
}

pub fn choice_action(at: usize) -> &'static str {
    [
        "contest-pick",
        "contest-checks",
        "contest-time",
        "contest-access",
    ][at]
}
fn span(minutes: u64) -> String {
    match minutes {
        60 => "1 hour".into(),
        m if m > 60 => format!("{} hours", m / 60),
        m => format!("{m} minutes"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        contest::{Checked, Entry},
        turns::{Turn, TurnFile},
    };
    use ratatui::{Terminal, backend::TestBackend};

    struct Desk {
        app: App,
        _folders: [tempfile::TempDir; 2],
    }
    fn desk() -> Desk {
        let (data, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut app = App::load(data.path().into(), "goose".into(), None).unwrap();
        app.motion.level = super::super::motion::Level::Off;
        app.preferences.project = work.path().into();
        app.turn_to(Page::Contest);
        Desk {
            app,
            _folders: [data, work],
        }
    }
    fn screen(app: &mut App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal
            .draw(|frame| super::super::view::draw(frame, app))
            .unwrap();
        terminal.backend().to_string()
    }
    fn entry(source: &str, state: State, passed: bool) -> Entry {
        Entry {
            source: source.into(),
            state,
            checks: vec![Checked {
                name: "test".into(),
                passed,
                said: "said why".into(),
                not_run: false,
            }],
            turn: Turn {
                files: vec![TurnFile {
                    change: String::new(),
                    path: "src/a.rs".into(),
                    added: 1,
                    removed: 2,
                    kind: "changed".into(),
                }],
                ..Turn::default()
            },
            answer: "All done.".into(),
            ..Entry::default()
        }
    }
    fn record(app: &App) -> Record {
        Record {
            id: "one".into(),
            project: app.preferences.project.canonicalize().unwrap(),
            goal: "Do it".into(),
            finished: true,
            checks: vec!["test".into()],
            entries: vec![
                entry("First", State::Done, false),
                entry("Second", State::Done, true),
                entry("Third", State::Failed("no plan left".into()), false),
            ],
            ..Record::default()
        }
    }
    fn press(app: &mut App, code: KeyCode) {
        app.key(KeyEvent::from(code)).unwrap();
    }

    #[test]
    fn a_question_is_answered_only_while_it_is_the_one_on_screen() {
        let mut desk = desk();
        let app = &mut desk.app;
        let mut now = record(app);
        now.finished = false;
        now.entries
            .iter_mut()
            .for_each(|e| e.state = State::Working);
        app.contest_news(News::Record(Box::new(now)));
        for (entry, id, outside) in [(0, 7, false), (1, 7, true), (1, 8, false)] {
            app.contest_news(News::Ask(Ask {
                entry,
                id: json!(id),
                params: json!({"toolCall":{"title":format!("Ask {entry}{id}"),"rawInput":{"command":"make"}}}),
                outside,
            }));
        }
        for (width, height) in [(60, 18), (80, 24), (140, 45)] {
            let text = screen(app, width, height);
            assert!(text.contains("First asks you · 2 more"), "{text}");
            assert!(
                text.contains("Ask 07") && text.contains("Allow once"),
                "{text}"
            );
        }
        let seen = app.contest_asked(true).unwrap();
        // It is settled while the user reads; the click must not reach the next one.
        app.contest_news(News::Settled(0));
        assert!(app.manager_action("contest-answer", seen).is_err());
        assert_eq!(app.contest.asks.len(), 2);
        let text = screen(app, 80, 24);
        assert!(text.contains("names your project itself"), "{text}");
        // Allowing the rest leaves that one to the user.
        app.manager_action("contest-allow-all-yes", json!({}))
            .unwrap();
        assert_eq!(app.contest.asks.len(), 1);
        assert!(app.contest.asks[0].outside);
        let seen = app.contest_asked(false).unwrap();
        app.manager_action("contest-answer", seen).unwrap();
        assert!(app.contest.asks.is_empty());
    }

    #[test]
    fn results_are_ranked_explained_and_kept_only_after_a_look() {
        let mut desk = desk();
        let app = &mut desk.app;
        let done = record(app);
        app.contest_news(News::Record(Box::new(done.clone())));
        assert_eq!(app.contest.selected, 1, "the winner is looked at first");
        for (width, height) in [(60, 18), (80, 24), (140, 45)] {
            let text = screen(app, width, height);
            for part in ["★ Second", "The only one to pass", "Keep Second"] {
                assert!(text.contains(part), "{part}\n{text}");
            }
            let at = |name: &str| text.find(name).unwrap();
            assert!(
                at("Second ") < at("First ") && at("First ") < at("Third "),
                "{text}"
            );
        }
        press(app, KeyCode::Down);
        assert!(screen(app, 80, 24).contains("test failed: said why"));
        press(app, KeyCode::Char('k'));
        let Some(Dialog::Confirm { body, .. }) = &app.dialog else {
            panic!("a result that failed was kept without a question")
        };
        assert!(body.contains("passed 0 of 1"), "{body}");
        app.dialog = None;
        press(app, KeyCode::Down);
        press(app, KeyCode::Down);
        assert!(screen(app, 80, 24).contains("no plan left"));
        // Everything the page offers is in the palette too.
        let all = app.palette_items();
        for name in ["Contest: keep the result of Second", "Contest: close"] {
            assert!(all.iter().any(|i| i.0 == name), "{name}");
        }
        press(app, KeyCode::Char('c'));
        assert!(
            matches!(&app.dialog, Some(Dialog::Confirm { title, .. }) if title.starts_with("Close"))
        );
    }

    #[test]
    fn the_job_stays_written_until_a_contest_has_really_begun() {
        let mut desk = desk();
        let app = &mut desk.app;
        for c in "Do it".chars() {
            press(app, KeyCode::Char(c));
        }
        assert!(
            app.key(KeyEvent::from(KeyCode::Enter)).is_err(),
            "no sources yet"
        );
        app.contest_news(News::Refused(anyhow::anyhow!("Too large to copy")));
        assert_eq!(app.contest_editor.text, "Do it");
        // Refused because of the project's own settings: ask, then go on from here.
        app.dialog = None;
        let asked = Untrusted {
            project: app.preferences.project.clone(),
            digest: "d".into(),
            found: Vec::new(),
        };
        app.contest_news(News::Refused(anyhow::Error::new(asked)));
        assert!(
            matches!(&app.dialog, Some(Dialog::Confirm { action: ConfirmAction::Manager { state, .. }, .. }) if state["then"] == "contest-start")
        );
        app.dialog = None;
        assert_eq!(app.contest_editor.text, "Do it");
        // Every choice is reached with the arrows, and typing goes back to the job.
        for (at, name) in CHOICES.iter().enumerate() {
            press(app, KeyCode::Down);
            assert_eq!(app.contest.focus, at + 1);
            for (width, height) in [(60, 18), (80, 24)] {
                let text = screen(app, width, height);
                assert!(text.contains(&format!("▸ {name}")), "{name}\n{text}");
            }
        }
        press(app, KeyCode::Char('!'));
        assert_eq!(
            (app.contest.focus, app.contest_editor.text.as_str()),
            (0, "Do it!")
        );
        let begun = record(app);
        app.contest_news(News::Record(Box::new(begun)));
        assert!(app.contest_editor.text.is_empty());
    }

    #[test]
    fn what_was_read_for_another_project_is_not_shown_here() {
        let mut desk = desk();
        let app = &mut desk.app;
        let other = tempfile::tempdir().unwrap();
        app.contest.of = Some(app.preferences.project.clone());
        app.contest_heard(Heard::Look(Box::new(Look {
            of: other.path().into(),
            open: Ok(Some(record(app))),
            past: Vec::new(),
            checks: Some(vec!["test".into()]),
        })));
        assert!(app.contest.shown().is_none() && app.contest.checks.is_none());
        // A contest that another Alt runs is shown, but not touched.
        let mut running = record(app);
        running.finished = false;
        app.contest_heard(Heard::Look(Box::new(Look {
            of: app.preferences.project.clone(),
            open: Ok(Some(running)),
            past: Vec::new(),
            checks: None,
        })));
        assert!(app.contest.elsewhere());
        assert!(screen(app, 80, 24).contains("Another Alt runs this contest"));
        assert!(app.manager_action("contest-close", json!({})).is_err());
        assert!(
            app.manager_action("contest-keep", json!({"index":1}))
                .is_err()
        );
    }
}
