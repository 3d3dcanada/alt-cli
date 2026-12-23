use super::{app::*, input::Editor, sources::GROUPS};
use crate::{config::Profile, models, runtime::Component};
use anyhow::{Context, Result, ensure};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind};
use std::sync::atomic::Ordering;

impl App {
    pub fn key(&mut self, key: KeyEvent) -> Result<()> {
        self.motion.dismiss_splash();
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        // Esc stops what is on screen first: a running answer, then other work.
        let answering = match self.page {
            Page::Chat => self.busy || self.connecting,
            Page::Council => self.council.running(),
            Page::Relay => self.relay_working(),
            Page::Contest => self.contest.running(),
            _ => false,
        };
        // While searching, it leaves the search; the list is only being read again.
        let searching = self.search_focus || self.source_search;
        if key.code == KeyCode::Esc
            && self.dialog.is_none()
            && self
                .job
                .as_ref()
                .is_some_and(|job| !(job.replaceable && searching))
            && !answering
            && !self.workbench.attached
            && self.permissions.is_empty()
        {
            return self.action("pause-job");
        }

        if ctrl && key.code == KeyCode::Char('q') {
            return self.action("quit");
        }
        // Typing must not go to a program while Alt asks for something on top of it.
        if self.page == Page::Jobs
            && self.workbench.attached
            && self.dialog.is_none()
            && self.permissions.is_empty()
        {
            if ctrl && matches!(key.code, KeyCode::Char(']') | KeyCode::Char('5')) {
                return self.workbench_action("job-detach");
            }
            if let Some(text) = crate::jobs::key_text(key) {
                return self.terminal_input(serde_json::json!({"action":"input","text":text}));
            }
            return Ok(());
        }
        if !self.permissions.is_empty() {
            match key.code {
                KeyCode::Char('y') if ctrl => return self.permission(1),
                KeyCode::Char('n') if ctrl => return self.permission(0),
                KeyCode::Esc => return self.permission(0),
                KeyCode::Tab | KeyCode::Right => {
                    self.permission_selected = (self.permission_selected + 1) % 3
                }
                KeyCode::BackTab | KeyCode::Left => {
                    self.permission_selected = (self.permission_selected + 2) % 3
                }
                KeyCode::Enter => return self.permission(self.permission_selected),
                KeyCode::PageUp | KeyCode::Up => {
                    self.permission_scroll = self.permission_scroll.saturating_sub(4)
                }
                KeyCode::PageDown | KeyCode::Down => {
                    self.permission_scroll = self.permission_scroll.saturating_add(4)
                }
                KeyCode::Char('c') if ctrl => return self.stop_turn(),
                _ => {}
            }
            return Ok(());
        }
        if self.dialog.is_some() {
            return self.dialog_key(key);
        }
        if alt
            && let KeyCode::Char(c) = key.code
            && let Some(page) = Page::at_digit(c)
        {
            self.set_page(page);
            return Ok(());
        }
        // The other pages of this place.
        if alt && matches!(key.code, KeyCode::Left | KeyCode::Right) {
            self.set_page(self.page.beside(key.code == KeyCode::Right));
            return Ok(());
        }
        if ctrl {
            match key.code {
                KeyCode::Char('p') => return self.action("palette"),
                KeyCode::Char('l') => return self.cycle_layout(),
                KeyCode::Char('n') => return self.new_conversation(),
                KeyCode::Char('o') => return self.source_switcher(),
                KeyCode::Char('b') => {
                    self.edit_brief();
                    return Ok(());
                }
                KeyCode::Char('c') => {
                    return if self.busy || self.connecting {
                        self.stop_turn()
                    } else {
                        self.action("quit")
                    };
                }
                KeyCode::Char('t') if self.page == Page::Chat => {
                    self.tools_focus = !self.tools_focus;
                    return Ok(());
                }
                KeyCode::Char('j') if self.page == Page::Chat => {
                    self.composer.insert("\n", true);
                    return Ok(());
                }
                _ => {}
            }
        }
        if key.code == KeyCode::F(1) {
            self.set_page(Page::Help);
            return Ok(());
        }
        if self.page == Page::Chat && !self.nav_focus && !self.tools_focus {
            let count = self.suggestions().len();
            if count > 0 {
                match key.code {
                    KeyCode::Tab => return self.pick_suggestion(self.suggestion),
                    KeyCode::Down => {
                        self.suggestion = (self.suggestion + 1).min(count - 1);
                        return Ok(());
                    }
                    KeyCode::Up => {
                        self.suggestion = self.suggestion.saturating_sub(1);
                        return Ok(());
                    }
                    KeyCode::Enter if !alt && self.composer.text.starts_with('/') => {
                        // Enter runs a finished command and completes a partial one.
                        let typed = self.composer.text.clone();
                        let item = self
                            .suggestions()
                            .swap_remove(self.suggestion.min(count - 1));
                        if item.insert != typed || item.alt {
                            return self.pick_suggestion(self.suggestion);
                        }
                    }
                    _ => self.suggestion = 0,
                }
            }
        }
        if key.code == KeyCode::Tab && !self.search_focus {
            self.nav_focus = !self.nav_focus;
            return Ok(());
        }
        if self.nav_focus {
            return self.nav_key(key);
        }
        if self.source_search && self.page == Page::Connections {
            match key.code {
                KeyCode::Esc => {
                    self.source_search = false;
                    self.source_query.clear();
                }
                KeyCode::Enter => self.source_search = false,
                _ => self.source_query.key(key, false),
            }
            self.select_source(0);
            return Ok(());
        }
        if self.search_focus {
            match key.code {
                KeyCode::Enter | KeyCode::Esc => self.search_focus = false,
                _ => {
                    self.session_search.key(key, false);
                    self.refresh_sessions()?;
                }
            }
            return Ok(());
        }
        match self.page {
            Page::Home => match key.code {
                KeyCode::Down => self.home_selected = (self.home_selected + 1) % 8,
                KeyCode::Up => self.home_selected = (self.home_selected + 7) % 8,
                KeyCode::Enter => self.home_action(self.home_selected)?,
                // The grid is two columns of four, read downwards.
                KeyCode::Left | KeyCode::Right => self.home_selected = (self.home_selected + 4) % 8,
                // Typing on Home is the start of a message.
                KeyCode::Char(_) if !ctrl && !alt => {
                    self.set_page(Page::Chat);
                    return self.key(key);
                }
                _ => {}
            },
            Page::Chat => match key.code {
                KeyCode::Esc => {
                    self.stop_turn()?;
                }
                KeyCode::Enter if alt => {
                    self.composer.insert("\n", true);
                }
                KeyCode::Enter if self.tools_focus => {
                    self.action("tool-details")?;
                }
                KeyCode::Enter => {
                    self.send_prompt()?;
                }
                KeyCode::Char('v') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.manager_action("picture-paste", serde_json::json!({}))?
                }
                KeyCode::PageUp => self.chat_scroll = self.chat_scroll.saturating_add(8),
                KeyCode::PageDown => self.chat_scroll = self.chat_scroll.saturating_sub(8),
                KeyCode::Up if self.tools_focus => {
                    self.tool_selected = self.tool_selected.saturating_sub(1)
                }
                KeyCode::Down if self.tools_focus => {
                    self.tool_selected =
                        (self.tool_selected + 1).min(self.tools.len().saturating_sub(1))
                }
                _ if !self.tools_focus => {
                    self.composer.key(key, true);
                    self.prepare_mentions();
                }
                _ => {}
            },
            Page::Models => match key.code {
                KeyCode::Left => {
                    self.model_tab = (self.model_tab + 2) % 3;
                    self.model_selected = 0;
                }
                KeyCode::Right => {
                    self.model_tab = (self.model_tab + 1) % 3;
                    self.model_selected = 0;
                }
                KeyCode::Up => self.model_selected = self.model_selected.saturating_sub(1),
                KeyCode::Down => {
                    self.model_selected =
                        (self.model_selected + 1).min(self.model_count().saturating_sub(1))
                }
                KeyCode::Enter => self.select_model()?,
                KeyCode::Char('r') => self.refresh_models()?,
                KeyCode::Char('s') => self.action("hub-search")?,
                KeyCode::Char('i') => self.action("import")?,
                KeyCode::Char('v') => {
                    self.variants_only = !self.variants_only;
                    self.notify("Publisher-variant filter changed. Refresh to update results.");
                }
                KeyCode::Backspace => {
                    self.hub_files.clear();
                    self.model_selected = 0;
                }
                _ => {}
            },
            Page::Connections => match key.code {
                KeyCode::Down => self.move_source(self.source_columns as isize),
                KeyCode::Up => self.move_source(-(self.source_columns as isize)),
                KeyCode::Enter => self.open_source(self.source_selected)?,
                KeyCode::Right => self.move_source(1),
                KeyCode::Left => self.move_source(-1),
                KeyCode::Char('/') => self.source_search = true,
                KeyCode::Char(']') => self.source_group(self.source_group + 1),
                KeyCode::Char('[') => self.source_group(self.source_group + GROUPS.len() - 1),
                KeyCode::Char('r') => {
                    self.manager_action("source-refresh", serde_json::json!({}))?
                }
                KeyCode::Char('a') => self.connection_wizard(),
                KeyCode::Char('e') => self.on_chosen_source("edit-connection")?,
                KeyCode::Char('t') => self.on_chosen_source("test-connection")?,
                KeyCode::Delete => self.on_chosen_source("remove-connection")?,
                _ => {}
            },
            Page::Sessions => match key.code {
                KeyCode::Up => self.session_selected = self.session_selected.saturating_sub(1),
                KeyCode::Down => {
                    self.session_selected =
                        (self.session_selected + 1).min(self.sessions.len().saturating_sub(1))
                }
                KeyCode::Enter => self.action("resume")?,
                KeyCode::Char('/') => self.search_focus = true,
                KeyCode::Char('r') => self.action("rename")?,
                KeyCode::Char('e') => self.action("export")?,
                KeyCode::Char('a') => self.action("show-archived")?,
                KeyCode::Char('s') => self.action("show-steps")?,
                KeyCode::Delete => self.action("archive")?,
                _ => {}
            },
            Page::Files => match key.code {
                KeyCode::Up => {
                    self.workbench.file_selected = self.workbench.file_selected.saturating_sub(1)
                }
                KeyCode::Down => {
                    self.workbench.file_selected = (self.workbench.file_selected + 1)
                        .min(self.filtered_files().len().saturating_sub(1))
                }
                KeyCode::Enter => self.workbench_action("file-view")?,
                KeyCode::Char('e') => self.workbench_action("file-edit")?,
                KeyCode::Char('n') => self.workbench_action("file-new")?,
                KeyCode::Char('/') => self.workbench_action("files-search")?,
                KeyCode::Char('s') => self.workbench_action("file-find")?,
                KeyCode::Char('g') => self.workbench_action("file-line")?,
                KeyCode::Char('r') => self.workbench_action("files-refresh")?,
                KeyCode::Char('d') => self.workbench_action("all-diffs")?,
                _ => {}
            },
            Page::Jobs => match key.code {
                KeyCode::Up => {
                    self.workbench.job_selected = self.workbench.job_selected.saturating_sub(1)
                }
                KeyCode::Down => {
                    self.workbench.job_selected = (self.workbench.job_selected + 1)
                        .min(self.workbench.jobs.len().saturating_sub(1))
                }
                KeyCode::Enter => self.workbench_action("job-attach")?,
                KeyCode::Char('n') => self.workbench_action("job-new")?,
                KeyCode::Char('s') => self.workbench_action("job-stop")?,
                KeyCode::Char('r') => self.workbench_action("job-restart")?,
                KeyCode::Char('l') => self.workbench_action("job-logs")?,
                KeyCode::Char('h') => self.workbench_action("job-health")?,
                KeyCode::F(5) => self.workbench_action("jobs-refresh")?,
                _ => {}
            },
            Page::Context => match key.code {
                KeyCode::Char('p') => self.workbench_action("pin-requirement")?,
                KeyCode::Char('u') => self.workbench_action("unpin-requirement")?,
                KeyCode::Char('r') => self.workbench_action("context-refresh")?,
                KeyCode::PageDown => self.help_scroll = self.help_scroll.saturating_add(8),
                KeyCode::PageUp => self.help_scroll = self.help_scroll.saturating_sub(8),
                _ => {}
            },
            Page::Council => match key.code {
                KeyCode::Enter => {
                    self.manager_action("council-ask", serde_json::json!({}))?;
                }
                KeyCode::Esc => self.council.stop(),
                KeyCode::F(2) => self.manager_action("council-pick", serde_json::json!({}))?,
                KeyCode::Char('t') if ctrl => {
                    self.council.focus =
                        (self.council.focus + 1) % self.council.members.len().max(1);
                }
                KeyCode::PageDown | KeyCode::PageUp | KeyCode::Down | KeyCode::Up => {
                    let step = if matches!(key.code, KeyCode::Down | KeyCode::Up) {
                        2
                    } else {
                        10
                    };
                    if let Some(member) = self.council.members.get_mut(self.council.focus) {
                        member.scroll = if matches!(key.code, KeyCode::PageDown | KeyCode::Down) {
                            member.scroll.saturating_add(step)
                        } else {
                            member.scroll.saturating_sub(step)
                        };
                    }
                }
                _ => self.council_editor.key(key, false),
            },
            Page::Automations => self.automations_key(key),
            Page::Relay => self.relay_key(key)?,
            Page::Schedules => self.schedules_key(key)?,
            Page::RedTeam => self.redteam_key(key)?,
            Page::Contest => self.contest_key(key)?,
            Page::Task => match key.code {
                KeyCode::Char('v') => self.workbench_action("verification-status")?,
                KeyCode::Char('a') => self.workbench_action("verification-plan")?,
                KeyCode::Char('t') => self.workbench_action("verification-run")?,
                KeyCode::Up => self.change_selected = self.change_selected.saturating_sub(1),
                KeyCode::Down => {
                    self.change_selected = (self.change_selected + 1)
                        .min(self.task_view.changes.len().saturating_sub(1))
                }
                KeyCode::Enter => self.task_action("task-diff")?,
                KeyCode::Char('r') => self.task_action("task-check")?,
                KeyCode::Char('u') => self.task_action("task-undo")?,
                KeyCode::Char('U') => self.task_action("task-undo-all")?,
                KeyCode::Char('x') => self.task_action("task-export")?,
                KeyCode::Char('c') => self.task_action("task-configure")?,
                KeyCode::Char('m') => self.task_action("task-memory")?,
                KeyCode::Char('e') => self.task_action("task-evidence")?,
                KeyCode::Char('n') => self.task_action("task-note")?,
                KeyCode::Esc => self.action("pause-job")?,
                _ => {}
            },
            Page::Settings => match key.code {
                KeyCode::Left => {
                    self.settings_tab = (self.settings_tab + 4) % 5;
                    self.settings_selected = 0;
                }
                KeyCode::Right => {
                    self.settings_tab = (self.settings_tab + 1) % 5;
                    self.settings_selected = 0;
                }
                KeyCode::Up => self.settings_selected = self.settings_selected.saturating_sub(1),
                KeyCode::Down => {
                    self.settings_selected = (self.settings_selected + 1).min(
                        App::settings_tab_indexes(self.settings_tab)
                            .len()
                            .saturating_sub(1),
                    )
                }
                KeyCode::Enter => {
                    let indexes = App::settings_tab_indexes(self.settings_tab);
                    if let Some(global) = indexes.get(self.settings_selected) {
                        self.setting_action(*global)?;
                    }
                }
                _ => {}
            },
            Page::Help => match key.code {
                KeyCode::PageDown | KeyCode::Down => {
                    self.help_scroll = self.help_scroll.saturating_add(4)
                }
                KeyCode::PageUp | KeyCode::Up => {
                    self.help_scroll = self.help_scroll.saturating_sub(4)
                }
                _ => {}
            },
        }
        Ok(())
    }

    pub fn model_count(&self) -> usize {
        match self.model_tab {
            0 => self.artifacts.len(),
            1 => self.server_models.len(),
            _ => {
                if self.hub_files.is_empty() {
                    self.hub_models.len()
                } else {
                    self.hub_files.len()
                }
            }
        }
    }

    pub fn home_action(&mut self, index: usize) -> Result<()> {
        match index {
            0 => {
                if self.config.profiles.is_empty() {
                    self.source_group(1);
                    self.set_page(Page::Connections);
                } else {
                    self.new_conversation()?;
                }
            }
            2 => self.open_browser(BrowserKind::Project, self.preferences.project.clone())?,
            4 => self.set_page(Page::Connections),
            5 => self.action("templates")?,
            6 => {
                if self.engine_ready() {
                    let engine = crate::runtime::find_engine(
                        &self.root,
                        &self.requested_engine,
                        &self.preferences,
                    );
                    self.dialog = Some(Dialog::Notice {
                        title: "Agent engine and check isolation".into(),
                        body: format!(
                            "Engine: {}\n\nIsolated checks (Guided): {}\n\nAccess mode: {}. Full access runs the terminal and checks on this computer with your permissions, unisolated.\n\n`alt doctor` prints the same lines from a shell.",
                            engine.map_or_else(|| "not found".into(), |p| p.display().to_string()),
                            self.hardware.isolation.as_ref().map_or_else(
                                || "still being checked; reopen in a moment".into(),
                                crate::sandbox::isolation_line
                            ),
                            self.preferences.access_policy.label()
                        ),
                        scroll: 0,
                    });
                } else {
                    self.install_dialog(Component::Engine);
                }
            }
            7 => self.edit_brief(),
            1 => {
                if self
                    .preferences
                    .project
                    .parent()
                    .is_some_and(|p| p.join("lesson.json").is_file())
                {
                    self.practice_guide();
                } else {
                    self.new_practice()?;
                }
            }
            3 => self.task_action("task-configure")?,
            _ => {}
        }
        Ok(())
    }

    pub fn action(&mut self, action: &str) -> Result<()> {
        if action.starts_with("file")
            || action.starts_with("job-")
            || action.starts_with("jobs-")
            || action.starts_with("verification-")
            || matches!(
                action,
                "all-diffs" | "context-refresh" | "pin-requirement" | "unpin-requirement"
            )
        {
            return self.workbench_action(action);
        }

        if action.starts_with("task") || matches!(action, "access" | "hardware" | "evaluate") {
            return self.task_action(action);
        }
        match action {
            "quit" => {
                // A disposable view refresh yields to quitting; real work asks.
                if matches!(
                    &self.dialog,
                    Some(Dialog::Confirm {
                        action: ConfirmAction::Quit,
                        ..
                    })
                ) {
                    return Ok(());
                }
                if self.contest.running() {
                    self.interrupt(Dialog::Confirm{title:"Leave Alt?".into(),body:"A contest is running. It stops for every source; what each one changed so far stays in its copy, and you can read it here next time. Your conversation is saved.".into(),action:ConfirmAction::Quit,selected:0});
                } else if self.busy
                    || self.connecting
                    || self.transfer.is_some()
                    || self.job.as_ref().is_some_and(|job| !job.replaceable)
                {
                    self.interrupt(Dialog::Confirm{title:"Leave Alt?".into(),body:"Your conversation is saved. The active task and any download will stop; partial downloads can be resumed later.".into(),action:ConfirmAction::Quit,selected:0});
                } else if self.open_form_has_text() {
                    self.interrupt(Dialog::Confirm{title:"Leave Alt?".into(),body:"The form behind this question has text that is not saved. Go back to save it first, or leave without it.\n\nAn unsent message in Conversation is kept for next time.".into(),action:ConfirmAction::Quit,selected:0});
                } else {
                    self.quit = true;
                }
            }
            "new" => self.new_conversation()?,
            "connect" => self.connection_wizard(),
            "send" => self.send_prompt()?,
            "stop" => self.stop_turn()?,
            "reconnect" => self.start_workspace(self.session.clone())?,
            "allowance" => self.manager_action("inference-live", serde_json::json!({}))?,
            "brief" => self.edit_brief(),
            "project" => {
                self.open_browser(BrowserKind::Project, self.preferences.project.clone())?
            }
            "templates" => {
                self.dialog = Some(Dialog::Menu {
                    title: "What would you like to do?".into(),
                    description:
                        "Choose a starting point. You can edit the message before sending it."
                            .into(),
                    items: TEMPLATES
                        .iter()
                        .enumerate()
                        .map(|(i, (label, hint, _))| {
                            (label.to_string(), hint.to_string(), MenuAction::Template(i))
                        })
                        .collect(),
                    selected: 0,
                })
            }
            "source-find" => {
                self.source_search = true;
                self.nav_focus = false;
            }
            "council" => self.set_page(Page::Council),
            "relay" => self.set_page(Page::Relay),
            "switch-source" => self.source_switcher()?,
            "palette" => {
                self.dialog = Some(Dialog::Palette {
                    query: Editor::default(),
                    selected: 0,
                });
            }
            "tool-details" => {
                let tool = self
                    .tools
                    .get(self.tool_selected)
                    .context("No tool activity yet")?
                    .clone();
                self.dialog = Some(Dialog::ToolDetails { tool, scroll: 0 });
            }
            "refresh-models" => self.refresh_models()?,
            "use-model" => self.select_model()?,
            "hub-search" => {
                self.dialog=Some(Dialog::Input{title:"Find a model on Hugging Face".into(),hint:"Try Qwen3 heretic, Spark, or MiMo. The variant filter uses publisher names/tags, not a behavior test.".into(),editor:Editor::new(&self.hub_query),action:InputAction::SearchHub,multiline:false});
            }
            "hub-repo" => {
                self.dialog=Some(Dialog::Input{title:"Open a model repository".into(),hint:"Enter publisher/model-name. Only complete GGUF files with published checksums are offered.".into(),editor:Editor::default(),action:InputAction::DirectRepo,multiline:false});
            }
            "hub-back" => {
                self.hub_files.clear();
                self.model_selected = 0;
            }
            "variant-filter" => {
                self.variants_only = !self.variants_only;
                self.notify("Filter changed. Refresh the search to apply it.");
            }
            "import" => self.open_browser(BrowserKind::Model, self.preferences.project.clone())?,
            "runtime" => {
                if self.runtime_ready() {
                    self.notify("The local CPU runtime is installed. Select a local model and start a conversation.");
                } else {
                    self.install_dialog(Component::Inference);
                }
            }
            "pause-job" => {
                if let Some(job) = &mut self.job {
                    job.cancel.store(true, Ordering::Relaxed);
                    job.progress.stage = "Stop requested; finishing the current atomic operation. Downloads remain resumable.".into();
                }
            }
            "use-connection" => {
                let name = self
                    .config
                    .profiles
                    .keys()
                    .nth(self.connection_selected)
                    .context("Add a connection first")?
                    .clone();
                self.config.default_profile = name;
                self.config.save(&self.root)?;
                self.notify("Connection selected for new conversations.");
            }
            "edit-connection" => self.edit_connection()?,
            "test-connection" => {
                let (name, profile) = self
                    .config
                    .profiles
                    .iter()
                    .nth(self.connection_selected)
                    .context("Add a connection first")?;
                ensure!(
                    profile.local_model.is_none(),
                    "Start a conversation to load and check this local model"
                );
                let profile = profile.clone();
                let name = name.clone();
                self.model_tab = 1;
                self.set_page(Page::Models);
                self.launch_job("Testing connection", move |_, _| async move {
                    Ok(JobResult::Inventory(
                        name,
                        models::inventory(&profile).await?,
                    ))
                })?;
            }
            "remove-connection" => {
                let name = self
                    .config
                    .profiles
                    .keys()
                    .nth(self.connection_selected)
                    .context("No connection selected")?
                    .clone();
                self.dialog = Some(Dialog::Confirm {
                    title: "Remove this connection?".into(),
                    body: format!(
                        "{name}\n\nThis removes its saved settings. Your models, project files, and conversations are kept."
                    ),
                    action: ConfirmAction::RemoveConnection(name),
                    selected: 0,
                });
            }
            "resume" => {
                let id = self
                    .sessions
                    .get(self.session_selected)
                    .context("No conversation selected")?
                    .id
                    .clone();
                self.resume_workspace(id)?;
            }
            "rename" => {
                let session = self
                    .sessions
                    .get(self.session_selected)
                    .context("No conversation selected")?;
                self.dialog = Some(Dialog::Input {
                    title: "Name this conversation".into(),
                    hint: "Use a short title that will help you find it later.".into(),
                    editor: Editor::new(&session.title),
                    action: InputAction::Rename(session.id.clone()),
                    multiline: false,
                });
            }
            "export" => {
                let id = if self.page == Page::Sessions {
                    self.sessions
                        .get(self.session_selected)
                        .map(|s| s.id.clone())
                } else {
                    self.session.as_ref().map(|s| s.id.clone())
                }
                .context("No conversation to export yet")?;
                let root = self.root.clone();
                self.launch_io("Exporting conversation",move || {
                    let path=crate::store::Store::open(&root)?.export_files(&root,&id)?;
                    Ok(JobResult::Notice("Conversation exported".into(),format!("Saved Markdown and full JSONL evidence. Review project data before sharing.\n{}",path.display())))
                })?;
            }
            "show-archived" => {
                self.archived = !self.archived;
                self.refresh_sessions()?;
            }
            // A relay, a council or a change of source makes several
            // conversations of one job; they are listed as one until asked.
            "show-steps" => {
                self.every_part = !self.every_part;
                self.refresh_sessions()?;
            }
            "archive" => {
                let session = self
                    .sessions
                    .get(self.session_selected)
                    .context("No conversation selected")?;
                self.dialog = Some(Dialog::Confirm {
                    title: if self.archived {
                        "Restore conversation?"
                    } else {
                        "Archive conversation?"
                    }
                    .into(),
                    body: format!(
                        "{}\n\nYou can restore archived conversations at any time. Project files and model weights are unaffected.",
                        session.title
                    ),
                    action: ConfirmAction::Archive(session.id.clone(), !self.archived),
                    selected: 0,
                });
            }
            "search-sessions" => self.search_focus = true,
            "choose-folder" => {
                if let Some(Dialog::Browser {
                    kind: BrowserKind::Project,
                    path,
                    ..
                }) = &self.dialog
                {
                    let path = path.clone();
                    self.choose_project(&path)?;
                }
            }
            "type-path" => {
                let (kind, path) = if let Some(Dialog::Browser { kind, path, .. }) = &self.dialog {
                    (*kind, path.clone())
                } else {
                    return Ok(());
                };
                let action = match kind {
                    BrowserKind::Project => InputAction::ProjectPath,
                    BrowserKind::Model => InputAction::ImportPath,
                    BrowserKind::Engine => InputAction::EnginePath,
                    BrowserKind::Runtime => InputAction::RuntimePath,
                };
                self.dialog = Some(Dialog::Input {
                    title: "Enter a path".into(),
                    hint: "You can paste an absolute path. ~/ is supported.".into(),
                    editor: Editor::new(path.to_string_lossy()),
                    action,
                    multiline: false,
                });
            }
            "modal-cancel" => {
                return self.dialog_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            }
            "modal-submit" => {
                return self.dialog_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            }
            "save-brief" => {
                return self.dialog_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
            }
            "test-form" => return self.test_form(),
            "manual-model" => {
                if let Some(Dialog::Connection(form)) = self.dialog.clone() {
                    return self.manual_model(&form);
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn setting_action(&mut self, index: usize) -> Result<()> {
        match index {
            0 => {
                let values = [4096, 8192, 16384, 32768];
                let current = self
                    .current_profile()
                    .map(|(_, p)| p.context_tokens)
                    .unwrap_or(self.preferences.context_tokens);
                let n = values.iter().position(|v| *v == current).unwrap_or(0);
                self.preferences.context_tokens = values[(n + 1) % 4];
            }
            1 => {
                let values = [6, 12, 24];
                let current = self
                    .current_profile()
                    .map(|(_, p)| p.max_turns)
                    .unwrap_or(self.preferences.max_turns);
                let n = values.iter().position(|v| *v == current).unwrap_or(0);
                self.preferences.max_turns = values[(n + 1) % 3];
            }
            2 => return self.manager_action("appearance", serde_json::json!({})),
            3 => return self.cycle_layout(),
            4 => {
                self.preferences.mouse = !self.preferences.mouse;
                if self.preferences.mouse {
                    crossterm::execute!(std::io::stdout(), crossterm::event::EnableMouseCapture)?;
                } else {
                    crossterm::execute!(std::io::stdout(), crossterm::event::DisableMouseCapture)?;
                }
            }
            5 => {
                self.open_browser(BrowserKind::Engine, self.preferences.project.clone())?;
                return Ok(());
            }
            6 => {
                self.open_browser(BrowserKind::Runtime, self.preferences.project.clone())?;
                return Ok(());
            }
            7 => {
                self.edit_brief();
                return Ok(());
            }
            15 => return self.manager_action("runtime-settings", serde_json::json!({})),
            16 => return self.manager_action("benchmark-preview", serde_json::json!({})),
            17 => return self.manager_action("tools-focus", serde_json::json!({})),
            18 => return self.manager_action("qualify-preview", serde_json::json!({})),
            19 => return self.manager_action("inference-thinking", serde_json::json!({})),
            20 => return self.manager_action("params-menu", serde_json::json!({})),
            21 => return self.manager_action("probe-run", serde_json::json!({})),
            22 => return self.manager_action("cuda-runtime", serde_json::json!({})),
            24 => return self.source_switcher(),
            25 => {
                self.source_group(1);
                self.set_page(Page::Connections);
                return Ok(());
            }
            26 => {
                self.set_page(Page::Council);
                return Ok(());
            }
            28 => return self.manager_action("usage-open", serde_json::json!({})),
            27 => {
                self.set_page(Page::Relay);
                return Ok(());
            }
            29 => return self.manager_action("sched-open", serde_json::json!({})),
            30 => return self.manager_action("red-open", serde_json::json!({})),
            31 => return self.manager_action("red-trust", serde_json::json!({})),
            32 => return self.manager_action("desk-check", serde_json::json!({})),
            33 => return self.manager_action("contest-open", serde_json::json!({})),
            23 => return self.manager_action("motion", serde_json::json!({})),
            12 => return self.manager_action("manage-tools", serde_json::json!({})),
            13 => return self.manager_action("manage-storage", serde_json::json!({})),
            14 => return self.manager_action("manage-models", serde_json::json!({})),
            8 => return self.task_action("access"),
            9 => return self.task_action("hardware"),
            10 => return self.task_action("evaluate"),
            11 => {
                let profile = self
                    .config
                    .profiles
                    .get_mut(&self.config.default_profile)
                    .context("Choose a model first")?;
                profile.uncensored = !profile.uncensored;
                self.config.save(&self.root)?;
                self.notify("Publisher/user model claim updated. This does not establish its quality or refusal behavior.");
                return Ok(());
            }
            _ => {}
        }
        if index < 2
            && let Some(profile) = self.config.profiles.get_mut(&self.config.default_profile)
        {
            profile.context_tokens = self.preferences.context_tokens;
            profile.max_turns = self.preferences.max_turns;
            self.config.save(&self.root)?;
        }
        self.preferences.save(&self.root)?;
        self.notify("Settings saved. Context and step limits apply to new conversations.");
        Ok(())
    }

    pub(super) fn test_form(&mut self) -> Result<()> {
        let Some(Dialog::Connection(form)) = &self.dialog else {
            return Ok(());
        };
        let draft = self.draft(form)?;
        self.launch_job("Checking the connection", move |cancel, _| async move {
            let models = tokio::select! {
                result = models::inventory(&draft.profile) => result?,
                _ = models::cancelled(&cancel) => anyhow::bail!("Connection check cancelled"),
            };
            Ok(JobResult::Tested(draft, models))
        })
    }
    fn manual_model(&mut self, form: &ConnectionForm) -> Result<()> {
        let draft = self.draft(form)?;
        let current = if form.original.is_some() {
            draft.profile.model.clone()
        } else {
            String::new()
        };
        self.dialog = Some(Dialog::Input {
            title: "Enter a model identifier".into(),
            hint: "Use the exact name from your server. This saves without checking its inventory."
                .into(),
            editor: Editor::new(current),
            action: InputAction::ManualModel(Box::new(draft)),
            multiline: false,
        });
        Ok(())
    }
    pub(super) fn draft(&self, form: &ConnectionForm) -> Result<ConnectionDraft> {
        let key = form.fields[2].text.trim();
        let original = form.original.clone();
        let endpoint = form.fields[1].text.trim().trim_end_matches('/').to_owned();
        let api_key_env = (!key.is_empty()).then(|| key.to_owned());
        // B01: editing patches only the fields this form shows. Context, steps,
        // inference settings, the model and the uncensored claim are kept.
        let existing = original
            .as_ref()
            .and_then(|name| self.config.profiles.get(name))
            .filter(|p| p.local_model.is_none());
        let profile = if let Some(existing) = existing {
            let mut patched = existing.clone();
            patched.provider = form.provider;
            patched.endpoint = endpoint;
            patched.api_key_env = api_key_env;
            if form.dialect != patched.effective_inference().dialect {
                let mut settings = patched.effective_inference();
                settings.dialect = form.dialect;
                patched.inference = Some(settings);
            }
            patched
        } else if let Some(preset) = form.preset.and_then(|i| crate::presets::PRESETS.get(i)) {
            let mut profile = preset.profile(&self.preferences);
            profile.endpoint = endpoint;
            profile.api_key_env = api_key_env;
            profile
        } else {
            let mut inference = None;
            if form.dialect != crate::inference::Dialect::Auto {
                let mut settings =
                    crate::inference::Settings::legacy(self.preferences.context_tokens);
                settings.dialect = form.dialect;
                inference = Some(settings);
            }
            Profile {
                provider: form.provider,
                endpoint,
                model: "choose-next".into(),
                context_tokens: self.preferences.context_tokens,
                max_turns: self.preferences.max_turns,
                uncensored: false,
                api_key_env,
                local_model: None,
                inference,
                agent_options: Default::default(),
                runtime_key: None,
            }
        };
        profile.validate()?;
        ensure!(
            !form.fields[0].text.trim().is_empty(),
            "Give your connection a name"
        );
        Ok(ConnectionDraft {
            name: form.fields[0].text.trim().into(),
            profile,
            original,
        })
    }

    /// N02: dismissing the project chooser still lands in a working workspace
    /// instead of leaving every page dead.
    fn after_dismissal(&mut self) -> Result<()> {
        if self.dialog.is_none() && self.project_missing && !self.preferences.project.is_dir() {
            self.open_sandbox()?;
        }
        Ok(())
    }

    /// Edit, test and remove act on the tile that is highlighted, and only on
    /// a saved connection.
    fn on_chosen_source(&mut self, action: &'static str) -> Result<()> {
        let saved = matches!(
            self.shown_sources()
                .get(self.source_selected)
                .map(|s| &s.key),
            Some(super::sources::SourceKey::Connection(_))
        );
        if !saved {
            self.source_group(0);
            // With one saved source there is no doubt which one is meant.
            if self.config.profiles.len() != 1 {
                self.notify("Here are your saved sources. Choose one, then press the key again.");
                return Ok(());
            }
        }
        self.select_source(self.source_selected);
        self.action(action)
    }

    fn dialog_key(&mut self, key: KeyEvent) -> Result<()> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let Some(mut dialog) = self.dialog.take() else {
            return Ok(());
        };
        if key.code == KeyCode::Esc {
            if matches!(dialog, Dialog::Notice { .. } | Dialog::Confirm { .. }) {
                self.close_dialog();
            }
            return self.after_dismissal();
        }
        // Keep a recoverable form on validation errors.
        self.dialog = Some(dialog.clone());
        match &mut dialog {
            Dialog::Notice { scroll, .. } => {
                match key.code {
                    KeyCode::PageDown => *scroll = scroll.saturating_add(8),
                    KeyCode::PageUp => *scroll = scroll.saturating_sub(8),
                    KeyCode::Down => *scroll = scroll.saturating_add(4),
                    KeyCode::Up => *scroll = scroll.saturating_sub(4),
                    _ => {}
                }
                if key.code == KeyCode::Enter {
                    self.close_dialog();
                    return self.after_dismissal();
                }
            }
            Dialog::Menu {
                items, selected, ..
            } => match key.code {
                KeyCode::Down => *selected = (*selected + 1) % items.len().max(1),
                KeyCode::Up => {
                    *selected = (*selected + items.len().saturating_sub(1)) % items.len().max(1)
                }
                KeyCode::Enter => {
                    if let Some((_, _, action)) = items.get(*selected) {
                        return self.menu_action(action.clone());
                    }
                }
                _ => {}
            },
            Dialog::Palette { query, selected } => match key.code {
                KeyCode::Down => {
                    let count = self.palette_filtered().len();
                    *selected = (*selected + 1).min(count.saturating_sub(1));
                }
                KeyCode::Up => *selected = selected.saturating_sub(1),
                KeyCode::Enter => {
                    if let Some((_, _, action)) = self.palette_filtered().get(*selected) {
                        let action = action.clone();
                        return self.menu_action(action);
                    }
                }
                _ => {
                    query.key(key, false);
                    *selected = 0;
                }
            },
            Dialog::Connection(form) => match key.code {
                KeyCode::Tab | KeyCode::Down => form.focus = (form.focus + 1) % 3,
                KeyCode::BackTab | KeyCode::Up => form.focus = (form.focus + 2) % 3,
                KeyCode::Enter => return self.test_form(),
                // B07: Ctrl+M arrives as Enter in ordinary terminals; Alt+M is distinct.
                KeyCode::Char('m') | KeyCode::Char('M')
                    if ctrl || key.modifiers.contains(KeyModifiers::ALT) =>
                {
                    return self.manual_model(form);
                }
                _ => form.fields[form.focus].key(key, false),
            },
            Dialog::PickModel {
                draft,
                models,
                selected,
                query,
            } => {
                let shown = crate::presets::filter_models(models, &query.text).len();
                match key.code {
                    KeyCode::Up => *selected = selected.saturating_sub(1),
                    KeyCode::Down => *selected = (*selected + 1).min(shown.saturating_sub(1)),
                    KeyCode::Enter => {
                        let mut draft = (**draft).clone();
                        draft.profile.model = crate::presets::filter_models(models, &query.text)
                            .get(*selected)
                            .context("No model matches the search; edit it or press Esc")?
                            .id
                            .clone();
                        return self.save_connection(draft);
                    }
                    _ => {
                        query.key(key, false);
                        *selected = 0;
                    }
                }
            }
            Dialog::Input {
                editor,
                action,
                multiline,
                ..
            } => {
                if key.code == KeyCode::Enter && !*multiline
                    || ctrl && key.code == KeyCode::Char('s')
                {
                    return self.submit_input(action.clone(), editor.text.clone());
                }
                editor.key(key, *multiline);
            }
            Dialog::Browser {
                kind,
                path,
                entries,
                selected,
            } => match key.code {
                KeyCode::Up => *selected = selected.saturating_sub(1),
                KeyCode::Down => *selected = (*selected + 1).min(entries.len().saturating_sub(1)),
                KeyCode::Char('s') if ctrl && matches!(kind, BrowserKind::Project) => {
                    return self.choose_project(path);
                }
                KeyCode::Char('/') => return self.action("type-path"),
                KeyCode::Backspace => {
                    if let Some(parent) = path.parent() {
                        return self.open_browser(*kind, parent.to_path_buf());
                    }
                }
                KeyCode::Enter => {
                    if let Some((entry, size)) = entries.get(*selected) {
                        if size.is_none() {
                            return self.open_browser(*kind, entry.clone());
                        }
                        return match kind {
                            BrowserKind::Model => self.import_path(entry.clone()),
                            BrowserKind::Engine => self.submit_input(
                                InputAction::EnginePath,
                                entry.to_string_lossy().into(),
                            ),
                            BrowserKind::Runtime => self.submit_input(
                                InputAction::RuntimePath,
                                entry.to_string_lossy().into(),
                            ),
                            BrowserKind::Project => Ok(()),
                        };
                    }
                }
                _ => {}
            },
            Dialog::Confirm {
                action, selected, ..
            } => match key.code {
                KeyCode::Tab | KeyCode::BackTab | KeyCode::Left | KeyCode::Right => {
                    *selected = 1 - *selected
                }
                KeyCode::PageDown | KeyCode::Down => {
                    self.confirm_scroll.1 = self.confirm_scroll.1.saturating_add(4)
                }
                KeyCode::PageUp | KeyCode::Up => {
                    self.confirm_scroll.1 = self.confirm_scroll.1.saturating_sub(4)
                }
                KeyCode::Enter => {
                    if *selected == 0 {
                        self.close_dialog();
                        return self.after_dismissal();
                    }
                    return self.confirm(action.clone());
                }
                _ => {}
            },
            Dialog::ToolDetails { scroll, .. } => match key.code {
                KeyCode::PageUp | KeyCode::Up => *scroll = scroll.saturating_sub(5),
                KeyCode::PageDown | KeyCode::Down => *scroll = scroll.saturating_add(5),
                KeyCode::Enter => {
                    self.dialog = None;
                    return Ok(());
                }
                _ => {}
            },
        }
        self.dialog = Some(dialog);
        Ok(())
    }

    pub fn paste(&mut self, text: &str) {
        if self.page == Page::Jobs
            && self.workbench.attached
            && self.dialog.is_none()
            && self.permissions.is_empty()
        {
            if let Err(e) = self.terminal_input(serde_json::json!({"action":"input","text":text})) {
                self.error(e);
            }
            return;
        }

        if !self.permissions.is_empty() {
            return;
        }
        if self.dialog.is_none()
            && matches!(self.page, Page::Chat | Page::Home)
            && let Some(path) = crate::pictures::dropped(text)
        {
            self.name_picture(&path);
            return;
        }
        let accepted = match &mut self.dialog {
            Some(Dialog::Connection(form)) => form.fields[form.focus].insert(text, false),
            Some(Dialog::Input {
                editor, multiline, ..
            }) => editor.insert(text, *multiline),
            Some(Dialog::Palette { query, .. }) => query.insert(text, false),
            None if self.page == Page::Chat => self.composer.insert(text, true),
            Some(Dialog::PickModel { query, .. }) => query.insert(text, false),
            None if self.page == Page::Home => {
                self.set_page(Page::Chat);
                self.composer.insert(text, true)
            }
            None if self.page == Page::Council => self.council_editor.insert(text, false),
            None if self.page == Page::Contest && self.contest.shown().is_none() => {
                self.contest.focus = 0;
                self.contest_editor.insert(text, true)
            }
            None if self.page == Page::Relay => {
                self.relay.focus = 3;
                self.relay_editor.insert(text, true)
            }
            None if self.page == Page::Connections && self.source_search => {
                self.source_query.insert(text, false)
            }
            None if self.search_focus => self.session_search.insert(text, false),
            _ => true,
        };
        // B10: never drop a paste silently.
        if !accepted {
            self.error(format!(
                "That paste is {} KiB; a text field holds at most {} KiB, so nothing was inserted. Save the text in a project file and refer to it by its path instead.",
                text.len().div_ceil(1024),
                super::input::Editor::LIMIT / 1024
            ));
        }
    }

    /// The wheel scrolls whatever is under the pointer.
    fn wheel(&mut self, up: bool, x: u16, y: u16) -> Result<()> {
        let press = |code| KeyEvent::new(code, KeyModifiers::NONE);
        let page = if up {
            KeyCode::PageUp
        } else {
            KeyCode::PageDown
        };
        let step = if up { KeyCode::Up } else { KeyCode::Down };
        if !self.permissions.is_empty() {
            return self.key(press(page));
        }
        if let Some(dialog) = &self.dialog {
            let list = matches!(
                dialog,
                Dialog::Menu { .. }
                    | Dialog::Palette { .. }
                    | Dialog::PickModel { .. }
                    | Dialog::Browser { .. }
            );
            return self.key(press(if list { step } else { page }));
        }
        match self.page {
            Page::Chat => {
                let over = |hit: &Hit| {
                    self.hits.iter().any(|(r, h)| {
                        r.contains((x, y).into())
                            && std::mem::discriminant(h) == std::mem::discriminant(hit)
                    })
                };
                if over(&Hit::Tool(0)) {
                    self.tool_selected = if up {
                        self.tool_selected.saturating_sub(1)
                    } else {
                        (self.tool_selected + 1).min(self.tools.len().saturating_sub(1))
                    };
                } else if up {
                    self.chat_scroll = self.chat_scroll.saturating_add(3);
                } else {
                    self.chat_scroll = self.chat_scroll.saturating_sub(3);
                }
                Ok(())
            }
            Page::Council => {
                let under = self.hits.iter().rev().find_map(|(r, h)| match h {
                    Hit::Manage(action, state)
                        if action == "council-focus" && r.contains((x, y).into()) =>
                    {
                        state["index"].as_u64()
                    }
                    _ => None,
                });
                if let Some(index) = under {
                    self.council.focus = index as usize;
                }
                self.key(press(step))
            }
            // Scrolling reads on; it does not choose another result.
            Page::Contest if self.contest.shown().is_some() => self.key(press(page)),
            Page::Contest => Ok(()),
            Page::Help | Page::Context | Page::Home => self.key(press(page)),
            Page::Jobs if self.workbench.attached => self.key(press(page)),
            _ => self.key(press(step)),
        }
    }

    pub fn mouse(&mut self, kind: MouseEventKind, x: u16, y: u16) -> Result<()> {
        if matches!(kind, MouseEventKind::Moved | MouseEventKind::Drag(_)) {
            self.motion.hover = Some((x, y));
            // Dragging along the conversation's scrollbar follows the pointer.
            if matches!(kind, MouseEventKind::Drag(MouseButton::Left)) && self.dialog.is_none() {
                let bar = self.hits.iter().find_map(|(r, h)| match h {
                    Hit::Manage(a, state) if a == "chat-scrollbar" && r.x.abs_diff(x) <= 1 => {
                        Some(state.clone())
                    }
                    _ => None,
                });
                if let Some(bar) = bar {
                    self.scroll_to(&bar, y);
                }
            }
            return Ok(());
        }
        if self.motion.splash().is_some() {
            // A click cannot aim at a hidden screen: it only ends the splash.
            if matches!(kind, MouseEventKind::Down(_)) {
                self.motion.dismiss_splash();
            }
            return Ok(());
        }
        if matches!(kind, MouseEventKind::ScrollUp | MouseEventKind::ScrollDown) {
            return self.wheel(kind == MouseEventKind::ScrollUp, x, y);
        }
        if kind != MouseEventKind::Down(MouseButton::Left) {
            return Ok(());
        }
        self.motion.hover = Some((x, y));
        let found = self
            .hits
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains((x, y).into()))
            .cloned();
        if let Some((rect, _)) = &found {
            self.motion.pressed(*rect);
        }
        let hit = found.map(|(_, hit)| hit);
        match hit {
            Some(Hit::Nav(page)) => self.set_page(page),
            Some(Hit::Home(index)) => {
                self.home_selected = index;
                self.home_action(index)?;
            }
            Some(Hit::Button(action)) => self.action(action)?,
            Some(Hit::Manage(action, state)) if action == "chat-scrollbar" => {
                self.scroll_to(&state, y)
            }
            Some(Hit::Manage(action, state)) => self.manager_action(&action, state)?,
            Some(Hit::Source(index)) => self.open_source(index)?,
            Some(Hit::SourceGroup(group)) => self.source_group(group),
            Some(Hit::ModelTab(tab)) => {
                self.model_tab = tab;
                self.model_selected = 0;
            }
            Some(Hit::SettingsTab(tab)) => {
                self.settings_tab = tab;
                self.settings_selected = 0;
            }
            Some(Hit::Field(index)) => {
                if let Some(Dialog::Connection(form)) = &mut self.dialog {
                    form.focus = index;
                }
            }
            Some(Hit::Choice(choice)) => {
                if !self.permissions.is_empty() {
                    self.permission(choice)?;
                } else if let Some(Dialog::Confirm { selected, .. }) = &mut self.dialog {
                    *selected = choice;
                    self.dialog_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))?;
                } else if let Some(Dialog::Menu { selected, .. }) = &mut self.dialog {
                    *selected = choice;
                    self.dialog_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))?;
                } else if let Some(Dialog::Palette { selected, .. }) = &mut self.dialog {
                    *selected = choice;
                    self.dialog_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))?;
                }
            }
            Some(Hit::Tool(index)) if self.dialog.is_none() => {
                self.tool_selected = index;
                self.tools_focus = self.page == Page::Chat;
                self.action("tool-details")?;
            }
            Some(Hit::Row(index)) => match &mut self.dialog {
                Some(Dialog::Browser { selected, .. })
                | Some(Dialog::PickModel { selected, .. }) => *selected = index,
                _ => match self.page {
                    Page::Files => self.workbench.file_selected = index,
                    Page::Jobs => self.workbench.job_selected = index,
                    Page::Task => self.change_selected = index,
                    Page::Models => self.model_selected = index,
                    Page::Sessions => self.session_selected = index,
                    Page::Settings => {
                        self.settings_selected = index;
                        let indexes = App::settings_tab_indexes(self.settings_tab);
                        if let Some(global) = indexes.get(index) {
                            self.setting_action(*global)?;
                        }
                    }
                    _ => {}
                },
            },
            Some(Hit::Composer) => {
                self.nav_focus = false;
                self.tools_focus = false;
            }
            _ => {}
        }
        Ok(())
    }
}
