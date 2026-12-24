//! The Switchboard: every place a model can come from, on one clickable board.
//! Subscriptions are vendors' own agents, API keys are hosted model servers, and
//! local servers run on this computer. All of them end as a saved connection.
use super::{app::*, input::Editor};
use crate::{
    agents::{self, Agent, ControlKind, Readiness},
    config::{Profile, Provider},
    keys, models,
    presets::PRESETS,
    workspace::{self, Handoff},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

pub const GROUPS: [&str; 5] = [
    "Connected",
    "Subscriptions",
    "API keys",
    "This computer",
    "Everything",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceKey {
    /// The "connect another" tile.
    Add,
    Connection(String),
    Agent(String),
    Preset(usize),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Light {
    Live,
    Ready,
    Needs,
    Off,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub key: SourceKey,
    pub name: String,
    pub detail: String,
    pub state: String,
    pub light: Light,
    pub group: usize,
}

/// Runs on this machine, so its memory and processor matter.
pub fn here(profile: &Profile) -> bool {
    matches!(
        kind(profile),
        "model file on this computer" | "Ollama" | "local server"
    )
}

/// What a connection is, in the user's words.
pub fn kind(profile: &Profile) -> &'static str {
    if profile.local_model.is_some() {
        "model file on this computer"
    } else {
        match profile.provider {
            Provider::Agent if profile.api_key_env.is_some() => "agent · API key",
            Provider::Agent => "agent · your subscription",
            Provider::Anthropic => "Claude API",
            Provider::Ollama => "Ollama",
            Provider::Openai
                if reqwest::Url::parse(&profile.endpoint).is_ok_and(|u| {
                    u.host_str()
                        .is_some_and(|h| h == "localhost" || h.starts_with("127."))
                }) =>
            {
                "local server"
            }
            Provider::Openai => "hosted API",
        }
    }
}

impl App {
    /// Rebuild the board. Looks for installed programs, so it runs when the page
    /// opens or something changes, never once per frame.
    pub fn refresh_sources(&mut self) {
        let mut sources = Vec::new();
        let live = self
            .session
            .as_ref()
            .filter(|_| self.connected)
            .map(|s| s.profile_name.clone());
        for (name, profile) in &self.config.profiles {
            let missing = profile
                .api_key_env
                .as_deref()
                .filter(|key| keys::place(&self.root, key) == keys::Place::Missing);
            let chosen = *name == self.config.default_profile;
            sources.push(Source {
                key: SourceKey::Connection(name.clone()),
                name: name.clone(),
                detail: if profile.provider == Provider::Agent && profile.model == "default" {
                    kind(profile).into()
                } else {
                    format!("{} · {}", profile.model, kind(profile))
                },
                state: match (&live, missing) {
                    (Some(live), _) if live == name => "live in this conversation".into(),
                    (_, Some(key)) => format!("needs {key}"),
                    _ if self.limits.contains_key(name) => {
                        let limit = &self.limits[name];
                        match &limit.resets {
                            Some(when) => format!("{} · {when}", limit.label()),
                            None => limit.label().into(),
                        }
                    }
                    _ if chosen => "next conversation uses this".into(),
                    _ => "saved".into(),
                },
                light: match (&live, missing) {
                    (Some(live), _) if live == name => Light::Live,
                    (_, Some(_)) => Light::Needs,
                    _ if self.limits.contains_key(name) => Light::Needs,
                    _ => Light::Ready,
                },
                group: 0,
            });
        }
        if !sources.is_empty() {
            sources.push(Source {
                key: SourceKey::Add,
                name: "Connect another".into(),
                detail: "A subscription, an API key or a local model".into(),
                state: "browse everything Alt can use".into(),
                light: Light::Off,
                group: 0,
            });
        }
        let connected = |endpoint: &str| {
            self.config
                .profiles
                .values()
                .any(|p| p.endpoint == endpoint)
        };
        for agent in agents::all(&self.root) {
            let (state, light) = match agent.readiness(&self.root, None) {
                _ if connected(&agent.endpoint()) => ("connected".into(), Light::Ready),
                Readiness::Ready(launch) => (launch.origin.label(), Light::Ready),
                Readiness::Installable => ("click to install".into(), Light::Needs),
                Readiness::Unavailable(reason) if reason.starts_with("The publisher") => {
                    ("install it from its publisher".into(), Light::Off)
                }
                Readiness::Unavailable(reason) => (reason, Light::Off),
            };
            sources.push(Source {
                detail: agent.plan().to_owned(),
                name: agent.name,
                key: SourceKey::Agent(agent.id),
                state,
                light,
                group: 1,
            });
        }
        for (index, preset) in PRESETS.iter().enumerate() {
            let (state, light) = match preset.key_env {
                _ if connected(preset.endpoint) => ("connected".into(), Light::Ready),
                Some(key) => match keys::place(&self.root, key) {
                    keys::Place::Missing => ("paste a key to start".into(), Light::Needs),
                    place => (place.label().into(), Light::Ready),
                },
                None => ("checks its usual address".into(), Light::Ready),
            };
            sources.push(Source {
                key: SourceKey::Preset(index),
                name: preset.name.into(),
                detail: preset.note.into(),
                state,
                light,
                group: if preset.hosted { 2 } else { 3 },
            });
        }
        self.sources = sources;
        let count = self.shown_sources().len();
        self.source_selected = self.source_selected.min(count.saturating_sub(1));
    }

    /// Tiles in the open group that match the search.
    pub fn shown_sources(&self) -> Vec<&Source> {
        let words: Vec<String> = self
            .source_query
            .text
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        self.sources
            .iter()
            .filter(|s| {
                (self.source_group == 4 && (words.is_empty() || s.group > 0))
                    || s.group == self.source_group
            })
            .filter(|s| {
                let text = format!("{} {}", s.name, s.detail).to_lowercase();
                words.iter().all(|w| text.contains(w))
            })
            .collect()
    }
    pub fn select_source(&mut self, index: usize) {
        self.source_selected = index;
        let name = match self.shown_sources().get(index).map(|s| s.key.clone()) {
            Some(SourceKey::Connection(name)) => name,
            _ => return,
        };
        if let Some(i) = self.config.profiles.keys().position(|n| *n == name) {
            self.connection_selected = i;
        }
    }
    pub fn move_source(&mut self, by: isize) {
        let last = self.shown_sources().len().saturating_sub(1);
        let next = self.source_selected.saturating_add_signed(by).min(last);
        self.select_source(next);
    }
    pub fn source_group(&mut self, group: usize) {
        self.source_group = group % GROUPS.len();
        self.source_query.clear();
        self.source_scroll = 0;
        self.select_source(0);
    }

    /// Whether switching source now could carry a conversation along.
    pub(super) fn conversation_open(&self) -> bool {
        self.messages
            .iter()
            .any(|m| matches!(m.role, "You" | "Assistant"))
    }

    pub fn open_source(&mut self, index: usize) -> Result<()> {
        self.select_source(index);
        let source = self
            .shown_sources()
            .get(index)
            .cloned()
            .cloned()
            .context("Choose a source first")?;
        match source.key {
            SourceKey::Connection(name) => self.connection_menu(&name),
            SourceKey::Agent(id) => self.agent_menu(&id),
            SourceKey::Preset(index) => self.preset_open(index),
            SourceKey::Add => {
                self.source_group(1);
                Ok(())
            }
        }
    }

    fn connection_menu(&mut self, name: &str) -> Result<()> {
        let profile = self
            .config
            .profiles
            .get(name)
            .context("That connection is gone; refresh the page")?
            .clone();
        let state = json!({"name":name});
        let live = self
            .session
            .as_ref()
            .is_some_and(|s| s.profile_name == name && s.profile.model == profile.model);
        let row = |label: &str, hint: &str, action: &str| {
            (
                label.to_owned(),
                hint.to_owned(),
                action.to_owned(),
                state.clone(),
            )
        };
        let mut items = Vec::new();
        if let Some(key) = profile
            .api_key_env
            .as_deref()
            .filter(|k| keys::place(&self.root, k) == keys::Place::Missing)
        {
            items.push(row(
                "Paste its API key",
                &format!("{key} is not set in your environment or saved in Alt"),
                "source-key",
            ));
        }
        if self.conversation_open() && !live {
            items.push(row(
                "Continue this conversation here",
                "Hands the transcript to this source; nothing is lost",
                "source-continue",
            ));
        }
        items.push(row(
            "Start a new conversation",
            "Makes this the source for new conversations",
            "source-start",
        ));
        if profile.provider != Provider::Agent && profile.local_model.is_none() {
            items.push(row(
                "Choose another model",
                "Lists what this source offers now",
                "source-model",
            ));
            items.push(row(
                "Edit address and key name",
                "Settings are kept",
                "source-edit",
            ));
            items.push(row(
                "Probe this model",
                "One short request; suggests settings",
                "source-probe",
            ));
        }
        items.push(row(
            "Remove",
            "Forgets this connection; conversations stay",
            "source-remove",
        ));
        let detail = match agents::find(&self.root, profile.agent_id().unwrap_or_default()) {
            Ok(agent) if profile.provider == Provider::Agent => format!(
                "{} · {}",
                agent.plan(),
                self.agent_command(&agent, None)
                    .unwrap_or_else(|| "not installed".into())
            ),
            _ => format!("{} · {}", profile.model, profile.endpoint),
        };
        self.manager_menu(name, &detail, items);
        Ok(())
    }

    fn agent_command(&self, agent: &Agent, key: Option<(&str, &str)>) -> Option<String> {
        match agent.readiness(&self.root, key) {
            Readiness::Ready(launch) => Some(launch.describe()),
            _ => None,
        }
    }

    fn agent_menu(&mut self, id: &str) -> Result<()> {
        let agent = agents::find(&self.root, id)?;
        if let Some(name) = self
            .config
            .profiles
            .iter()
            .find(|(_, p)| p.endpoint == agent.endpoint())
            .map(|(name, _)| name.clone())
        {
            return self.connection_menu(&name);
        }
        let state = json!({"id":agent.id});
        let mut items = Vec::new();
        let status = match agent.readiness(&self.root, None) {
            Readiness::Ready(launch) => {
                items.push((
                    "Use my own account".into(),
                    format!("{}. Sign-in is the agent's own", agent.plan()),
                    "source-agent".into(),
                    state.clone(),
                ));
                if let Some(key) = agent.billing_env().first() {
                    items.push((
                        "Use an API key instead".into(),
                        format!("Bills {key} per token, not your plan"),
                        "source-agent-key".into(),
                        json!({"id":agent.id,"key":key}),
                    ));
                }
                format!("Runs: {}", launch.describe())
            }
            Readiness::Installable => {
                items.push((
                    format!("Install version {}", agent.version),
                    "Downloads the publisher's Linux build and checks its SHA-256".into(),
                    "source-install".into(),
                    state.clone(),
                ));
                "Not on this computer yet.".into()
            }
            Readiness::Unavailable(reason) => {
                items.push((
                    "Check again".into(),
                    "After you install it".into(),
                    "source-refresh".into(),
                    json!({}),
                ));
                reason
            }
        };
        items.push((
            "Close".into(),
            "Nothing is changed".into(),
            "close".into(),
            json!({}),
        ));
        self.manager_menu(
            &agent.name.clone(),
            &format!(
                "{status}\n{} · licence: {}{}\nThis agent has its own tools and runs with your account's permissions. Alt shows its requests for approval. After each message Alt lists the project files it changed, with undo; anything outside the project is not covered.",
                agent.description,
                agent.license.as_deref().unwrap_or("not stated"),
                agent
                    .website
                    .as_deref()
                    .map(|w| format!(" · {w}"))
                    .unwrap_or_default()
            ),
            items,
        );
        Ok(())
    }

    pub(super) fn preset_open(&mut self, index: usize) -> Result<()> {
        let preset = PRESETS.get(index).context("That source is gone")?;
        // An address only the user knows needs the form first.
        if !preset.hosted || matches!(preset.id, "azure" | "bedrock") {
            self.dialog = Some(Dialog::Connection(ConnectionForm {
                fields: [
                    Editor::new(self.free_name(preset.name)),
                    Editor::new(preset.endpoint),
                    Editor::new(preset.key_env.unwrap_or("")),
                ],
                provider: preset.provider,
                focus: 1,
                original: None,
                dialect: preset.dialect,
                preset: Some(index),
            }));
            return Ok(());
        }
        let key = preset.key_env.context("This source has no key name")?;
        if keys::place(&self.root, key) == keys::Place::Missing {
            self.key_input(key, json!({"preset":index}), preset.name);
            return Ok(());
        }
        self.preset_models(index)
    }

    pub fn key_input(&mut self, key: &str, mut state: Value, name: &str) {
        state["key"] = json!(key);
        self.manager_input(
            &format!("{name}: paste your API key"),
            &format!("Saved as {key} in a private file on this computer, readable only by your account. Alt never shows, exports or backs it up. An exported {key} would be used first."),
            "key-save",
            state,
            "",
        );
    }

    fn free_name(&self, base: &str) -> String {
        if !self.config.profiles.contains_key(base) {
            return base.into();
        }
        (2..)
            .map(|n| format!("{base} {n}"))
            .find(|n| !self.config.profiles.contains_key(n))
            .expect("unbounded names")
    }

    fn preset_models(&mut self, index: usize) -> Result<()> {
        let preset = PRESETS.get(index).context("That source is gone")?;
        // Choosing the same source again changes its model instead of adding a copy.
        let existing = self
            .config
            .profiles
            .iter()
            .find(|(_, p)| p.endpoint == preset.endpoint && p.provider == preset.provider)
            .map(|(name, p)| (name.clone(), p.clone()));
        let (name, original, profile) = match existing {
            Some((name, profile)) => (name.clone(), Some(name), profile),
            None => (
                self.free_name(preset.name),
                None,
                preset.profile(&self.preferences),
            ),
        };
        self.list_models(ConnectionDraft {
            name,
            profile,
            original,
        })
    }

    fn list_models(&mut self, draft: ConnectionDraft) -> Result<()> {
        self.launch_job("Listing models", move |cancel, _| async move {
            let found = tokio::select! {
                result = models::inventory(&draft.profile) => result?,
                _ = models::cancelled(&cancel) => anyhow::bail!("Listing cancelled"),
            };
            Ok(JobResult::Tested(draft, found))
        })
    }

    /// Save an agent as a connection and open it, so its sign-in shows at once.
    fn use_agent(&mut self, id: &str, key: Option<&str>) -> Result<()> {
        let agent = agents::find(&self.root, id)?;
        let name = self
            .config
            .profiles
            .iter()
            .find(|(_, p)| p.endpoint == agent.endpoint())
            .map(|(n, _)| n.clone())
            .unwrap_or_else(|| self.free_name(&agent.name));
        self.config
            .upsert(name.clone(), Profile::agent(&agent, key.map(str::to_owned)))?;
        self.config.save(&self.root)?;
        self.switch_source(&name, self.conversation_open())
    }

    /// Move to another source. `carry` hands the open conversation over;
    /// otherwise a new one starts. Unsent text always stays in the composer.
    /// Whether a conversation with this source could start, checked while the
    /// present one is still on screen.
    pub(super) fn can_open(&self, name: &str) -> Result<()> {
        let agent = self
            .config
            .profiles
            .get(name)
            .is_some_and(|p| p.provider == Provider::Agent);
        ensure!(agent || self.engine_ready(), crate::runtime::ENGINE_MISSING);
        self.free_for_conversation()
    }

    pub fn switch_source(&mut self, name: &str, carry: bool) -> Result<()> {
        ensure!(
            !self.busy && !self.connecting,
            "Stop the current task before switching source"
        );
        ensure!(
            self.config.profiles.contains_key(name),
            "That connection is gone"
        );
        self.can_open(name)?;
        let from = self
            .session
            .as_ref()
            .map(|s| s.profile_name.clone())
            .unwrap_or_else(|| "another source".into());
        self.drop_refused_message();
        let messages: Vec<(String, String)> = self
            .messages
            .iter()
            .filter_map(|m| match m.role {
                "You" => Some(("User".into(), m.text.clone())),
                "Assistant" if m.author.is_empty() => Some(("Assistant".into(), m.text.clone())),
                "Assistant" => Some((format!("Assistant ({})", m.author), m.text.clone())),
                "Changes" => self
                    .turns
                    .get(&m.text)
                    .map(|t| ("Changes".into(), json!(t).to_string())),
                _ => None,
            })
            .collect();
        let handoff = (carry && !messages.is_empty()).then_some(Handoff { from, messages });
        let before = self.session.as_ref().filter(|_| handoff.is_some());
        let part = before.map(|s| crate::store::Part {
            of: s.id.clone(),
            ..Default::default()
        });
        self.config.default_profile = name.into();
        self.config.save(&self.root)?;
        self.new_conversation()?;
        self.handoff = handoff;
        self.part = part;
        self.start_workspace(None)
    }

    pub(super) fn show_sign_in(&mut self, needed: agents::SignInNeeded) {
        let mut items: Vec<_> = needed
            .methods
            .iter()
            .filter(|m| !m.api_key)
            .map(|m| {
                let (action, state) = match &m.terminal {
                    Some(t) => (
                        "source-signin-terminal",
                        json!({"program":t.program,"args":t.args,"env":t.env,"agent":needed.agent}),
                    ),
                    None => ("source-signin", json!({"method":m.id})),
                };
                (
                    m.name.clone(),
                    if m.terminal.is_some() {
                        "Opens the agent's own sign-in in this terminal, then comes back".into()
                    } else {
                        "The agent opens your browser".into()
                    },
                    action.to_owned(),
                    state,
                )
            })
            .collect();
        let agent = self
            .current_profile()
            .and_then(|(_, p)| p.agent_id())
            .and_then(|id| agents::find(&self.root, id).ok());
        if let Some((agent, key)) = agent.and_then(|a| {
            let key = a.billing_env().first().copied();
            key.map(|k| (a, k))
        }) {
            items.push((
                "Use an API key instead".into(),
                format!("Bills {key} per token, not your plan"),
                "source-agent-key".into(),
                json!({"id":agent.id,"key":key}),
            ));
        }
        items.push((
            "Try again".into(),
            "If you already signed in".into(),
            "source-retry".into(),
            json!({}),
        ));
        self.manager_menu(
            &format!("Sign in to {}", needed.agent),
            &format!(
                "{}\nThe sign-in belongs to {}. Alt never sees your password or token.",
                needed.reason, needed.agent
            ),
            items,
        );
    }

    /// The live switch behind a route segment.
    pub fn control_menu(&mut self, kind: ControlKind) -> Result<()> {
        let Some(control) = self.controls.iter().find(|c| c.kind == kind).cloned() else {
            let profile = self.active_profile().context("Choose a source first")?;
            if profile.provider == Provider::Agent {
                self.notify("This agent offers no such switch. Connect it first to see its models and modes.");
                return Ok(());
            }
            return match kind {
                ControlKind::Model => self.source_model_menu(),
                ControlKind::Effort => self.manager_action("inference-thinking", json!({})),
                _ => self.action("access"),
            };
        };
        let selected = control
            .options
            .iter()
            .position(|o| o.value == control.current)
            .unwrap_or(0);
        let items = control
            .options
            .iter()
            .map(|o| {
                (
                    format!(
                        "{}{}",
                        o.name,
                        if o.value == control.current {
                            "  · now"
                        } else {
                            ""
                        }
                    ),
                    o.description.clone(),
                    "control-set".to_owned(),
                    json!({"id":control.id,"value":o.value}),
                )
            })
            .collect();
        self.manager_menu(
            &control.name,
            "Applies to this conversation from the next message.",
            items,
        );
        if let Some(Dialog::Menu { selected: row, .. }) = &mut self.dialog {
            *row = selected;
        }
        Ok(())
    }

    /// The connection this conversation uses, or the one the next will.
    pub fn active_profile(&self) -> Option<Profile> {
        self.session
            .as_ref()
            .map(|s| s.profile.clone())
            .or_else(|| self.current_profile().map(|(_, p)| p.clone()))
    }
    pub fn active_name(&self) -> Option<String> {
        self.session
            .as_ref()
            .map(|s| s.profile_name.clone())
            .or_else(|| self.current_profile().map(|(n, _)| n.to_owned()))
    }

    fn source_model_menu(&mut self) -> Result<()> {
        let name = self.active_name().context("Choose a source first")?;
        let profile = self
            .config
            .profiles
            .get(&name)
            .context("This conversation's connection was removed; choose a source")?
            .clone();
        if profile.local_model.is_some() {
            self.model_tab = 0;
            self.set_page(Page::Models);
            return Ok(());
        }
        self.list_models(ConnectionDraft {
            name: name.clone(),
            profile,
            original: Some(name),
        })
    }

    /// The quick switcher: every saved source, one keypress or click away.
    pub fn source_switcher(&mut self) -> Result<()> {
        if self.config.profiles.is_empty() {
            self.source_group(1);
            self.set_page(Page::Connections);
            return Ok(());
        }
        let current = self.active_name();
        let carry = self.conversation_open();
        let mut items: Vec<_> = self
            .config
            .profiles
            .iter()
            .map(|(name, p)| {
                let now = Some(name) == current.as_ref();
                (
                    format!("{name}{}", if now { "  · now" } else { "" }),
                    format!(
                        "{}{}{}",
                        self.limits.get(name).map_or(String::new(), |l| format!(
                            "{}{} · ",
                            l.label(),
                            l.resets
                                .as_ref()
                                .map_or(String::new(), |r| format!(", resets {r}"))
                        )),
                        if p.model == "default" {
                            String::new()
                        } else {
                            format!("{} · ", p.model)
                        },
                        kind(p)
                    ),
                    if now {
                        "close"
                    } else if carry {
                        "source-continue"
                    } else {
                        "source-start"
                    }
                    .to_owned(),
                    json!({"name":name}),
                )
            })
            .collect();
        items.push((
            "Open the Switchboard…".into(),
            "Add a subscription, an API key or a local server".into(),
            "source-board".into(),
            json!({}),
        ));
        self.manager_menu(
            "Switch source",
            if carry {
                "Your conversation continues with the source you pick."
            } else {
                "Pick where your next conversation runs."
            },
            items,
        );
        Ok(())
    }

    pub(super) fn manage_sources(&mut self, action: &str, state: Value) -> Result<()> {
        let text = |key: &str| {
            state[key]
                .as_str()
                .map(str::to_owned)
                .with_context(|| format!("Missing {key}"))
        };
        match action {
            "source-board" => self.set_page(Page::Connections),
            "source-switch" => self.source_switcher()?,
            "source-refresh" => {
                self.refresh_sources();
                self.notify("Checked again for installed programs and keys.");
            }
            "source-update-list" => {
                let root = self.root.clone();
                self.launch_job("Updating the agent list", move |_, _| async move {
                    let count = agents::refresh(&root).await?;
                    Ok(JobResult::Manager(
                        "source-updated".into(),
                        json!({"count":count}),
                    ))
                })?;
            }
            "source-updated" => {
                self.refresh_sources();
                self.notify(format!("Agent list updated: {} agents.", state["count"]));
            }
            "source-add-command" => self.manager_input(
                "Add any ACP agent",
                "The command that starts it, for example: my-agent --acp. Alt runs it directly, without a shell.",
                "source-add-name",
                json!({}),
                "",
            ),
            "source-add-name" => self.manager_input(
                "Name this agent",
                "A short name for your Switchboard.",
                "source-add-save",
                json!({"command":text("value")?}),
                "",
            ),
            "source-add-save" => {
                let agent = agents::add_custom(&self.root, &text("value")?, &text("command")?)?;
                self.refresh_sources();
                self.agent_menu(&agent.id)?;
            }
            "source-start" => self.switch_source(&text("name")?, false)?,
            "source-continue" => self.switch_source(&text("name")?, true)?,
            "source-model" => {
                let name = text("name")?;
                let profile = self
                    .config
                    .profiles
                    .get(&name)
                    .context("That connection is gone")?
                    .clone();
                self.list_models(ConnectionDraft {
                    name: name.clone(),
                    profile,
                    original: Some(name),
                })?;
            }
            "source-edit" | "source-remove" | "source-probe" => {
                let name = text("name")?;
                self.connection_selected = self
                    .config
                    .profiles
                    .keys()
                    .position(|n| *n == name)
                    .context("That connection is gone")?;
                match action {
                    "source-edit" => self.edit_connection()?,
                    "source-remove" => self.action("remove-connection")?,
                    _ => {
                        self.config.default_profile = name;
                        self.config.save(&self.root)?;
                        self.manager_action("probe-run", json!({}))?;
                    }
                }
            }
            "source-menu" => {
                let name = state["name"].as_str().context("Which source?")?.to_owned();
                self.set_page(Page::Connections);
                self.connection_menu(&name)?;
            }
            "source-key" => {
                let name = text("name")?;
                let key = self
                    .config
                    .profiles
                    .get(&name)
                    .and_then(|p| p.api_key_env.clone())
                    .context("This connection uses no key")?;
                self.key_input(&key, json!({}), &name);
            }
            "source-agent" => self.use_agent(&text("id")?, None)?,
            "source-agent-key" => {
                let key = text("key")?;
                if keys::place(&self.root, &key) == keys::Place::Missing {
                    let agent = agents::find(&self.root, &text("id")?)?;
                    self.key_input(&key, json!({"agent":agent.id}), &agent.name);
                } else {
                    self.use_agent(&text("id")?, Some(&key))?;
                }
            }
            "source-install" => {
                let agent = agents::find(&self.root, &text("id")?)?;
                let root = self.root.clone();
                self.launch_transfer(&format!("Installing {}", agent.name), move |cancel, tx| async move {
                    agents::install(&root, &agent, cancel, move |p| {
                        let _ = tx.try_send(JobEvent::Progress(p));
                    })
                    .await?;
                    Ok(JobResult::Manager(
                        "source-installed".into(),
                        json!({"id":agent.id,"name":agent.name}),
                    ))
                })?;
            }
            "source-installed" => {
                self.refresh_sources();
                self.notify(format!("{} is installed.", text("name")?));
                self.agent_menu(&text("id")?)?;
            }
            "source-signin" => {
                self.sign_in = Some(text("method")?);
                self.start_workspace(self.session.clone())?;
            }
            "source-retry" => self.start_workspace(self.session.clone())?,
            "source-signin-terminal" => {
                let args = state["args"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| a.as_str().map(str::to_owned))
                    .collect();
                self.pending_terminal = Some(TerminalVisit {
                    program: text("program")?.into(),
                    args,
                    env: serde_json::from_value(state["env"].clone()).unwrap_or_default(),
                    label: text("agent")?,
                    remove_env: self
                        .active_profile()
                        .and_then(|p| agents::find(&self.root, p.agent_id()?).ok())
                        .map(|a| a.billing_env().iter().map(|s| s.to_string()).collect())
                        .unwrap_or_default(),
                });
            }
            _ => anyhow::bail!("Unknown source action {action}"),
        }
        Ok(())
    }

    pub(super) fn manage_keys(&mut self, action: &str, state: Value) -> Result<()> {
        ensure!(action == "key-save", "Unknown key action");
        let key = state["key"].as_str().context("Missing key name")?;
        keys::set(&self.root, key, state["value"].as_str().unwrap_or_default())?;
        self.refresh_sources();
        self.notify(format!("{key} saved in Alt's private key file."));
        if let Some(index) = state["preset"].as_u64() {
            self.preset_models(index as usize)?;
        } else if let Some(id) = state["agent"].as_str() {
            self.use_agent(id, Some(key))?;
        }
        Ok(())
    }

    pub(super) fn manage_control(&mut self, state: Value) -> Result<()> {
        let id = state["id"].as_str().context("Missing switch")?.to_owned();
        let value = state["value"]
            .as_str()
            .context("Missing choice")?
            .to_owned();
        ensure!(self.connected, "Reconnect first, then change this switch");
        self.workspace
            .as_ref()
            .context("Reconnect first")?
            .send(workspace::Command::Control {
                id: id.clone(),
                value: value.clone(),
            })?;
        // Remember model and effort for the next conversation; a mode is an
        // approval choice and always starts from Alt's access setting.
        let kind = self.controls.iter().find(|c| c.id == id).map(|c| c.kind);
        if let Some(name) = self.active_name()
            && let Some(profile) = self.config.profiles.get_mut(&name)
            && profile.provider == Provider::Agent
        {
            match kind {
                Some(ControlKind::Model) => profile.model = value,
                Some(ControlKind::Effort | ControlKind::Other) => {
                    profile.agent_options.insert(id, value);
                }
                _ => {}
            }
            self.config.save(&self.root)?;
        }
        Ok(())
    }
}

/// One composer suggestion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// What the composer becomes (commands) or gains (files).
    pub insert: String,
    pub hint: String,
    /// Runs in Alt instead of being sent.
    pub alt: bool,
}
const ALT_COMMANDS: &[(&str, &str)] = &[
    ("/source", "Switch source and keep this conversation"),
    ("/model", "Change the model"),
    ("/effort", "Change how hard it thinks"),
    ("/mode", "Change what it may do without asking"),
    ("/council", "Ask several sources the same question"),
    (
        "/contest",
        "Same job for several sources; your checks decide",
    ),
    ("/relay", "One source plans, one builds, one reviews"),
    (
        "/redteam",
        "Look for secrets, risky code and holes in this project",
    ),
    ("/schedule", "Run a message or command at set times"),
    ("/usage", "Messages and cost per source this week"),
    ("/new", "Start a new conversation"),
    ("/files", "Browse project files"),
];

impl App {
    fn mention(&self) -> Option<&str> {
        let before = &self.composer.text[..self.composer.cursor];
        let word = before
            .rsplit(char::is_whitespace)
            .next()
            .filter(|w| w.starts_with('@'))?;
        Some(&word[1..])
    }
    /// Commands for a leading `/`, project files for an `@` word.
    pub fn suggestions(&self) -> Vec<Suggestion> {
        let text = &self.composer.text;
        if text.starts_with('/') && !text.contains(char::is_whitespace) {
            let agent = self
                .commands
                .iter()
                .map(|(name, hint)| (format!("/{}", name.trim_start_matches('/')), hint, false));
            let taken: Vec<String> = agent.clone().map(|(n, _, _)| n).collect();
            let mut found: Vec<Suggestion> = ALT_COMMANDS
                .iter()
                // The agent's own command of the same name wins.
                .filter(|(n, _)| !taken.iter().any(|t| t == n))
                .map(|(n, h)| Suggestion {
                    insert: n.to_string(),
                    hint: format!("Alt · {h}"),
                    alt: true,
                })
                .chain(agent.map(|(insert, hint, alt)| Suggestion {
                    insert,
                    hint: hint.lines().next().unwrap_or_default().into(),
                    alt,
                }))
                .filter(|s| s.insert.starts_with(text.as_str()))
                .collect();
            found.sort_by_key(|s| s.insert.len());
            found.truncate(8);
            return found;
        }
        let Some(part) = self.mention() else {
            return Vec::new();
        };
        let part = part.to_lowercase();
        let mut found: Vec<&String> = self
            .workbench
            .files
            .iter()
            .filter(|f| f.to_lowercase().contains(&part) && **f != part)
            .collect();
        // A match in the file name beats one in its folders.
        found.sort_by_key(|f| {
            let name = f.rsplit('/').next().unwrap_or(f).to_lowercase();
            (!name.starts_with(&part), !name.contains(&part), f.len())
        });
        found
            .into_iter()
            .take(6)
            .map(|f| Suggestion {
                insert: format!("@{f}"),
                hint: String::new(),
                alt: false,
            })
            .collect()
    }
    pub fn pick_suggestion(&mut self, index: usize) -> Result<()> {
        let found = self.suggestions();
        let Some(item) = found.get(index.min(found.len().saturating_sub(1))) else {
            return Ok(());
        };
        self.suggestion = 0;
        if item.alt {
            self.composer.clear();
            return match item.insert.as_str() {
                "/source" => self.source_switcher(),
                "/model" => self.control_menu(ControlKind::Model),
                "/effort" => self.control_menu(ControlKind::Effort),
                "/mode" => self.control_menu(ControlKind::Mode),
                "/council" => self.action("council"),
                "/contest" => self.manager_action("contest-open", json!({})),
                "/relay" => self.manager_action("relay-open", json!({})),
                "/redteam" => self.manager_action("red-open", json!({})),
                "/schedule" => self.manager_action("sched-new", json!({})),
                "/usage" => self.manager_action("usage-open", json!({})),
                "/new" => self.new_conversation(),
                _ => {
                    self.set_page(Page::Files);
                    Ok(())
                }
            };
        }
        if item.insert.starts_with('@') {
            let cursor = self.composer.cursor;
            let start = cursor - self.mention().map_or(0, |m| m.len() + 1);
            let insert = format!("{} ", item.insert);
            self.composer.text.replace_range(start..cursor, &insert);
            self.composer.cursor = start + insert.len();
        } else {
            let text = format!("{} ", item.insert);
            self.composer.replace(text);
        }
        Ok(())
    }
    /// Load the file list the first time someone types `@`.
    pub fn prepare_mentions(&mut self) {
        if self.workbench.files.is_empty() && self.job.is_none() && self.mention().is_some() {
            let _ = self.workbench_action("files-refresh");
        }
    }

    /// Put a picture's name where the cursor is, apart from the word before it.
    pub(super) fn name_picture(&mut self, path: &str) {
        let project = self.preferences.project.join("");
        let short = project.to_str().and_then(|p| path.strip_prefix(p));
        let mention = crate::pictures::mention(short.unwrap_or(path));
        self.set_page(Page::Chat);
        self.tools_focus = false;
        let before = &self.composer.text[..self.composer.cursor];
        let gap = !before.is_empty() && !before.ends_with(char::is_whitespace);
        self.composer
            .insert(&format!("{}{mention}", if gap { " " } else { "" }), true);
        self.notify("The picture goes along with your message.");
    }

    pub(super) fn manage_chat(&mut self, action: &str, state: Value) -> Result<()> {
        let message = || {
            state["index"]
                .as_u64()
                .and_then(|i| self.messages.get(i as usize))
                .map(|m| m.text.clone())
                .context("That message is no longer on screen")
        };
        match action {
            "copy" => self.copy(state["text"].as_str().unwrap_or_default().to_owned()),
            "message-copy" => {
                let text = message()?;
                self.copy(text);
            }
            "message-reuse" => {
                let text = message()?;
                ensure!(
                    self.composer.text.trim().is_empty(),
                    "Your draft is still in the composer; send or clear it first"
                );
                self.composer.replace(text);
                self.tools_focus = false;
                self.notify("Edit the message, then press Enter to send it again.");
            }
            "unqueue" => {
                self.restore_pending();
                self.tools_focus = false;
                self.notify("Your message is back in the box.");
            }
            "picture-paste" => {
                self.set_page(Page::Chat);
                let root = self.root.clone();
                self.launch_job("Reading the clipboard", |cancel, _| async move {
                    let path = tokio::select! {
                        path = crate::pictures::from_clipboard(&root) => path?,
                        _ = crate::models::cancelled(&cancel) => anyhow::bail!("Stopped"),
                    };
                    Ok(JobResult::Manager(
                        "picture-add".into(),
                        json!({"path":path}),
                    ))
                })?;
            }
            "picture-add" => {
                let path = state["path"].as_str().context("Which picture?")?;
                self.name_picture(path);
            }
            "compose" => {
                self.offer(state["text"].as_str().unwrap_or_default());
                self.tools_focus = false;
            }
            "expand" => {
                let index = state["index"].as_u64().unwrap_or(0) as usize;
                if !self.expanded.remove(&index) {
                    self.expanded.insert(index);
                }
            }
            "chat-bottom" => self.chat_scroll = 0,
            _ => self.pick_suggestion(state["index"].as_u64().unwrap_or(0) as usize)?,
        }
        Ok(())
    }
    pub(super) fn scroll_to(&mut self, bar: &Value, y: u16) {
        let n = |key: &str| bar[key].as_u64().unwrap_or(0);
        let track = n("track").saturating_sub(1).max(1);
        let at = u64::from(y).saturating_sub(n("top")).min(track);
        let top = n("bottom") * at / track;
        self.chat_scroll = (n("bottom") - top).min(u64::from(u16::MAX)) as u16;
    }
}
