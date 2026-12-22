//! The Relay: one request, three hands. One source plans, one builds, one
//! reviews, each picked by the user, each starting fresh with the transcript.
//! Planning and reviewing only read; building uses the access the user chose.
use super::app::*;
use crate::project::Policy;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

pub const STEPS: [&str; 3] = ["Plan", "Build", "Review"];
const BUILD: usize = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// The next step starts as soon as Alt is free.
    Next,
    Working,
    Paused(String),
    Finished,
}
#[derive(Debug, Clone)]
pub struct Run {
    pub goal: String,
    pub steps: [Option<String>; 3],
    pub at: usize,
    pub state: State,
    /// Building again on what a review found.
    pub fixing: bool,
    /// The user ended it while a step was still stopping.
    ending: bool,
    /// The conversation continues into the first step.
    carry: bool,
}
#[derive(Default)]
pub struct Relay {
    /// Who takes each step; `None` skips it. Unset until the page is opened.
    pub picks: Option<[Option<String>; 3]>,
    /// 0–2 a step, 3 the request.
    pub focus: usize,
    pub run: Option<Run>,
    /// Alt itself is moving to the next step's source.
    pub(super) switching: bool,
}

impl Run {
    pub fn who(&self) -> &str {
        self.steps[self.at].as_deref().unwrap_or("nobody")
    }
    fn prompt(&self) -> String {
        let goal = &self.goal;
        match self.at {
            0 => format!(
                "Plan this, and change nothing yet: {goal}\n\nRead the project first. Give short numbered steps, the files each one touches, and how to check the result. Another assistant will carry the plan out."
            ),
            BUILD if self.fixing => "Fix the problems the review above found. Leave the rest alone. Then run the checks you can, and say what you changed and what you could not check.".into(),
            BUILD if self.steps[0].is_some() => format!(
                "Carry out the plan above for this request: {goal}\n\nIf the plan is wrong somewhere, say so and do the right thing. Then run the checks you can, and say what you changed and what you could not check."
            ),
            BUILD => goal.clone(),
            _ => format!(
                "Review the work above against this request: {goal}\n\nRead the changed files yourself; do not trust the summary. Change nothing. List real problems, worst first, with file and line, and say what you could not check. End with one line: VERDICT: READY or VERDICT: FIX FIRST."
            ),
        }
    }
    fn after(&self) -> Option<usize> {
        (self.at + 1..3).find(|i| self.steps[*i].is_some())
    }
}

/// The reviewer's closing line, which is an opinion and not a check.
pub fn verdict(answer: &str) -> Option<&'static str> {
    let line = answer
        .lines()
        .rev()
        .find(|l| l.to_uppercase().contains("VERDICT"))?
        .to_uppercase();
    if line.contains("FIX") {
        Some("fix first")
    } else if line.contains("READY") {
        Some("ready")
    } else {
        None
    }
}

impl App {
    /// The user's picks, or a first guess: different sources where there are any.
    pub fn relay_picks(&self) -> [Option<String>; 3] {
        let known = |name: &Option<String>| {
            name.as_ref()
                .is_none_or(|n| self.config.profiles.contains_key(n))
        };
        if let Some(picks) = self.relay.picks.clone().filter(|p| p.iter().all(known)) {
            return picks;
        }
        let first = self
            .active_name()
            .filter(|n| self.config.profiles.contains_key(n))
            .or_else(|| self.config.profiles.keys().next().cloned());
        let other = self
            .config
            .profiles
            .keys()
            .find(|n| Some(*n) != first.as_ref())
            .cloned()
            .or_else(|| first.clone());
        [first.clone(), first, other]
    }

    /// Planning and reviewing never write, whatever the project's access is.
    pub(super) fn relay_access(&self) -> Option<Policy> {
        self.relay
            .run
            .as_ref()
            .filter(|r| r.state != State::Finished && r.at != BUILD)
            .map(|_| Policy::ReviewOnly)
    }

    pub(super) fn manage_relay(&mut self, action: &str, state: Value) -> Result<()> {
        match action {
            "relay-open" => self.set_page(Page::Relay),
            "relay-focus" => self.relay.focus = 3,
            "relay-example" => {
                ensure!(
                    self.relay_editor.text.trim().is_empty(),
                    "Your request is still in the box; clear it first"
                );
                self.relay_editor
                    .replace(state["text"].as_str().unwrap_or_default());
                self.relay.focus = 3;
            }
            "relay-pick" => {
                let step = state["step"].as_u64().unwrap_or(0) as usize;
                self.relay.focus = step;
                if self.config.profiles.is_empty() {
                    self.source_group(1);
                    self.set_page(Page::Connections);
                    self.notify("Add a source first; then it can take a step.");
                    return Ok(());
                }
                let now = self.relay_picks()[step].clone();
                let mut items: Vec<_> = self
                    .config
                    .profiles
                    .iter()
                    .map(|(name, p)| {
                        (
                            format!(
                                "{name}{}",
                                if Some(name) == now.as_ref() {
                                    "  · now"
                                } else {
                                    ""
                                }
                            ),
                            super::sources::kind(p).to_string(),
                            "relay-set".to_owned(),
                            json!({"step":step,"name":name}),
                        )
                    })
                    .collect();
                if step != BUILD {
                    items.push((
                        "Skip this step".into(),
                        "The relay goes on without it".into(),
                        "relay-set".into(),
                        json!({"step":step}),
                    ));
                }
                self.manager_menu(
                    &format!("Who does this: {}", STEPS[step]),
                    if self
                        .relay
                        .run
                        .as_ref()
                        .is_some_and(|r| r.at == step && matches!(r.state, State::Paused(_)))
                    {
                        "The relay is paused here. It goes on as soon as you pick."
                    } else if step == BUILD {
                        "This step may change files, with your project's access mode."
                    } else {
                        "This step only reads."
                    },
                    items,
                );
            }
            "relay-set" => {
                let step = state["step"].as_u64().unwrap_or(0) as usize;
                let mut picks = self.relay_picks();
                picks[step] = state["name"].as_str().map(str::to_owned);
                if let Some(run) = &mut self.relay.run
                    && matches!(run.state, State::Paused(_))
                {
                    run.steps = picks.clone();
                    let go = run.at == step;
                    self.relay.picks = Some(picks);
                    // Giving the paused step to someone is the go-ahead.
                    return if go {
                        self.manage_relay("relay-resume", json!({}))
                    } else {
                        Ok(())
                    };
                }
                self.relay.picks = Some(picks);
            }
            "relay-start" => self.relay_start()?,
            "relay-resume" => {
                ensure!(
                    !self.busy && !self.connecting,
                    "Wait for the current answer"
                );
                let run = self.relay.run.as_mut().context("No relay is running")?;
                // A skipped step has nobody to resume with.
                if run.steps[run.at].is_none() {
                    let Some(next) = run.after() else {
                        run.state = State::Finished;
                        self.relay_disconnect();
                        self.notify("Relay finished without its last step.");
                        return Ok(());
                    };
                    run.at = next;
                }
                run.carry = true;
                run.state = State::Next;
                self.relay_tick()?;
            }
            "relay-fix" => {
                ensure!(!self.busy && !self.connecting, "Wait for the current step");
                let run = self.relay.run.as_mut().context("No relay is running")?;
                run.at = BUILD;
                run.fixing = true;
                run.carry = true;
                run.state = State::Next;
                self.relay_tick()?;
            }
            "relay-end" => {
                let run = self.relay.run.as_mut().context("No relay is running")?;
                if self.busy || self.connecting {
                    // While it is paused, the answer on screen is the user's own.
                    ensure!(
                        run.state == State::Working,
                        "Wait for the current answer or stop it, then end the relay"
                    );
                    run.ending = true;
                    self.stop_turn()?;
                } else {
                    self.relay_close();
                }
                self.notify("Relay ended. The conversation stays as it is.");
            }
            _ => anyhow::bail!("Unknown relay action {action}"),
        }
        Ok(())
    }

    fn relay_start(&mut self) -> Result<()> {
        ensure!(
            !self.busy && !self.connecting,
            "Stop the current task before starting a relay"
        );
        let goal = self.relay_editor.text.trim().to_owned();
        ensure!(!goal.is_empty(), "Say what you want done first");
        ensure!(
            !self.config.profiles.is_empty(),
            "Add a source first, on Sources"
        );
        let steps = self.relay_picks();
        ensure!(
            steps.iter().flatten().count() >= 2,
            "A relay needs at least two steps; for one, use the Workspace"
        );
        let at = usize::from(steps[0].is_none());
        self.relay.picks = Some(steps.clone());
        self.relay.run = Some(Run {
            goal,
            steps,
            at,
            state: State::Next,
            fixing: false,
            ending: false,
            carry: self.conversation_open(),
        });
        self.relay_editor.clear();
        self.relay_tick()
    }

    /// Start the waiting step once Alt is free, and notice one that never began.
    pub fn relay_tick(&mut self) -> Result<()> {
        let idle = !self.busy && !self.connecting && self.job.is_none();
        let Some(run) = self.relay.run.as_ref().filter(|_| idle) else {
            return Ok(());
        };
        match run.state {
            State::Working => {
                self.relay_pause("It did not start");
                return Ok(());
            }
            State::Next if self.dialog.is_none() => {}
            _ => return Ok(()),
        }
        let run = self.relay.run.as_mut().context("No relay is running")?;
        let name = run.who().to_owned();
        // Set before connecting: the step decides the access it connects with.
        run.state = State::Working;
        let carry = std::mem::replace(&mut run.carry, true);
        let prompt = run.prompt();
        self.relay.switching = true;
        let started = self.switch_source(&name, carry);
        self.relay.switching = false;
        if let Err(error) = started {
            self.relay_pause(&format!("{error:#}"));
            return Err(error);
        }
        self.pending_prompt = Some(prompt);
        let step = self.relay.run.as_ref().map_or("", |r| STEPS[r.at]);
        self.notify(format!("Relay: {step} with {name}."));
        Ok(())
    }

    /// A step ended normally.
    pub(super) fn relay_done(&mut self) -> Result<()> {
        let Some(run) = self
            .relay
            .run
            .as_mut()
            .filter(|r| r.state == State::Working)
        else {
            return Ok(());
        };
        let answered = self
            .messages
            .iter()
            .rev()
            .find(|m| matches!(m.role, "You" | "Assistant"))
            .is_some_and(|m| m.role == "Assistant" && !m.text.trim().is_empty());
        if !answered {
            self.relay_pause("It gave no answer");
            return Ok(());
        }
        match run.after() {
            Some(next) => {
                run.at = next;
                run.state = State::Next;
            }
            None => {
                run.state = State::Finished;
                // The reviewer was read-only. Reconnecting for the next message
                // applies the project's own access again.
                self.relay_disconnect();
                self.notify("Relay finished. Read the review, then decide.");
            }
        }
        Ok(())
    }

    /// What the relay can do now, for the palette.
    pub(super) fn relay_commands(&self) -> Vec<(String, String, MenuAction)> {
        let Some(run) = &self.relay.run else {
            return Vec::new();
        };
        let entry = |label: &str, hint: &str, action: &str| {
            (
                label.to_owned(),
                hint.to_owned(),
                MenuAction::Manager {
                    action: action.into(),
                    state: json!({}),
                },
            )
        };
        let mut found = Vec::new();
        match &run.state {
            State::Paused(_) => found.push(entry(
                "Relay: continue",
                "Try the paused step again",
                "relay-resume",
            )),
            State::Finished => found.push(entry(
                "Relay: fix what the review found",
                "The builder goes on from the review",
                "relay-fix",
            )),
            _ => {}
        }
        found.push(entry(
            "Relay: end",
            "The conversation stays as it is",
            "relay-end",
        ));
        found
    }

    fn relay_disconnect(&mut self) {
        self.workspace = None;
        self.connected = false;
    }

    /// Something needs the user. The step's own text is not their draft.
    pub(super) fn relay_pause(&mut self, reason: &str) {
        if let Some(run) = &mut self.relay.run
            && matches!(run.state, State::Working | State::Next)
        {
            run.state = State::Paused(crate::display_text(reason));
            self.pending_prompt = None;
            if run.ending {
                self.relay_close();
            }
        }
    }
    pub fn relay_working(&self) -> bool {
        self.relay
            .run
            .as_ref()
            .is_some_and(|r| matches!(r.state, State::Working | State::Next))
    }

    fn relay_close(&mut self) {
        // A read-only step's connection must not outlive the relay.
        if let Some(run) = self.relay.run.take()
            && run.at != BUILD
        {
            self.relay_disconnect();
        }
    }

    pub(super) fn relay_key(&mut self, key: crossterm::event::KeyEvent) -> Result<()> {
        use crossterm::event::KeyCode;
        let on_steps = self.relay.focus < 3;
        match key.code {
            KeyCode::Enter if on_steps => {
                self.manager_action("relay-pick", json!({"step":self.relay.focus}))?
            }
            KeyCode::Enter if key.modifiers.is_empty() => self.relay_start()?,
            KeyCode::Up if !on_steps => self.relay.focus = 1,
            KeyCode::Down if on_steps => self.relay.focus = 3,
            KeyCode::Left if on_steps => self.relay.focus = self.relay.focus.saturating_sub(1),
            KeyCode::Right if on_steps => self.relay.focus = (self.relay.focus + 1).min(2),
            KeyCode::Esc => self.relay.focus = 3,
            _ => {
                self.relay.focus = 3;
                self.relay_editor.key(key, true);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, Profile};

    #[tokio::test]
    async fn only_the_build_step_connects_with_the_users_access() {
        let data = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let agent = crate::agents::add_custom(data.path(), "one", "/bin/true").unwrap();
        let mut config = Config::default();
        for name in ["one", "two"] {
            config
                .profiles
                .insert(name.into(), Profile::agent(&agent, None));
        }
        config.default_profile = "one".into();
        config.save(data.path()).unwrap();
        for (step, wanted) in [
            (0, Policy::ReviewOnly),
            (1, Policy::Trusted),
            (2, Policy::ReviewOnly),
        ] {
            let mut app = App::load(data.path().into(), "goose".into(), None).unwrap();
            app.preferences.project = work.path().into();
            app.preferences.access_policy = Policy::Trusted;
            let mut run = run([Some("one"), Some("two"), Some("one")], step);
            run.state = State::Next;
            app.relay.run = Some(run);
            app.relay_tick().unwrap();
            assert!(app.relay_working());
            let event = app.job_rx.recv().await.unwrap();
            let JobEvent::Finished(result) = event.event else {
                panic!("the step did not finish preparing")
            };
            let JobResult::PreparedWorkspace(options, ..) = result.unwrap() else {
                panic!("the step did not prepare a connection")
            };
            assert_eq!(options.preferences.access_policy, wanted, "step {step}");
            // The project's own setting is untouched.
            assert_eq!(app.preferences.access_policy, Policy::Trusted);
        }
    }

    #[tokio::test]
    async fn skipping_the_review_ends_the_relay_and_never_builds_twice() {
        let data = tempfile::tempdir().unwrap();
        let mut app = App::load(data.path().into(), "goose".into(), None).unwrap();
        let mut paused = run([None, Some("one"), Some("two")], 2);
        paused.state = State::Paused("limit".into());
        app.relay.run = Some(paused);
        app.manage_relay("relay-set", json!({"step":2})).unwrap();
        assert!(app.relay.run.as_ref().unwrap().state == State::Finished);
        assert!(app.pending_prompt.is_none() && app.job.is_none());
        // Ending a paused relay works at once, and never cuts the user's own answer.
        let mut paused = run([None, Some("one"), Some("two")], 2);
        paused.state = State::Paused("limit".into());
        app.relay.run = Some(paused);
        app.busy = true;
        assert!(app.manage_relay("relay-end", json!({})).is_err());
        assert!(app.busy);
        app.busy = false;
        app.manage_relay("relay-end", json!({})).unwrap();
        assert!(app.relay.run.is_none());
    }

    fn run(steps: [Option<&str>; 3], at: usize) -> Run {
        Run {
            goal: "Add a flag".into(),
            steps: steps.map(|s| s.map(str::to_owned)),
            at,
            state: State::Working,
            fixing: false,
            ending: false,
            carry: false,
        }
    }

    #[test]
    fn steps_follow_each_other_and_skips_are_skipped() {
        let all = run([Some("a"), Some("b"), Some("c")], 0);
        assert_eq!((all.after(), all.who()), (Some(1), "a"));
        assert!(all.prompt().contains("change nothing"));
        assert_eq!(run([None, Some("b"), None], 1).after(), None);
        // Without a plan the builder gets the request as the user wrote it.
        assert_eq!(run([None, Some("b"), Some("c")], 1).prompt(), "Add a flag");
        let mut fixing = run([Some("a"), Some("b"), Some("c")], 1);
        fixing.fixing = true;
        assert!(fixing.prompt().contains("review above"));
    }

    #[test]
    fn verdicts_are_read_from_the_last_line_that_has_one() {
        assert_eq!(
            verdict("VERDICT: READY or not?\n\n**Verdict: fix first**"),
            Some("fix first")
        );
        assert_eq!(verdict("Fine.\nVERDICT: READY"), Some("ready"));
        assert_eq!(verdict("Looks good"), None);
    }
}
