//! The Council: one question to several sources at once, answers side by side.
//! Members only read. Each runs in its own workspace with Review only access,
//! and every request to change or run something is refused.
use super::app::*;
use crate::{
    config::Provider,
    display_text,
    engine::Event,
    store::Part,
    workspace::{self, Command, Handoff, Update, Workspace},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub const MAX_MEMBERS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberState {
    Connecting,
    Answering,
    Done,
    Failed(String),
}
pub struct Member {
    pub name: String,
    pub answer: String,
    pub state: MemberState,
    pub started: Instant,
    pub took: Option<Duration>,
    pub scroll: usize,
    /// Its answer laid out for one width; kept until the answer or width changes.
    pub laid: Option<(u64, std::rc::Rc<Vec<super::markdown::Row>>)>,
    workspace: Option<Workspace>,
}
#[derive(Default)]
pub struct Council {
    /// Saved connections the user ticked.
    pub picked: Vec<String>,
    pub question: String,
    /// What the members' conversations are saved under.
    job: String,
    pub members: Vec<Member>,
    pub focus: usize,
}

impl Council {
    pub fn running(&self) -> bool {
        self.members
            .iter()
            .any(|m| matches!(m.state, MemberState::Connecting | MemberState::Answering))
    }
    /// The next update from any member; pending forever when none is running.
    pub async fn next(&mut self) -> (usize, Option<Update>) {
        std::future::poll_fn(|cx| {
            for (index, member) in self.members.iter_mut().enumerate() {
                if let Some(workspace) = &mut member.workspace
                    && let std::task::Poll::Ready(update) = workspace.updates.poll_recv(cx)
                {
                    return std::task::Poll::Ready((index, update));
                }
            }
            std::task::Poll::Pending
        })
        .await
    }
    pub fn stop(&mut self) {
        for member in &mut self.members {
            if member.workspace.take().is_some() && member.took.is_none() {
                member.state = MemberState::Failed("Stopped".into());
            }
        }
    }
    pub fn update(&mut self, index: usize, update: Option<Update>) {
        let question = self.question.clone();
        let Some(member) = self.members.get_mut(index) else {
            return;
        };
        let finish = |member: &mut Member, state: MemberState| {
            member.took = Some(member.started.elapsed());
            member.state = state;
            member.workspace = None;
        };
        match update {
            Some(Update::Ready(_)) => {
                member.state = MemberState::Answering;
                let sent = member.workspace.as_ref().map(|w| {
                    w.send(Command::Prompt {
                        written: question.clone(),
                        text: question,
                        brief: String::new(),
                    })
                });
                if let Some(Err(error)) = sent {
                    finish(member, MemberState::Failed(error.to_string()));
                }
            }
            Some(Update::Event(Event::Update(params))) => {
                let update = &params["update"];
                if update["sessionUpdate"] == "agent_message_chunk"
                    && let Some(text) = update["content"]["text"].as_str()
                    && member.answer.len() < 200_000
                {
                    member.answer.push_str(&display_text(text));
                }
            }
            Some(Update::Event(Event::Permission { id, params })) => {
                if let Some(workspace) = &member.workspace {
                    let _ = workspace.send(Command::Permission {
                        id,
                        params,
                        allow: false,
                    });
                }
            }
            Some(Update::Done(_)) => {
                let state = if member.answer.trim().is_empty() {
                    MemberState::Failed(
                        "No answer. It may have tried to act, which members cannot do".into(),
                    )
                } else {
                    MemberState::Done
                };
                finish(member, state);
            }
            Some(Update::Error(error)) => finish(member, MemberState::Failed(error)),
            Some(Update::SignIn(needed)) => finish(
                member,
                MemberState::Failed(format!("{needed} Open it on Sources once, then ask again")),
            ),
            Some(Update::Project(project)) => {
                finish(member, MemberState::Failed(project.to_string()));
            }
            Some(Update::Closed) | None if member.took.is_none() => finish(
                member,
                MemberState::Failed("The source closed without an answer".into()),
            ),
            _ => {}
        }
    }
}

impl App {
    pub(super) fn manage_council(&mut self, action: &str, state: Value) -> Result<()> {
        let index = state["index"].as_u64().unwrap_or(0) as usize;
        match action {
            "council-toggle" => {
                let name = state["name"].as_str().context("Missing source")?.to_owned();
                if let Some(at) = self.council.picked.iter().position(|n| *n == name) {
                    self.council.picked.remove(at);
                } else {
                    ensure!(
                        self.council.picked.len() < MAX_MEMBERS,
                        "A council has at most {MAX_MEMBERS} members; untick one first"
                    );
                    self.council.picked.push(name);
                }
            }
            "council-pick" => self.council_picker(index),
            "council-pick-toggle" => {
                self.manage_council("council-toggle", state)?;
                self.council_picker(index);
            }
            "council-ask" => self.council_ask()?,
            "council-picked" => {}
            "council-stop" => {
                self.council.stop();
                self.notify("Council stopped.");
            }
            "council-focus" => self.council.focus = index,
            "council-copy" => {
                let answer = self
                    .council
                    .members
                    .get(index)
                    .context("No such member")?
                    .answer
                    .clone();
                self.copy(answer);
            }
            "council-continue" => {
                let member = self.council.members.get(index).context("No such member")?;
                let (name, answer) = (member.name.clone(), member.answer.clone());
                let question = self.council.question.clone();
                self.carry_on(
                    &name,
                    vec![("User".into(), question), ("Assistant".into(), answer)],
                    "the council",
                    self.council.job.clone(),
                )?;
            }
            "council-merge" => {
                let mut messages = vec![("User".into(), self.council.question.clone())];
                messages.extend(
                    self.council
                        .members
                        .iter()
                        .filter(|m| m.state == MemberState::Done)
                        .map(|m| ("Assistant".into(), format!("[{}]\n{}", m.name, m.answer))),
                );
                let name = self
                    .council
                    .members
                    .get(self.council.focus)
                    .context("Ask a question first")?
                    .name
                    .clone();
                self.offer("Compare these answers. Say where they agree, where they conflict and which is right after checking the project, then give one best answer.");
                let job = self.council.job.clone();
                self.carry_on(&name, messages, "a council of several sources", job)?;
            }
            _ => anyhow::bail!("Unknown council action {action}"),
        }
        Ok(())
    }

    /// Open a conversation with a source that starts from what was said elsewhere,
    /// as a part of the same job.
    pub(super) fn carry_on(
        &mut self,
        name: &str,
        messages: Vec<(String, String)>,
        from: &str,
        job: String,
    ) -> Result<()> {
        ensure!(
            !self.busy && !self.connecting,
            "Stop the current task before continuing here"
        );
        ensure!(
            self.config.profiles.contains_key(name),
            "That connection is gone"
        );
        self.can_open(name)?;
        self.council.stop();
        self.config.default_profile = name.into();
        self.config.save(&self.root)?;
        self.new_conversation()?;
        self.handoff = Some(Handoff {
            from: from.into(),
            messages,
        });
        self.part = Some(Part {
            of: job,
            ..Part::default()
        });
        self.start_workspace(None)
    }

    /// The same ticks as the row above the question, for the keyboard and for
    /// more sources than fit in that row.
    fn council_picker(&mut self, selected: usize) {
        if self.config.profiles.is_empty() {
            self.set_page(Page::Connections);
            self.notify("Add two sources here first, then ask them together on Council.");
            return;
        }
        self.set_page(Page::Council);
        let picked = self.council.picked.clone();
        self.tick_menu(
            "Council members",
            &format!(
                "{} of {MAX_MEMBERS} chosen. Enter ticks or unticks a source; a council needs two.",
                picked.len()
            ),
            &picked,
            "council",
            selected,
        );
    }
    /// Every source with a tick box. `what` names the actions it leads to.
    pub(super) fn tick_menu(
        &mut self,
        title: &str,
        about: &str,
        picked: &[String],
        what: &str,
        selected: usize,
    ) {
        let mut items: Vec<_> = self
            .config
            .profiles
            .iter()
            .enumerate()
            .map(|(index, (name, profile))| {
                let on = picked.contains(name);
                (
                    format!("{} {name}", if on { "☑" } else { "☐" }),
                    super::sources::kind(profile).to_string(),
                    format!("{what}-pick-toggle"),
                    json!({"name":name,"index":index}),
                )
            })
            .collect();
        items.push((
            "Done".into(),
            String::new(),
            format!("{what}-picked"),
            json!({}),
        ));
        self.manager_menu(title, about, items);
        if let Some(Dialog::Menu { selected: at, .. }) = &mut self.dialog {
            *at = selected;
        }
    }

    /// What the council can do now, for the palette.
    pub(super) fn council_commands(&self) -> Vec<(String, String, MenuAction)> {
        let mut found = Vec::new();
        let mut add = |label: String, hint: &str, action: &str, index: usize| {
            let (action, state) = App::member_action(action, index);
            found.push((
                label,
                hint.to_owned(),
                MenuAction::Manager { action, state },
            ));
        };
        if self.council.running() {
            add(
                "Council: stop".into(),
                "End every answer now",
                "council-stop",
                0,
            );
            return found;
        }
        let done: Vec<_> = (0..self.council.members.len())
            .filter(|i| self.council.members[*i].state == MemberState::Done)
            .collect();
        if done.len() >= 2 {
            add(
                "Council: merge the answers".into(),
                "The selected member combines them in a new conversation",
                "council-merge",
                0,
            );
        }
        for index in done {
            let name = &self.council.members[index].name;
            add(
                format!("Council: continue with {name}"),
                "Open its answer as a conversation",
                "council-continue",
                index,
            );
            add(
                format!("Council: copy the answer of {name}"),
                "To the clipboard",
                "council-copy",
                index,
            );
        }
        found
    }

    fn council_ask(&mut self) -> Result<()> {
        let question = self.council_editor.text.trim().to_owned();
        ensure!(
            !question.is_empty(),
            "Type a question for the council first"
        );
        ensure!(
            !self.council.running(),
            "The council is still answering; stop it first"
        );
        let picked: Vec<_> = self
            .council
            .picked
            .iter()
            .filter_map(|n| self.config.profiles.get(n).map(|p| (n.clone(), p.clone())))
            .collect();
        if picked.len() < 2 {
            self.council_picker(0);
            return Ok(());
        }
        ensure!(
            picked
                .iter()
                .filter(|(_, p)| p.local_model.is_some())
                .count()
                <= 1,
            "Only one model file can load at a time; untick the others"
        );
        ensure!(
            self.engine_ready() || picked.iter().all(|(_, p)| p.provider == Provider::Agent),
            crate::runtime::ENGINE_MISSING
        );
        let mut preferences = self.preferences.clone();
        preferences.access_policy = crate::project::Policy::ReviewOnly;
        self.council.question = question;
        let job = uuid::Uuid::new_v4().to_string();
        self.council.job = job.clone();
        self.council.focus = 0;
        self.council.members = picked
            .into_iter()
            .map(|(name, profile)| Member {
                workspace: Some(Workspace::start(workspace::Options {
                    root: self.root.clone(),
                    requested_engine: self.requested_engine.clone(),
                    preferences: preferences.clone(),
                    profile_name: name.clone(),
                    profile,
                    resume: None,
                    sign_in: None,
                    handoff: None,
                    part: Some(Part {
                        of: job.clone(),
                        title: Some(self.council.question.clone()),
                        name: "Council".into(),
                    }),
                    journal: false,
                    turn: None,
                })),
                name,
                answer: String::new(),
                state: MemberState::Connecting,
                started: Instant::now(),
                took: None,
                scroll: 0,
                laid: None,
            })
            .collect();
        self.notify(format!(
            "Asked {} sources. Each one counts against its own plan or key.",
            self.council.members.len()
        ));
        Ok(())
    }

    /// Palette and menu state for a member button.
    pub(super) fn member_action(action: &str, index: usize) -> (String, Value) {
        (action.to_owned(), json!({"index":index}))
    }
}
