//! The Schedules page: jobs that run by themselves, made and read by clicking.
use super::app::*;
use crate::schedule::{self, Notice, Reach, Schedule, Task};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use tokio::sync::mpsc;

/// What the background check found.
pub type Checked = Result<(Vec<Schedule>, Vec<Notice>, bool), String>;

pub struct Schedules {
    pub all: Vec<Schedule>,
    pub selected: usize,
    /// The service that runs them with Alt closed is alive.
    pub background: bool,
    checking: bool,
    problem: Option<String>,
    tx: mpsc::UnboundedSender<Checked>,
    pub rx: mpsc::UnboundedReceiver<Checked>,
}
impl Default for Schedules {
    fn default() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            all: vec![],
            selected: 0,
            background: false,
            checking: false,
            problem: None,
            tx,
            rx,
        }
    }
}

/// Starting points a click fills in: name, time, message or command.
pub const EXAMPLES: [(&str, &str, bool, &str); 4] = [
    (
        "Morning summary",
        "weekdays at 8:30",
        true,
        "Look at what changed in this project since yesterday. Say what is risky or unfinished, in five lines or fewer.",
    ),
    (
        "Nightly review",
        "every day at 2:00",
        true,
        "Review the newest changes in this project for bugs. List real problems only, worst first, with file and line.",
    ),
    (
        "Weekly tidy-up list",
        "friday at 16:00",
        true,
        "List the five most useful clean-ups in this project, with the reason and the effort for each. Change nothing.",
    ),
    (
        "Back up my Alt data",
        "sunday at 12:00",
        false,
        "alt state backup \"$HOME/alt-backup-$(date +%F).tar.gz\"",
    ),
];

impl App {
    /// Look for due and finished jobs without holding up the screen.
    pub fn schedules_tick(&mut self) {
        if self.schedules.checking {
            return;
        }
        self.schedules.checking = true;
        let (root, tx) = (self.root.clone(), self.schedules.tx.clone());
        tokio::spawn(async move {
            let ticked = schedule::tick(&root).await;
            let read = tokio::task::spawn_blocking(move || {
                Ok::<_, anyhow::Error>((
                    schedule::load(&root)?,
                    schedule::background(&root).is_some(),
                ))
            })
            .await;
            let _ = tx.send(match (ticked, read) {
                (Ok(notices), Ok(Ok((all, background)))) => Ok((all, notices, background)),
                (Err(e), _) | (_, Ok(Err(e))) => Err(format!("{e:#}")),
                (_, Err(e)) => Err(e.to_string()),
            });
        });
    }
    pub fn schedules_checked(&mut self, checked: Checked) {
        self.schedules.checking = false;
        let (all, notices, background) = match checked {
            Ok(found) => found,
            Err(problem) => {
                // The same trouble every few seconds is one message.
                if self.schedules.problem.as_ref() != Some(&problem) {
                    self.notify(format!("Schedules could not be checked: {problem}"));
                    self.schedules.problem = Some(problem);
                }
                return;
            }
        };
        self.schedules.problem = None;
        self.schedules.all = all;
        self.schedules.background = background;
        self.schedules.selected = self
            .schedules
            .selected
            .min(self.schedules.all.len().saturating_sub(1));
        for notice in &notices {
            self.notify(format!("{} {}", notice.name, notice.text));
        }
        // A finished message is a new conversation on Home.
        if notices.iter().any(|n| n.text != "started") && self.job.is_none() {
            let _ = self.refresh_sessions();
        }
    }
    pub fn schedules_unread(&self) -> usize {
        self.schedules.all.iter().map(Schedule::unread).sum()
    }
    pub fn picked_schedule(&self) -> Option<&Schedule> {
        self.schedules.all.get(self.schedules.selected)
    }

    /// Save a change to one schedule and show the result at once.
    fn schedule_change(
        &mut self,
        id: &str,
        change: impl FnOnce(&mut Schedule) -> Result<()>,
    ) -> Result<()> {
        self.schedules.all = schedule::update(&self.root, |all| {
            let found = schedule::find(all, id)?;
            change(found)?;
            found.validate()?;
            Ok(all.clone())
        })?;
        Ok(())
    }

    pub(super) fn manage_schedule(&mut self, action: &str, mut state: Value) -> Result<()> {
        let id = match state["id"].as_str() {
            Some(id) => id.to_owned(),
            None => self
                .picked_schedule()
                .map(|s| s.id.clone())
                .unwrap_or_default(),
        };
        match action {
            "sched-open" => self.set_page(Page::Schedules),
            "sched-select" => {
                let index = state["index"].as_u64().unwrap_or(0) as usize;
                self.schedules.selected = index;
                if let Some(id) = self
                    .picked_schedule()
                    .filter(|s| s.unread() > 0)
                    .map(|s| s.id.clone())
                {
                    self.schedule_change(&id, |s| {
                        s.runs.iter_mut().for_each(|r| r.unread = false);
                        Ok(())
                    })?;
                }
            }
            // Making one: what, who, message, time, reach, name.
            "sched-new" => {
                let draft = Some(self.composer.text.trim())
                    .filter(|t| !t.starts_with('/'))
                    .unwrap_or_default()
                    .to_owned();
                self.manager_menu(
                    "New schedule",
                    "What should run by itself?",
                    vec![
                        (
                            "Ask a source".into(),
                            "Send a message to one of your subscriptions, APIs or models".into(),
                            "sched-source".into(),
                            json!({"text":draft}),
                        ),
                        (
                            "Run a command".into(),
                            "Any shell command, with your own permissions".into(),
                            "sched-text".into(),
                            json!({"command":true}),
                        ),
                        (
                            "Look for security mistakes".into(),
                            "Repeat one of the red team's checks on this project".into(),
                            "red-schedule".into(),
                            json!({}),
                        ),
                    ],
                );
            }
            "sched-example" => {
                let (name, when, ask, text) =
                    EXAMPLES[(state["index"].as_u64().unwrap_or(0) as usize).min(3)];
                let state = json!({"name":name,"when":when,"text":text,"command":!ask});
                return self
                    .manage_schedule(if ask { "sched-source" } else { "sched-text" }, state);
            }
            "sched-source" => {
                if self.config.profiles.is_empty() {
                    self.source_group(1);
                    self.set_page(Page::Connections);
                    self.notify("Add a source first; then it can work on a schedule.");
                    return Ok(());
                }
                let items = self
                    .config
                    .profiles
                    .iter()
                    .map(|(name, p)| {
                        let mut state = state.clone();
                        state["source"] = json!(name);
                        (
                            name.clone(),
                            super::sources::kind(p).to_string(),
                            if state["id"].is_string() {
                                "sched-save-source"
                            } else {
                                "sched-text"
                            }
                            .to_owned(),
                            state,
                        )
                    })
                    .collect();
                self.manager_menu(
                    "Who should answer?",
                    "Each run counts against this source's own plan or key.",
                    items,
                );
            }
            "sched-save-source" => {
                let source = state["source"].as_str().context("Choose a source")?;
                let source = source.to_owned();
                self.schedule_change(&id, |s| {
                    if let Task::Ask { source: now, .. } = &mut s.task {
                        *now = source;
                    }
                    Ok(())
                })?;
            }
            "sched-text" => {
                let command = state["command"] == true;
                let text = state["text"].as_str().unwrap_or_default().to_owned();
                self.manager_input(
                    if command {
                        "Command to run"
                    } else {
                        "Message to send"
                    },
                    if command {
                        "It runs in this project's folder with your own permissions, and nobody is asked."
                    } else {
                        "Each run starts a new conversation in this project. Nobody is there to answer questions, so say everything it needs."
                    },
                    if state["id"].is_string() {
                        "sched-save-text"
                    } else {
                        "sched-when"
                    },
                    state,
                    &text,
                );
            }
            "sched-save-text" => {
                let text = state["value"].as_str().unwrap_or_default().to_owned();
                self.schedule_change(&id, |s| {
                    match &mut s.task {
                        Task::Ask { prompt, .. } => *prompt = text,
                        Task::Command { command } => *command = text,
                        Task::Check { check } => *check = text,
                    }
                    Ok(())
                })?;
            }
            "sched-when" => {
                if let Some(text) = state["value"].take().as_str() {
                    ensure!(!text.trim().is_empty(), "Write what should run first");
                    state["text"] = json!(text);
                }
                // An example brings its own time; the user can still change it.
                let mut choices = vec![
                    "every day at 9:00",
                    "weekdays at 8:30",
                    "every hour",
                    "every 2 hours",
                    "monday at 10:00",
                ];
                if let Some(own) = state["when"].as_str() {
                    let own = own.to_owned();
                    choices.retain(|c| *c != own);
                    let mut items = vec![self.sched_choice(&own, &state)];
                    items.extend(choices.iter().map(|c| self.sched_choice(c, &state)));
                    return self.sched_when_menu(items, state);
                }
                let items = choices
                    .iter()
                    .map(|c| self.sched_choice(c, &state))
                    .collect();
                return self.sched_when_menu(items, state);
            }
            "sched-when-type" => {
                let was = state["when"].as_str().unwrap_or("every day at 9:00");
                let was = was.to_owned();
                self.sched_when_input(
                    "Words such as “weekdays at 8:30” or “every 2 hours”, or five cron fields. Times are this computer's own.",
                    state,
                    &was,
                );
            }
            "sched-when-set" => {
                let when = state["value"]
                    .take()
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| state["when"].as_str().map(str::to_owned))
                    .unwrap_or_default();
                let cron = match schedule::parse_when(&when) {
                    Ok(cron) => cron,
                    // Keep what was typed; only the time needs another try.
                    Err(problem) => {
                        self.sched_when_input(&format!("{problem:#}"), state, &when);
                        return Ok(());
                    }
                };
                state["when"] = json!(cron);
                if state["id"].is_string() {
                    self.schedule_change(&id, |s| {
                        s.cron = cron;
                        s.handled = schedule::now();
                        s.waiting = false;
                        Ok(())
                    })?;
                } else if state["command"] == true || state["check"].is_string() {
                    return self.manage_schedule("sched-name", state);
                } else {
                    return self.manage_schedule("sched-reach", state);
                }
            }
            "sched-reach" => {
                let edit = state["id"].is_string();
                let choice = |label: &str, hint: &str, reach: Reach| {
                    let mut state = state.clone();
                    state["reach"] = json!(reach);
                    (
                        label.to_owned(),
                        hint.to_owned(),
                        if edit {
                            "sched-save-reach"
                        } else {
                            "sched-name"
                        }
                        .to_owned(),
                        state,
                    )
                };
                let items = vec![
                    choice(
                        "Only read",
                        "Looks and reports; every other request is refused",
                        Reach::Read,
                    ),
                    choice(
                        "Edit project files",
                        "Undo covers its edits; commands are refused",
                        Reach::Edit,
                    ),
                    choice(
                        "Anything, without asking",
                        "Commands, network and installs with your permissions",
                        Reach::Full,
                    ),
                ];
                self.manager_menu(
                    "What may it do?",
                    "Nobody is there to approve anything while it runs.",
                    items,
                );
            }
            "sched-save-reach" => {
                let reach: Reach = serde_json::from_value(state["reach"].take())?;
                self.schedule_change(&id, |s| {
                    s.reach = reach;
                    Ok(())
                })?;
            }
            "sched-name" => {
                let text = state["text"].as_str().unwrap_or_default();
                let name = state["name"].as_str().map_or_else(
                    || {
                        crate::project::bounded(
                            &text
                                .split_whitespace()
                                .take(5)
                                .collect::<Vec<_>>()
                                .join(" "),
                            60,
                        )
                    },
                    str::to_owned,
                );
                let action = if state["id"].is_string() {
                    "sched-save-name"
                } else {
                    "sched-create"
                };
                self.manager_input(
                    "Name this schedule",
                    "Shown in the list and in messages about it.",
                    action,
                    state,
                    &name,
                );
            }
            "sched-save-name" => {
                let name = state["value"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                ensure!(
                    !self
                        .schedules
                        .all
                        .iter()
                        .any(|s| s.id != id && s.name.eq_ignore_ascii_case(&name)),
                    "Another schedule has that name"
                );
                self.schedule_change(&id, |s| {
                    s.name = name;
                    Ok(())
                })?;
            }
            "sched-create" => {
                let text = state["text"].as_str().unwrap_or_default().to_owned();
                let task = if let Some(check) = state["check"].as_str() {
                    Task::Check {
                        check: check.into(),
                    }
                } else if state["command"] == true {
                    Task::Command { command: text }
                } else {
                    Task::Ask {
                        source: state["source"].as_str().context("Choose a source")?.into(),
                        prompt: text,
                    }
                };
                // A taken name gets a number instead of losing the work so far.
                let wanted = state["value"].as_str().unwrap_or_default().trim();
                let taken = |n: &str| {
                    self.schedules
                        .all
                        .iter()
                        .any(|s| s.name.eq_ignore_ascii_case(n))
                };
                let base = if wanted.is_empty() {
                    "Schedule"
                } else {
                    wanted
                };
                let name = (1..)
                    .map(|n| match n {
                        1 => base.to_owned(),
                        n => format!("{base} {n}"),
                    })
                    .find(|n| !taken(n))
                    .unwrap_or_default();
                let mut made = Schedule::new(
                    &name,
                    state["when"].as_str().context("Choose a time")?,
                    task,
                    &self.preferences.project,
                )?;
                if !state["reach"].is_null() {
                    made.reach = serde_json::from_value(state["reach"].take())?;
                }
                let made = schedule::add(&self.root, made)?;
                self.schedules.all = schedule::load(&self.root)?;
                self.schedules.selected = self
                    .schedules
                    .all
                    .iter()
                    .position(|s| s.id == made.id)
                    .unwrap_or(0);
                self.set_page(Page::Schedules);
                self.notify(format!(
                    "Saved. {} runs {}.",
                    made.name,
                    made.next().map_or("never".into(), schedule::soon)
                ));
            }
            "sched-now" => {
                ensure!(!id.is_empty(), "Choose a schedule first");
                let root = self.root.clone();
                self.launch_job("Starting it now", move |_, _| async move {
                    schedule::run_now(&root, &id).await?;
                    Ok(JobResult::Manager("sched-started".into(), json!({})))
                })?;
            }
            "sched-started" => {
                self.schedules.all = schedule::load(&self.root)?;
                self.notify("Started. It keeps going if you leave this page.");
            }
            "sched-toggle" => {
                let on = self
                    .schedules
                    .all
                    .iter()
                    .find(|s| s.id == id)
                    .context("Choose a schedule first")?
                    .enabled;
                schedule::set_enabled(&self.root, &id, !on)?;
                self.schedules.all = schedule::load(&self.root)?;
                self.notify(if on { "Paused." } else { "On again." });
            }
            "sched-catch-up" => {
                self.schedule_change(&id, |s| {
                    s.catch_up = !s.catch_up;
                    Ok(())
                })?;
            }
            "sched-limit" => {
                self.schedule_change(&id, |s| {
                    const LIMITS: [u64; 5] = [600, 1800, 3600, 7200, 21_600];
                    let at = LIMITS.iter().position(|l| *l == s.timeout_secs);
                    s.timeout_secs = LIMITS[at.map_or(1, |n| (n + 1) % LIMITS.len())];
                    Ok(())
                })?;
            }
            "sched-edit" => {
                let s = self
                    .schedules
                    .all
                    .iter()
                    .find(|s| s.id == id)
                    .context("Choose a schedule first")?;
                let command = matches!(s.task, Task::Command { .. });
                let state = json!({"id":s.id,"text":s.text(),"when":schedule::describe(&s.cron),"name":s.name,"command":command});
                let mut items = vec![(
                    format!("When: {}", schedule::describe(&s.cron)),
                    "Change the time".into(),
                    "sched-when-type".into(),
                    state.clone(),
                )];
                if !matches!(s.task, Task::Check { .. }) {
                    items.push((
                        if command { "Command" } else { "Message" }.into(),
                        crate::project::bounded(s.text(), 70),
                        "sched-text".into(),
                        state.clone(),
                    ));
                }
                if let Task::Ask { source, .. } = &s.task {
                    items.push((
                        format!("Source: {source}"),
                        "Who answers".into(),
                        "sched-source".into(),
                        state.clone(),
                    ));
                    items.push((
                        format!("It {}", s.reach.label()),
                        "What it may do without asking".into(),
                        "sched-reach".into(),
                        state.clone(),
                    ));
                }
                items.extend([
                    (
                        format!("Name: {}", s.name),
                        "Rename it".into(),
                        "sched-name".into(),
                        state.clone(),
                    ),
                    (
                        format!("Time limit: {} minutes", s.timeout_secs / 60),
                        "Cycle: 10, 30, 60, 120, 360".into(),
                        "sched-limit".into(),
                        state.clone(),
                    ),
                    (
                        format!(
                            "If the computer was off: {}",
                            if s.catch_up { "run once later" } else { "skip" }
                        ),
                        "Within a day of the set time".into(),
                        "sched-catch-up".into(),
                        state,
                    ),
                ]);
                let title = format!("Edit {}", s.name);
                self.manager_menu(&title, "Changes are saved at once.", items);
            }
            "sched-remove" => {
                let name = self
                    .schedules
                    .all
                    .iter()
                    .find(|s| s.id == id)
                    .context("Choose a schedule first")?
                    .name
                    .clone();
                self.manager_confirm(
                    &format!("Remove {name}?"),
                    "It will not run again. Its past conversations and job output stay saved."
                        .into(),
                    "sched-removed",
                    json!({"id":id}),
                );
            }
            "sched-removed" => {
                self.schedules.all = schedule::update(&self.root, |all| {
                    all.retain(|s| s.id != id);
                    Ok(all.clone())
                })?;
                self.schedules.selected = self
                    .schedules
                    .selected
                    .min(self.schedules.all.len().saturating_sub(1));
                self.notify("Removed.");
            }
            "sched-result" => {
                let schedule = self.picked_schedule().context("Choose a schedule first")?;
                let run = match state["run"].as_str() {
                    Some(run) => schedule.runs.iter().find(|r| r.id == run),
                    None => schedule.runs.iter().rev().find(|r| r.job.is_some()),
                }
                .context("It has not run yet")?
                .clone();
                let title = format!("{} · {}", schedule.name, schedule::soon(run.at));
                if let Some(session) = run.session.filter(|_| run.state != "running") {
                    return self.resume_workspace(session);
                }
                let Some(job) = run.job else {
                    self.dialog = Some(Dialog::Notice {
                        title,
                        body: if run.note.is_empty() {
                            run.state
                        } else {
                            run.note
                        },
                        scroll: 0,
                    });
                    return Ok(());
                };
                let root = self.root.clone();
                self.launch_io("Reading its output", move || {
                    Ok(JobResult::Notice(title, crate::jobs::output(&root, &job)?))
                })?;
            }
            "sched-background" => {
                if self.schedules.background {
                    return self.manage_schedule("sched-background-set", json!({"on":false}));
                }
                self.manager_confirm(
                    "Run schedules with Alt closed?",
                    "Alt adds a small service to your own account (systemd, no administrator rights). It starts when you log in, starts due jobs and nothing else. You can turn it off here at any time.".into(),
                    "sched-background-set",
                    json!({"on":true}),
                );
            }
            "sched-background-set" => {
                let (root, on) = (self.root.clone(), state["on"] == true);
                self.launch_job("Changing the background service", move |_, _| async move {
                    let said = schedule::set_background(&root, on).await?;
                    Ok(JobResult::Notice("Schedules".into(), said))
                })?;
            }
            _ => anyhow::bail!("Unknown schedule action {action}"),
        }
        Ok(())
    }

    fn sched_choice(&self, when: &str, state: &Value) -> (String, String, String, Value) {
        let mut state = state.clone();
        state["when"] = json!(when);
        let next = schedule::parse_when(when)
            .ok()
            .and_then(|c| schedule::next_after(&schedule::Cron::parse(&c).ok()?, schedule::now()))
            .map_or(String::new(), |at| {
                format!("first run {}", schedule::soon(at))
            });
        let label = match when {
            "every hour" => "Every hour".to_owned(),
            _ => {
                let mut c = when.chars();
                c.next()
                    .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                    .unwrap_or_default()
            }
        };
        (label, next, "sched-when-set".into(), state)
    }
    fn sched_when_menu(
        &mut self,
        mut items: Vec<(String, String, String, Value)>,
        state: Value,
    ) -> Result<()> {
        items.push((
            "Another time…".into(),
            "Type it in words or as cron fields".into(),
            "sched-when-type".into(),
            state,
        ));
        self.manager_menu("When?", "Times are this computer's own.", items);
        Ok(())
    }
    fn sched_when_input(&mut self, hint: &str, state: Value, was: &str) {
        self.manager_input("When should it run?", hint, "sched-when-set", state, was);
    }

    pub(super) fn schedules_key(&mut self, key: crossterm::event::KeyEvent) -> Result<()> {
        use crossterm::event::KeyCode;
        let count = self.schedules.all.len();
        let action = match key.code {
            KeyCode::Up | KeyCode::Down if count > 0 => {
                let at = self.schedules.selected;
                let to = if key.code == KeyCode::Up {
                    at.saturating_sub(1)
                } else {
                    (at + 1).min(count - 1)
                };
                return self.manage_schedule("sched-select", json!({"index":to}));
            }
            KeyCode::Char('n') => "sched-new",
            KeyCode::Char('b') => "sched-background",
            KeyCode::Enter if count == 0 => "sched-new",
            _ if count == 0 => return Ok(()),
            KeyCode::Enter => "sched-result",
            KeyCode::Char('r') => "sched-now",
            KeyCode::Char('e') => "sched-edit",
            KeyCode::Char(' ' | 'p') => "sched-toggle",
            KeyCode::Delete | KeyCode::Char('d') => "sched-remove",
            _ => return Ok(()),
        };
        self.manager_action(action, json!({}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_schedule_is_made_by_answering_and_a_bad_time_keeps_the_text() {
        let data = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let mut app = App::load(data.path().into(), "goose".into(), None).unwrap();
        app.preferences.project = work.path().into();
        let state = json!({"command":true,"value":"make check"});
        app.manager_action("sched-when", state).unwrap();
        app.manager_action(
            "sched-when-type",
            json!({"command":true,"text":"make check"}),
        )
        .unwrap();
        app.manager_action(
            "sched-when-set",
            json!({"command":true,"text":"make check","value":"whenever"}),
        )
        .unwrap();
        let Some(Dialog::Input { editor, action, .. }) = &app.dialog else {
            panic!("the time is asked again")
        };
        assert_eq!(editor.text, "whenever");
        let InputAction::Manager { state, .. } = action else {
            panic!()
        };
        assert_eq!(state["text"], "make check");
        let made = json!({"command":true,"text":"make check","when":"0 9 * * *","value":"Checks"});
        app.manager_action("sched-create", made.clone()).unwrap();
        app.manager_action("sched-create", made).unwrap();
        let names: Vec<_> = app.schedules.all.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Checks", "Checks 2"]);
        assert_eq!(app.page, Page::Schedules);
        app.manager_action("sched-toggle", json!({})).unwrap();
        assert!(!app.picked_schedule().unwrap().enabled);
        app.manager_action("sched-removed", json!({"id":app.schedules.all[0].id}))
            .unwrap();
        assert_eq!(app.schedules.all.len(), 1);
    }
}
