//! Labelled settings workflows; commands remain available for advanced users.
use super::{app::*, input::Editor};
use crate::{extensions, models, packs, storage};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
impl App {
    pub(super) fn manager_menu(
        &mut self,
        title: &str,
        description: &str,
        items: Vec<(String, String, String, Value)>,
    ) {
        self.dialog = Some(Dialog::Menu {
            title: title.into(),
            description: description.into(),
            items: items
                .into_iter()
                .map(|(a, b, action, state)| (a, b, MenuAction::Manager { action, state }))
                .collect(),
            selected: 0,
        });
    }
    pub(super) fn manager_input(
        &mut self,
        title: &str,
        hint: &str,
        action: &str,
        state: Value,
        initial: &str,
    ) {
        self.dialog = Some(Dialog::Input {
            title: title.into(),
            hint: hint.into(),
            action: InputAction::Manager {
                action: action.into(),
                state,
            },
            editor: Editor::new(initial),
            multiline: false,
        });
    }
    pub(super) fn manager_confirm(
        &mut self,
        title: &str,
        body: String,
        action: &str,
        state: Value,
    ) {
        self.dialog = Some(Dialog::Confirm {
            title: title.into(),
            body,
            action: ConfirmAction::Manager {
                action: action.into(),
                state,
            },
            selected: 0,
        });
    }
    pub fn manager_action(&mut self, action: &str, state: Value) -> Result<()> {
        if action == "close" {
            self.dialog = None;
            return Ok(());
        }
        if action.starts_with("desk-") {
            return self.manage_check(action, state);
        }
        if action == "engine-install" {
            self.dialog = None;
            self.install_dialog(crate::runtime::Component::Engine);
            return Ok(());
        }
        if action == "project-pick" {
            return self.action("project");
        }
        if action.starts_with("council-") {
            return self.manage_council(action, state);
        }
        if action.starts_with("contest-") {
            return self.manage_contest(action, state);
        }
        if matches!(
            action,
            "copy"
                | "compose"
                | "expand"
                | "message-copy"
                | "message-reuse"
                | "chat-bottom"
                | "suggest-pick"
                | "unqueue"
                | "picture-paste"
                | "picture-add"
        ) {
            return self.manage_chat(action, state);
        }
        if action == "usage-open" {
            let title = "Usage by source".to_owned();
            if self.job.is_none() {
                let root = self.root.clone();
                return self.launch_io("Counting messages", move || {
                    let usage = crate::store::Store::open(&root)?.usage()?;
                    Ok(JobResult::Notice(title, crate::usage::table(&usage)))
                });
            }
            // Something else is running; the last count is close enough.
            self.dialog = Some(Dialog::Notice {
                title,
                body: crate::usage::table(&self.usage),
                scroll: 0,
            });
            return Ok(());
        }
        if action.starts_with("sched-") {
            return self.manage_schedule(action, state);
        }
        if action.starts_with("red-") {
            if self.redteam.project_differs(&self.preferences.project) {
                self.redteam_load();
            }
            return self.manage_redteam(action, state);
        }
        if action.starts_with("relay-") {
            return self.manage_relay(action, state);
        }
        if action == "limit-open" {
            self.limit_menu();
            return Ok(());
        }
        if action.starts_with("turn-") {
            return self.manage_turn(action, state);
        }
        if action == "home-resume" {
            let id = state["id"].as_str().context("Missing conversation")?;
            return self.resume_workspace(id.to_owned());
        }
        if action == "source-group" {
            self.source_group(state["group"].as_u64().unwrap_or(1) as usize);
            self.set_page(Page::Connections);
            return Ok(());
        }
        if action.starts_with("source-") {
            return self.manage_sources(action, state);
        }
        if action.starts_with("key-") {
            return self.manage_keys(action, state);
        }
        if action == "control-set" {
            return self.manage_control(state);
        }
        if action == "control-open" {
            use crate::agents::ControlKind;
            return self.control_menu(match state["kind"].as_str() {
                Some("model") => ControlKind::Model,
                Some("effort") => ControlKind::Effort,
                _ => ControlKind::Mode,
            });
        }
        if action.starts_with("params-") {
            return self.manage_params(action, state);
        }
        if action.starts_with("probe-") {
            return self.manage_probe(action, state);
        }
        if action.starts_with("cuda-") {
            return self.manage_cuda(action, state);
        }
        if action.starts_with("inference-") {
            return self.manage_inference(action, state);
        }
        if action.starts_with("candidates-") {
            return self.manage_candidates(action, state);
        }
        if action.starts_with("instructions-") {
            let mut prefs = self.preferences.clone();
            match action {
                "instructions-menu" => {
                    let mut items = vec![(
                        "Use the standard instructions".into(),
                        "Clear a reviewed supplement".into(),
                        "instructions-clear".into(),
                        json!({}),
                    )];
                    for row in crate::instructions::list(&self.root)? {
                        let id = row["id"].as_str().context("Instruction id")?;
                        items.push((
                            format!("Review {}", &id[..12]),
                            "Inspect its changes and validation before applying".into(),
                            "instructions-preview".into(),
                            json!({"id":id}),
                        ));
                    }
                    self.manager_menu("Reviewed instruction improvements","Offline optimization creates drafts. Activation requires recorded development/validation splits, actual behavioral evidence and a completed review.",items);
                }
                "instructions-preview" => {
                    let id = state["id"].as_str().context("Instruction id")?;
                    let current = prefs
                        .instruction_version
                        .as_deref()
                        .map(|id| crate::instructions::text(&self.root, id))
                        .transpose()?
                        .unwrap_or_default();
                    let proposed = crate::instructions::text(&self.root, id)?;
                    self.manager_confirm(
                        "Apply these reviewed instructions?",
                        format!(
                            "{}\n\n{}",
                            similar::TextDiff::from_lines(&current, &proposed)
                                .unified_diff()
                                .context_radius(3)
                                .header("active", "candidate"),
                            serde_json::to_string_pretty(&crate::instructions::metadata(
                                &self.root, id
                            )?)?
                        ),
                        "instructions-use",
                        state,
                    );
                }
                "instructions-use" | "instructions-clear" => {
                    ensure!(
                        !self.busy && !self.connecting,
                        "Stop the current task first"
                    );
                    let id = if action == "instructions-use" {
                        state["id"].as_str()
                    } else {
                        None
                    };
                    crate::instructions::activate(&self.root, &mut prefs, id)?;
                    self.preferences = prefs;
                    self.workspace = None;
                    self.connected = false;
                    self.notify("Instruction choice saved for the next connection. Version history is retained for rollback.");
                }
                _ => anyhow::bail!("Unknown instruction action"),
            }
            return Ok(());
        }
        if action == "workflow-settings" {
            self.manager_menu("Task workflow","Access and model selection remain separate settings. Host workflow supplies inspect/patch/check/recover steps instead of requiring a model-written plan.",vec![("Model writes a plan".into(),"Existing behavior".into(),"workflow-save".into(),json!({"mode":"model-plan"})),("Host guides each step".into(),"Uses current source revisions and actual check results".into(),"workflow-save".into(),json!({"mode":"host"}))]);
            return Ok(());
        }
        if action == "workflow-save" {
            ensure!(
                !self.busy && !self.connecting,
                "Stop the current task first"
            );
            self.preferences.workflow = serde_json::from_value(state["mode"].clone())?;
            self.preferences.save(&self.root)?;
            self.workspace = None;
            self.connected = false;
            self.notify("Task workflow saved for your next connection.");
            return Ok(());
        }
        if action.starts_with("check-") {
            return self.manage_verification(action, state);
        }
        if action == "tools-focus" {
            self.manager_menu("Which tools fit this task?","This changes the schemas shown on the next connection. Full access remains an independent setting. Select All whenever the task needs a wider tool set.",
                [("All native tools","all"),("Inspect and explain","inspect"),("Read, edit and run named checks","coding"),("Terminal and file reading","terminal"),("Compact: smaller context, simple text edits, whole small-file rewrites","compact"),("Compact with line-array edits","compact-lines")].into_iter().map(|(label,profile)|(label.into(),String::new(),"tools-focus-save".into(),json!({"profile":profile}))).collect());
            return Ok(());
        }
        if action == "tools-focus-save" {
            ensure!(
                !self.busy && !self.connecting,
                "Stop the current task before changing tool focus"
            );
            self.preferences.tool_profile = serde_json::from_value(state["profile"].clone())?;
            self.preferences.save(&self.root)?;
            self.workspace = None;
            self.connected = false;
            self.notify("Tool focus saved. Your next message connects with the selected tools.");
            return Ok(());
        }
        if action == "appearance" {
            let current = self.theme.name;
            let items: Vec<_> = crate::tui::theme::THEMES
                .iter()
                .map(|t| {
                    (
                        format!(
                            "{}{}",
                            t.name,
                            if t.name == current {
                                "  · current"
                            } else {
                                ""
                            }
                        ),
                        t.blurb.to_string(),
                        "theme-select".into(),
                        json!({"name":t.name}),
                    )
                })
                .collect();
            self.manager_menu(
                "Appearance",
                "Choose a theme. Alt redraws immediately; nothing else changes.",
                items,
            );
            return Ok(());
        }
        if action == "motion" {
            let current = self.motion.level;
            let items = crate::tui::motion::Level::ALL
                .iter()
                .map(|level| {
                    (
                        format!(
                            "{}{}",
                            level.label(),
                            if *level == current {
                                "  · current"
                            } else {
                                ""
                            }
                        ),
                        level.describe().to_string(),
                        "motion-select".into(),
                        json!({"level":level.saved_name()}),
                    )
                })
                .collect();
            self.manager_menu(
                "Motion",
                "How much the interface animates. Input is never delayed; Off draws every frame in its final state.",
                items,
            );
            return Ok(());
        }
        if action == "motion-select" {
            let name = state["level"].as_str().context("Motion level")?;
            let level = crate::tui::motion::Level::from_name(name);
            self.preferences.motion = level.saved_name().to_owned();
            self.preferences.save(&self.root)?;
            self.motion.set_level(level);
            self.notify(format!("Motion: {}. {}", level.label(), level.describe()));
            return Ok(());
        }
        if action == "theme-select" {
            let name = state["name"].as_str().context("Theme")?;
            self.theme = crate::tui::theme::by_name(name);
            self.preferences.theme = name.to_owned();
            self.preferences.save(&self.root)?;
            self.notify(format!(
                "Theme changed to {name}. Everything else is unchanged."
            ));
            return Ok(());
        }
        if action == "skills-settings" {
            let disabled = self.preferences.skills_disabled.clone();
            let mut items: Vec<_> = crate::skills::catalog()
                .into_iter()
                .filter(|skill| !crate::skills::is_disabled(skill.id, &disabled))
                .map(|skill| {
                    (
                        skill.id.into(),
                        format!("{} · {}", skill.description, skill.prerequisites),
                        "skills-select".into(),
                        json!({"id":skill.id}),
                    )
                })
                .collect();
            items.insert(
                0,
                (
                    "No active procedure".into(),
                    "Host may suggest relevant metadata".into(),
                    "skills-select".into(),
                    json!({"id":null}),
                ),
            );
            self.manager_menu("Choose a task skill","One bounded procedure enters the next prompt. Helpers use your existing execution access; their native skill tool returns actual evidence.",items);
            return Ok(());
        }
        if action == "skills-manager" {
            let disabled = self.preferences.skills_disabled.clone();
            let items: Vec<_> = crate::skills::catalog()
                .into_iter()
                .map(|skill| {
                    (
                        format!(
                            "{} {}",
                            if crate::skills::is_disabled(skill.id, &disabled) {
                                "[off]"
                            } else {
                                "[on] "
                            },
                            skill.id
                        ),
                        format!("{} · {}", skill.description, skill.prerequisites),
                        "skill-toggle".into(),
                        json!({"id":skill.id}),
                    )
                })
                .collect();
            self.manager_menu("Bundled skills","Select to switch a skill on or off. Off means the model is never offered it; the active-procedure choice is separate and unaffected.",items);
            return Ok(());
        }
        if action == "skill-toggle" {
            ensure!(
                !self.busy && !self.connecting,
                "Stop the current task before changing skills"
            );
            let id = state["id"].as_str().context("Skill")?.to_owned();
            if let Some(position) = self
                .preferences
                .skills_disabled
                .iter()
                .position(|d| d == &id)
            {
                self.preferences.skills_disabled.remove(position);
            } else {
                // A skill switched off cannot stay the active procedure.
                if self.preferences.active_skill.as_deref() == Some(id.as_str()) {
                    self.preferences.active_skill = None;
                }
                self.preferences.skills_disabled.push(id);
            }
            self.preferences.save(&self.root)?;
            self.workspace = None;
            self.connected = false;
            self.manager_action("skills-manager", json!({}))?;
            return Ok(());
        }
        if action == "skills-select" {
            ensure!(
                !self.busy && !self.connecting,
                "Stop the current task first"
            );
            self.preferences.active_skill = state["id"].as_str().map(str::to_owned);
            self.preferences.save(&self.root)?;
            self.workspace = None;
            self.connected = false;
            self.notify("Skill choice saved for the next connection.");
            return Ok(());
        }
        if action == "native-probe" {
            let profile = self.current_profile().context("Choose a model")?.1.clone();
            let root = self.root.clone();
            let prefs = self.preferences.clone();
            let mut previous_workspace = self.workspace.take();
            self.connected = false;
            self.launch_job("Testing native model tools", move |cancel, _| async move {
                if let Some(workspace) = previous_workspace.as_mut() {
                    workspace.stop().await;
                }
                let report =
                    crate::native::probe(&root, &prefs, &profile, 180, false, cancel).await?;
                Ok(JobResult::Notice(
                    "Native model tools".into(),
                    serde_json::to_string_pretty(&report)?,
                ))
            })?;
            return Ok(());
        }
        if action == "qualify-history" {
            let root = self.root.clone();
            let model = self
                .current_profile()
                .context("Choose a model")?
                .1
                .model
                .clone();
            self.launch_io("Reading saved compatibility measurements", move || {
                Ok(JobResult::Notice(
                    "Measured compatibility".into(),
                    crate::qualification::history(&root, &model)?,
                ))
            })?;
            return Ok(());
        }
        if action == "qualify-preview" {
            self.manager_menu("Model qualification","Measure this computer or review previous results. Generation speed alone does not prove coding quality.",vec![("Run context and restart measurements".into(),"2K, 4K and 8K context; preserves your settings".into(),"qualify-confirm".into(),json!({})),("Review saved measurements".into(),"Inspect passed and failed attempts for this model".into(),"qualify-history".into(),json!({}))]);
            return Ok(());
        }
        if action == "qualify-confirm" {
            let (_, profile) = self.current_profile().context("Choose a model first")?;
            ensure!(
                profile.uncensored,
                "Select an explicitly marked uncensored/abliterated model first"
            );
            self.manager_confirm("Measure this model on your computer?",format!("{}\nContexts: 2048, 4096, 8192. Three generation samples per context plus owned-runtime stop and restart. May take several minutes. Settings and selected model stay unchanged; each attempt is saved.",profile.model),"qualify-run",json!({}));
            return Ok(());
        }
        if action == "qualify-run" {
            ensure!(
                !self.busy && !self.connecting,
                "Stop the current task before qualification"
            );
            let root = self.root.clone();
            let prefs = self.preferences.clone();
            let profile = self.current_profile().context("Choose a model")?.1.clone();
            self.launch_job(
                "Qualifying selected model contexts",
                move |cancel, _| async move {
                    let result = crate::qualification::run(
                        &root,
                        &prefs,
                        &profile,
                        &[2048, 4096, 8192],
                        1,
                        cancel,
                    )
                    .await?;
                    Ok(JobResult::Notice(
                        "Qualification evidence".into(),
                        crate::qualification::summary(&result),
                    ))
                },
            )?;
            return Ok(());
        }
        match action {
            "language-start" | "language-file" | "language-position" | "language-name"
            | "language-query" | "language-result" | "language-apply" => {
                self.manage_language(action, state)
            }
            "runtime-settings"
            | "runtime-field"
            | "runtime-save"
            | "benchmark-preview"
            | "benchmark-run"
            | "runtime-thinking"
            | "runtime-thinking-save" => self.manage_runtime(action, state),
            "manage-storage"
            | "storage-usage"
            | "diagnostics"
            | "storage-report"
            | "save-diagnostics"
            | "backup"
            | "backup-run"
            | "restore"
            | "restore-destination"
            | "restore-preview"
            | "restore-run"
            | "history-days"
            | "history-preview"
            | "history-preview-result"
            | "history-run"
            | "history-restore"
            | "history-restore-run"
            | "retention"
            | "retention-preview"
            | "retention-preview-result"
            | "retention-run" => self.manage_storage(action, state),
            "manage-models"
            | "hub-auth-help"
            | "cache-destination"
            | "cache-run"
            | "model-remove-preview"
            | "model-remove" => self.manage_models(action, state),
            "extensions" => self.manage_extensions(action, state),
            action if action.starts_with("extension-") => self.manage_extensions(action, state),
            "manage-tools" | "packs" | "pack-configure" | "pack-url" | "pack-selector"
            | "pack-contains" | "pack-requirements" | "git-configure" | "git-branch"
            | "git-paths" | "git-message" | "pack-preview" | "pack-run" | "findings"
            | "finding-select" | "finding-preview" | "finding-run" | "findings-export" => {
                self.manage_workflows(action, state)
            }
            _ => anyhow::bail!("Unknown management action {action}"),
        }
    }
    fn manage_language(&mut self, action: &str, mut state: Value) -> Result<()> {
        let value = state["value"].as_str().unwrap_or("").to_owned();
        match action {
            "language-start" => self.manager_input(
                "Language server executable",
                "For example rust-analyzer or an absolute server path. It runs with Full access.",
                "language-file",
                json!({}),
                "rust-analyzer",
            ),
            "language-file" => self.manager_input(
                "Source file",
                "Relative path inside this project.",
                "language-position",
                json!({"server":value}),
                "",
            ),
            "language-position" => {
                state["path"] = json!(value);
                self.manager_input(
                    "Identifier position",
                    "Line:column, both starting at 1. Columns count UTF-16 units.",
                    "language-name",
                    state,
                    "1:1",
                );
            }
            "language-name" => {
                let (line, column) = value.split_once(':').context("Use line:column")?;
                state["line"] = json!(line.parse::<u32>()?);
                state["column"] = json!(column.parse::<u32>()?);
                self.manager_input(
                    "New name, or blank for references",
                    "A rename opens a multi-file diff before any file changes.",
                    "language-query",
                    state,
                    "",
                );
            }
            "language-query" => {
                state["rename"] = json!(value);
                let root = self.root.clone();
                let cwd = self.preferences.project.clone();
                let policy = self.preferences.access_policy;
                self.launch_job("Querying language server",move|cancel,_|async move{let server=std::path::PathBuf::from(state["server"].as_str().context("Server")?);let name=state["rename"].as_str().unwrap_or("");let operation=crate::language::query(&root,&cwd,crate::language::Query{server:&server,args:&[],path:state["path"].as_str().context("Path")?,line:state["line"].as_u64().context("Line")? as u32,column:state["column"].as_u64().context("Column")? as u32,new_name:(!name.is_empty()).then_some(name)},policy);let result=tokio::select!{r=operation=>r?,_=models::cancelled(&cancel)=>anyhow::bail!("Language-server query cancelled; no source edits applied")};Ok(JobResult::Manager("language-result".into(),result))})?;
            }
            "language-result" => {
                if let Some(changes) = state["changes"].as_array() {
                    let changes: Vec<crate::project::Change> = changes
                        .iter()
                        .map(|c| serde_json::from_value(c.clone()))
                        .collect::<std::result::Result<_, _>>()?;
                    let diff = changes
                        .iter()
                        .map(|c| format!("{}\n{}\n", c.path, c.diff()))
                        .collect::<String>();
                    self.manager_confirm("Apply this identifier rename?",format!("Each edit has a checkpoint. Stale files are rejected before application.\n\n{diff}"),"language-apply",json!({"ids":changes.iter().map(|c|&c.id).collect::<Vec<_>>()}));
                } else {
                    self.dialog = Some(Dialog::Notice {
                        title: "Language-server references".into(),
                        body: serde_json::to_string_pretty(&state)?,
                        scroll: 0,
                    });
                }
            }
            "language-apply" => {
                let ids: Vec<String> = serde_json::from_value(state["ids"].clone())?;
                let root = self.root.clone();
                let cwd = self.preferences.project.clone();
                let policy = self.preferences.access_policy;
                self.launch_io("Applying identifier rename", move || {
                    crate::language::apply(&root, &cwd, &ids, policy)?;
                    Ok(JobResult::Saved("Rename applied with checkpoints. Run project checks before declaring it complete.".into()))
                })?;
            }
            _ => anyhow::bail!("Unknown management action {action}"),
        }
        Ok(())
    }
    fn manage_candidates(&mut self, action: &str, state: Value) -> Result<()> {
        match action {
            "candidates-start"=>self.manager_input("Explore independently checked candidates","Describe the change. Configure required independent Tests checks in Task first.","candidates-effort",json!({}),""),
            "candidates-effort"=> {
                let goal=state["value"].as_str().context("Goal missing")?;ensure!(!goal.trim().is_empty(),"Describe the requested change");
                self.manager_menu("Choose effort","Choose the number of serial source candidates. The next screen sets one shared allowance. A verified candidate stops further work.",[("Quick","quick","One source candidate"),("Careful","careful","Up to two serial source candidates"),("Thorough","thorough","Up to three serial source candidates")].into_iter().map(|(label,effort,description)|(label.into(),description.into(),"candidates-budget".into(),json!({"goal":goal,"effort":effort}))).collect());
            },
            "candidates-budget"=> {
                let mut items=vec![];
                for (label,seconds,tokens,requests) in [("Standard",600,8192,12),("Modest",300,4096,8),("Extended",1200,16384,24)] {
                    let mut selected=state.clone();selected["seconds"]=json!(seconds);selected["generated_tokens"]=json!(tokens);selected["requests"]=json!(requests);
                    items.push((label.into(),format!("{} minutes · {} generated tokens · {} model requests shared",seconds/60,tokens,requests),"candidates-run".into(),selected));
                }
                items.push(("Set your own allowance".into(),"Time, generated tokens and request count".into(),"candidates-custom".into(),state));
                self.manager_menu("Shared candidate allowance","The selected model, context, tool focus and access stay separate. All candidates divide this one allowance; model loading and checks use its time.",items);
            },
            "candidates-custom"=>self.manager_input("Shared time in seconds","30 to 3600 seconds, including model loading and checks","candidates-custom-tokens",state,"600"),
            "candidates-custom-tokens"=> {
                let mut next=state.clone();next["seconds"]=json!(state["value"].as_str().context("Time")?.parse::<u64>()?);
                self.manager_input("Shared generated tokens","At least 128; thinking, drafts and final replies use the same allowance","candidates-custom-requests",next,"8192");
            },
            "candidates-custom-requests"=> {
                let mut next=state.clone();next["generated_tokens"]=json!(state["value"].as_str().context("Tokens")?.parse::<u32>()?);
                self.manager_input("Shared model request count","At least one per candidate; every inference request counts","candidates-custom-run",next,"12");
            },
            "candidates-custom-run"=> {
                let mut next=state.clone();next["requests"]=json!(state["value"].as_str().context("Requests")?.parse::<u32>()?);
                self.manage_candidates("candidates-run",next)?;
            },
            "candidates-run"=> {
                ensure!(!self.busy&&!self.connecting,"Stop the current task first");let seconds=state["seconds"].as_u64().context("Time allowance")?;let tokens=u32::try_from(state["generated_tokens"].as_u64().context("Token allowance")?)?;let requests=u32::try_from(state["requests"].as_u64().context("Request allowance")?)?;let goal=state["goal"].as_str().context("Goal")?.to_owned();let effort=serde_json::from_value(state["effort"].clone())?;let profile=self.current_profile().context("Choose a model")?.1.clone();let prefs=self.preferences.clone();let data=self.root.clone();let cwd=prefs.project.clone(); let mut previous_workspace=self.workspace.take();self.connected=false;let engine=crate::runtime::find_engine(&data,std::path::Path::new("goose"),&prefs).context(crate::runtime::ENGINE_MISSING)?;
                self.launch_job("Exploring verified candidates",move|cancel,_|async move {if let Some(workspace)=previous_workspace.as_mut(){workspace.stop().await;} let result=crate::candidates::run(&data,&cwd,&engine,&profile,&prefs,&goal,effort,seconds,tokens,requests,None,cancel).await?;Ok(JobResult::Manager("candidates-review".into(),serde_json::to_value(result)?))})?;
            },
            "candidates-review"=> {
                let id=state["id"].as_str().context("Candidate run id")?;let mut items=vec![("Inspect run evidence".into(),format!("{} · {} generated tokens charged",state["status"],state["spent_generated_tokens"]),"candidates-inspect".into(),state.clone())];
                for row in state["rows"].as_array().into_iter().flatten().filter(|r|r["eligible"]==true){items.push((format!("Review candidate {}",row["index"]),"Independent required checks passed on its current revision".into(),"candidates-preview".into(),json!({"id":id,"index":row["index"],"diffs":row["diffs"]})));}
                self.manager_menu("Candidate results","Your original project is unchanged by source-copy edits. Full access terminal actions retain normal host side effects. Apply only after reviewing its diff.",items);
            },
            "candidates-inspect"=>self.dialog=Some(Dialog::Notice{title:"Candidate evidence".into(),body:serde_json::to_string_pretty(&state)?,scroll:0}),
            "candidates-preview"=>self.manager_confirm("Apply this reviewed candidate?",format!("{}\n\nChecks will need to run again on the original project after applying. Source conflicts are rejected.",serde_json::to_string_pretty(&state["diffs"])?),"candidates-apply",state),
            "candidates-apply"=> {
                let id=state["id"].as_str().context("Candidate id")?.to_owned();let index=state["index"].as_u64().context("Candidate index")? as usize;let root=self.root.clone();let cwd=self.preferences.project.clone();let policy=self.preferences.access_policy;
                self.launch_io("Applying verified candidate",move||{let report=crate::candidates::promote(&root,&cwd,&id,index,policy)?;Ok(JobResult::Notice("Candidate applied with checkpoints".into(),serde_json::to_string_pretty(&report)?))})?;
            },_=>anyhow::bail!("Unknown candidate action"),
        }
        Ok(())
    }
    fn manage_inference(&mut self, action: &str, state: Value) -> Result<()> {
        if action.starts_with("inference-live") {
            return self.manage_live_allowance(action, state);
        }
        if action == "inference-cutoff" {
            return self.cutoff_recovery();
        }
        if action == "inference-cutoff-apply" {
            let choice: crate::inference::Thinking =
                state["thinking"].as_str().unwrap_or("off").parse()?;
            return self.apply_cutoff_thinking(choice);
        }
        let (name, profile) = self
            .current_profile()
            .context("Choose a connection first")?;
        let name = name.to_owned();
        let profile = profile.clone();
        let settings = profile.effective_inference();
        match action {
            "inference-settings" => {
                let fields = [
                    (
                        "output_tokens",
                        "Total output tokens",
                        settings.output_tokens.to_string(),
                        "Per response, including thinking and tool arguments",
                    ),
                    (
                        "action_headroom",
                        "Action headroom",
                        settings.action_headroom.to_string(),
                        "Thinking budget must leave this many output tokens",
                    ),
                    (
                        "reasoning_tokens",
                        "Thinking token budget",
                        settings
                            .reasoning_tokens
                            .map(|v| v.to_string())
                            .unwrap_or_default(),
                        "Blank uses server default. Requires a supported thinking parser",
                    ),
                    (
                        "temperature",
                        "Temperature",
                        settings
                            .temperature
                            .map(|v| v.to_string())
                            .unwrap_or_default(),
                        "Blank uses selected server's default",
                    ),
                    (
                        "top_p",
                        "Top-p",
                        settings.top_p.map(|v| v.to_string()).unwrap_or_default(),
                        "Blank uses selected server's default",
                    ),
                    (
                        "top_k",
                        "Top-k",
                        settings.top_k.map(|v| v.to_string()).unwrap_or_default(),
                        "Requires owned llama.cpp or an explicitly qualified external server",
                    ),
                    (
                        "min_p",
                        "Min-p",
                        settings.min_p.map(|v| v.to_string()).unwrap_or_default(),
                        "Requires owned llama.cpp or an explicitly qualified external server",
                    ),
                    (
                        "total_generated_tokens",
                        "Shared generated tokens",
                        settings.total_generated_tokens.map(|v|v.to_string()).unwrap_or_default(),
                        "Per connection, shared across messages. Blank leaves this allowance unlimited",
                    ),
                    (
                        "max_requests",
                        "Shared model calls",
                        settings.max_requests.map(|v|v.to_string()).unwrap_or_default(),
                        "Per connection, including retries. Blank leaves this allowance unlimited",
                    ),
                ];
                let mut items: Vec<_> = fields
                    .into_iter()
                    .map(|(field, label, current, hint)| {
                        (
                            label.into(),
                            format!(
                                "{} · {hint}",
                                if current.is_empty() {
                                    "server default"
                                } else {
                                    &current
                                }
                            ),
                            "inference-field".into(),
                            json!({"profile":name,"field":field,"label":label,"current":current,"hint":hint}),
                        )
                    })
                    .collect();
                items.push(
                    (
                        "Thinking".into(),
                        format!(
                            "{} · sent as {} ({})",
                            settings.effective_thinking().label(),
                            settings.resolved_dialect(&profile).label(),
                            settings.resolved_dialect(&profile).fields()
                        ),
                        "inference-thinking".into(),
                        json!({"profile":name}),
                    ),
                );
                items.push(
                    (
                        "Server dialect for thinking".into(),
                        format!(
                            "{} · which request fields this server understands",
                            settings.dialect.label()
                        ),
                        "inference-dialect".into(),
                        json!({"profile":name}),
                    ),
                );
                items.push((
                    format!("Provider retries: {}", settings.retries),
                    "429, 5xx and dropped connections; each retry counts as a model call. 0 disables".into(),
                    "inference-field".into(),
                    json!({"profile":name,"field":"retries","label":"Provider retries","current":settings.retries.to_string(),"hint":"0–8 retries with capped backoff that honours Retry-After"}),
                ));
                items.push((
                    format!("Output guard: {}", settings.output_guard.label()),
                    format!(
                        "{} for this connection · discards leaked template tokens or mixed-script noise once and resends",
                        if settings.guard_active(&profile) { "active" } else { "inactive" }
                    ),
                    "inference-guard".into(),
                    json!({"profile":name}),
                ));
                items.push((
                    "Output parameter compatibility".into(),
                    format!("Current: {:?}; select the field required by this endpoint",settings.output_parameter),
                    "inference-parameter".into(),json!({"profile":name}),
                ));
                items.push((
                    "External llama.cpp extensions".into(),
                    "Explicit declaration for external thinking, top-k and min-p controls".into(),
                    "inference-extensions".into(),json!({"profile":name}),
                ));
                items.push((
                    "Inspect effective allocation".into(),
                    "Actual request overrides and accounting limits".into(),
                    "inference-inspect".into(),
                    json!({}),
                ));
                self.manager_menu(
                    "Model output and sampling",
                    &format!(
                        "{} · {} input reserve + {} total output · no checkpoint substitution",
                        profile.model,
                        profile.context_tokens - settings.output_tokens,
                        settings.output_tokens
                    ),
                    items,
                );
            }
            "inference-inspect" => {
                self.dialog = Some(Dialog::Notice {
                    title: "Effective model allocation".into(),
                    body: serde_json::to_string_pretty(&settings.accounting(&profile))?,
                    scroll: 0,
                })
            }
            "inference-field" => self.manager_input(
                &format!("Set {}", state["label"].as_str().unwrap_or("allocation")),
                state["hint"].as_str().unwrap_or(""),
                "inference-save",
                state.clone(),
                state["current"].as_str().unwrap_or(""),
            ),
            "inference-thinking" => {
                let dialect = settings.resolved_dialect(&profile);
                let mut choices: Vec<_> = crate::inference::Thinking::CHOICES
                    .into_iter()
                    .map(|choice| {
                        (
                            choice.label(),
                            match choice {
                                crate::inference::Thinking::Default => "Send no reasoning field; the server decides".to_string(),
                                crate::inference::Thinking::Off => "Fastest; use when the model spends its allowance thinking".into(),
                                crate::inference::Thinking::Low => "Short reasoning before acting".into(),
                                crate::inference::Thinking::Medium => "Balanced reasoning".into(),
                                _ => "Most reasoning; keeps the action headroom".into(),
                            },
                            "inference-save".into(),
                            json!({"profile":name,"field":"thinking","value":String::from(choice)}),
                        )
                    })
                    .collect();
                if dialect == crate::inference::Dialect::LlamaCpp {
                    choices.push((
                        "Token budget…".into(),
                        "Exact thinking tokens (llama.cpp only)".into(),
                        "inference-field".into(),
                        json!({"profile":name,"field":"thinking_budget","label":"Thinking token budget","current":"","hint":"Whole tokens; must leave the action headroom inside total output"}),
                    ));
                }
                self.manager_menu(
                    "Model thinking",
                    &format!(
                        "Sent to {} as {}. The model and provider stay the same. Applies to the next connection; Allowance → Apply saved allocation reconnects this task.",
                        dialect.label(),
                        dialect.fields()
                    ),
                    choices,
                );
            }
            "inference-guard" => self.manager_menu(
                "Hosted output guard",
                "Some hosted models sometimes stream garbage with leaked template tokens. The guard holds each response until it is complete, checks it, and discards a degenerate one once, recording a provider fault (tokens stay charged). Holding responses delays streaming text.",
                [
                    crate::inference::OutputGuard::Auto,
                    crate::inference::OutputGuard::On,
                    crate::inference::OutputGuard::Off,
                ]
                .into_iter()
                .map(|g| {
                    (
                        g.label().to_string(),
                        match g {
                            crate::inference::OutputGuard::Auto => "Remote servers are checked; this computer streams live",
                            crate::inference::OutputGuard::On => "Always hold and check responses",
                            crate::inference::OutputGuard::Off => "Always stream live; no check",
                        }
                        .to_string(),
                        "inference-save".into(),
                        json!({"profile":name,"field":"output_guard","value":format!("{g:?}").to_lowercase()}),
                    )
                })
                .collect(),
            ),
            "inference-dialect" => self.manager_menu(
                "Server dialect for thinking",
                "Pick the server family so the thinking choice uses fields it understands. Automatic uses llama.cpp for owned models, Ollama for Ollama connections and reasoning_effort otherwise.",
                crate::inference::Dialect::ALL
                    .into_iter()
                    .map(|d| {
                        (
                            d.label().to_string(),
                            d.fields().to_string(),
                            "inference-save".into(),
                            json!({"profile":name,"field":"dialect","value":d.saved_name()}),
                        )
                    })
                    .collect(),
            ),
            "inference-parameter"=>self.manager_menu("Output parameter compatibility","Choose the documented field for the selected endpoint. This does not change the model.",vec![("max_tokens".into(),"llama.cpp and most compatible servers".into(),"inference-save".into(),json!({"profile":name,"field":"output_parameter","value":"max_tokens"})),("max_completion_tokens".into(),"Endpoints requiring the newer OpenAI output field".into(),"inference-save".into(),json!({"profile":name,"field":"output_parameter","value":"max_completion_tokens"}))]),
            "inference-extensions"=>self.manager_menu("External llama.cpp controls","Owned llama.cpp supports these controls. For external endpoints, only declare support after checking that server's actual API.",vec![("Standard compatible API".into(),"Leave llama.cpp-only overrides unsupported".into(),"inference-save".into(),json!({"profile":name,"field":"llama_extensions","value":"false"})),("Server supports llama.cpp extensions".into(),"Allow explicit reasoning budget, top-k and min-p fields".into(),"inference-save".into(),json!({"profile":name,"field":"llama_extensions","value":"true"}))]),
            "inference-save" => {
                ensure!(
                    !self.busy && !self.connecting,
                    "Stop the current task before changing model allocation"
                );
                ensure!(
                    state["profile"].as_str() == Some(&name),
                    "Connection changed while this form was open; reopen its settings"
                );
                let value = state["value"].as_str().unwrap_or("").trim();
                let mut next = settings;
                match state["field"].as_str().unwrap_or("") {
                    "output_parameter"=>next.output_parameter=match value {"max_tokens"=>crate::inference::OutputParameter::MaxTokens,"max_completion_tokens"=>crate::inference::OutputParameter::MaxCompletionTokens,_=>anyhow::bail!("Choose a supported output parameter")},
                    "llama_extensions"=>next.llama_extensions=value.parse()?,
                    "thinking" => {
                        next.thinking = value.parse()?;
                        if next.thinking != crate::inference::Thinking::Default {
                            next.reasoning_tokens = None;
                        }
                    }
                    "retries" => next.retries = value.parse()?,
                    "output_guard" => {
                        next.output_guard = match value {
                            "auto" => crate::inference::OutputGuard::Auto,
                            "on" => crate::inference::OutputGuard::On,
                            "off" => crate::inference::OutputGuard::Off,
                            _ => anyhow::bail!("Choose auto, on or off"),
                        }
                    }
                    "thinking_budget" => {
                        next.thinking = crate::inference::Thinking::Budget(value.parse()?);
                        next.reasoning_tokens = None;
                    }
                    "dialect" => {
                        next.dialect = crate::inference::Dialect::ALL
                            .into_iter()
                            .find(|d| d.saved_name() == value)
                            .context("Choose a listed dialect")?
                    }
                    "output_tokens" => next.output_tokens = value.parse()?,
                    "action_headroom" => next.action_headroom = value.parse()?,
                    "total_generated_tokens" => next.total_generated_tokens=if value.is_empty(){None}else{Some(value.parse()?)},
                    "max_requests" => next.max_requests=if value.is_empty(){None}else{Some(value.parse()?)},
                    "reasoning_tokens" => {
                        next.reasoning_tokens = if value.is_empty() {
                            None
                        } else {
                            Some(value.parse()?)
                        }
                    }
                    "temperature" => {
                        next.temperature = if value.is_empty() {
                            None
                        } else {
                            Some(value.parse()?)
                        }
                    }
                    "top_p" => {
                        next.top_p = if value.is_empty() {
                            None
                        } else {
                            Some(value.parse()?)
                        }
                    }
                    "top_k" => {
                        next.top_k = if value.is_empty() {
                            None
                        } else {
                            Some(value.parse()?)
                        }
                    }
                    "min_p" => {
                        next.min_p = if value.is_empty() {
                            None
                        } else {
                            Some(value.parse()?)
                        }
                    }
                    _ => anyhow::bail!("Unknown model allocation"),
                }
                next.validate(&profile)?;
                let mut config = self.config.clone();
                config
                    .profiles
                    .get_mut(&name)
                    .context("Connection missing")?
                    .inference = Some(next);
                config.save(&self.root)?;
                self.config = config;
                self.workspace = None;
                self.connected = false;
                self.notify("Model allocation saved. For this saved task, open Allowance → Apply saved allocation and reconnect.");
            }
            _ => anyhow::bail!("Unknown inference action"),
        }
        Ok(())
    }
    /// A08: detect the GPU, explain whether a CUDA 12 runtime fits, and only
    /// install or select it on an explicit choice. CPU stays the default.
    fn manage_cuda(&mut self, action: &str, state: Value) -> Result<()> {
        match action {
            "cuda-runtime" => {
                self.launch_job("Checking for an NVIDIA GPU", move |_, _| async move {
                    let gpus = crate::runtime::detect_gpus().await;
                    let fit = crate::runtime::cuda12_fit(&gpus);
                    Ok(JobResult::Manager(
                        "cuda-runtime-report".into(),
                        json!({"gpus":gpus,"fit":fit.as_ref().ok(),"problem":fit.as_ref().err()}),
                    ))
                })?;
            }
            "cuda-runtime-report" => {
                let pinned = crate::runtime::CUDA12;
                let mut items = Vec::new();
                match (pinned, state["fit"].is_string()) {
                    (Some(pin), true) => items.push((
                        "Install the CUDA 12 runtime".into(),
                        format!(
                            "{} · {} · pinned SHA256; installs beside the CPU runtime",
                            pin.label,
                            models::human_bytes(pin.size)
                        ),
                        "cuda-install".into(),
                        json!({}),
                    )),
                    (None, _) => items.push((
                        "No CUDA 12 build is pinned in this version".into(),
                        "Build one from source below, or select an existing GPU llama-server"
                            .into(),
                        "cuda-build-help".into(),
                        json!({}),
                    )),
                    _ => {}
                }
                items.push((
                    "Build a Pascal-compatible runtime from source".into(),
                    "scripts/build-pascal-runtime.sh (CUDA 12 toolkit, sm_61)".into(),
                    "cuda-build-help".into(),
                    json!({}),
                ));
                items.push((
                    "Select an existing llama-server".into(),
                    "Choose a GPU build you already have".into(),
                    "cuda-select".into(),
                    json!({}),
                ));
                items.push((
                    "Keep CPU mode".into(),
                    "Nothing changes".into(),
                    "close".into(),
                    json!({}),
                ));
                let summary = state["fit"]
                    .as_str()
                    .or(state["problem"].as_str())
                    .unwrap_or("GPU status unknown")
                    .to_owned();
                self.manager_menu(
                    "GPU runtime (CUDA 12)",
                    &format!(
                        "{summary}\n\nCPU remains the default. Alt never switches runtimes or GPU layers by itself (GPU layers: {}).",
                        self.preferences.runtime.gpu_layers
                    ),
                    items,
                );
            }
            "cuda-install" => {
                self.install_dialog(crate::runtime::Component::CudaInference);
            }
            "cuda-select" => {
                self.open_browser(
                    super::app::BrowserKind::Runtime,
                    self.preferences.project.clone(),
                )?;
            }
            "cuda-build-help" => {
                self.dialog = Some(Dialog::Notice {
                    title: "Build a CUDA 12 runtime".into(),
                    body: "Pascal GPUs such as the GTX 1070 need a CUDA 12 build (CUDA 13 drops sm_61).\n\n1. Install the NVIDIA driver (525.60 or newer) and a CUDA 12.x toolkit.\n2. Run: scripts/build-pascal-runtime.sh ~/llama-cuda12\n3. In Alt: Settings → Runtime → Local model runtime executable → ~/llama-cuda12/build/bin/llama-server\n4. Set GPU layers (start with a partial offload), then Benchmark selected model.\n\nMaintainers can pin a verified build for automatic installation with scripts/pin_cuda_runtime.py.".into(),
                    scroll: 0,
                });
            }
            "cuda-use-offer" => {
                let path = state["path"].as_str().unwrap_or("").to_owned();
                self.manager_menu(
                    "CUDA 12 runtime installed",
                    &format!("Installed at {path}. It is not selected yet; the CPU runtime stays in use until you choose."),
                    vec![
                        ("Use the CUDA runtime".into(), "Applies to the next local model start; GPU layers are unchanged".into(), "cuda-use".into(), json!({"path":path})),
                        ("Keep the current runtime".into(), "You can select it later in Settings".into(), "close".into(), json!({})),
                    ],
                );
            }
            "cuda-use" => {
                ensure!(
                    !self.busy && !self.connecting,
                    "Stop the current task first"
                );
                let path =
                    std::path::PathBuf::from(state["path"].as_str().context("Runtime path")?);
                ensure!(
                    path.is_file(),
                    "The CUDA runtime is no longer at {}",
                    path.display()
                );
                self.preferences.runtime_path = Some(path);
                self.preferences.save(&self.root)?;
                self.workspace = None;
                self.connected = false;
                self.notify(format!(
                    "CUDA runtime selected. GPU layers stay at {}; raise them in Settings → Runtime → Model and runtime settings.",
                    self.preferences.runtime.gpu_layers
                ));
            }
            _ => anyhow::bail!("Unknown GPU runtime action"),
        }
        Ok(())
    }
    /// A05: run the bounded probe in the background, then offer its
    /// suggestions as labelled choices.
    fn manage_probe(&mut self, action: &str, state: Value) -> Result<()> {
        match action {
            "probe-run" => {
                ensure!(
                    !self.busy && !self.connecting,
                    "Stop the current task before probing"
                );
                let (_, profile) = self.current_profile().context("Choose a model first")?;
                let profile = profile.clone();
                let root = self.root.clone();
                let preferences = self.preferences.clone();
                // An owned runtime must not run twice on a small GPU.
                if profile.local_model.is_some() {
                    self.workspace = None;
                    self.connected = false;
                }
                self.launch_job(
                    "Probing the model (one short request)",
                    move |cancel, _| async move {
                        let report =
                            crate::probe::run(&root, &preferences, &profile, cancel).await?;
                        Ok(JobResult::Manager("probe-result".into(), report))
                    },
                )?;
            }
            "probe-result" => {
                let observed = &state["observed"];
                let mut items: Vec<(String, String, String, Value)> = state["suggestions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|s| {
                        (
                            s["label"].as_str().unwrap_or("").to_string(),
                            s["why"].as_str().unwrap_or("").to_string(),
                            "probe-apply".into(),
                            json!({"id":s["id"],"label":s["label"]}),
                        )
                    })
                    .collect();
                items.push((
                    "Inspect the probe report".into(),
                    "Server facts, observed reply and every suggestion".into(),
                    "probe-inspect".into(),
                    state.clone(),
                ));
                items.push((
                    "Keep current settings".into(),
                    "Nothing changes".into(),
                    "close".into(),
                    json!({}),
                ));
                let context = state["server"]["native_context"]
                    .as_u64()
                    .map(|n| format!("native context {n}"))
                    .unwrap_or_else(|| "native context not reported".into());
                self.manager_menu(
                    "Probe results",
                    &format!(
                        "Tool call: {} · thinking seen: {} · finish: {} · {context}. Choose a suggestion to apply it; nothing changes otherwise.",
                        if observed["tool_call"] == true { "yes" } else { "no" },
                        if observed["reasoning_seen"] == true { "yes" } else { "no" },
                        observed["finish_reason"].as_str().unwrap_or("unknown"),
                    ),
                    items,
                );
            }
            "probe-inspect" => {
                self.dialog = Some(Dialog::Notice {
                    title: "Model probe report".into(),
                    body: serde_json::to_string_pretty(&state)?,
                    scroll: 0,
                })
            }
            "probe-apply" => {
                ensure!(
                    !self.busy && !self.connecting,
                    "Stop the current task before changing settings"
                );
                let profile = self.current_profile().map(|(n, _)| n.to_owned());
                crate::probe::apply(
                    &self.root,
                    profile.as_deref(),
                    state["id"].as_str().context("Suggestion")?,
                )?;
                self.config = crate::config::Config::load(&self.root)?;
                self.preferences = crate::config::Preferences::load(&self.root)?;
                self.workspace = None;
                self.connected = false;
                self.notify(format!(
                    "{} applied to this connection. The model and provider are unchanged; it takes effect on the next connection.",
                    state["label"].as_str().unwrap_or("Suggestion")
                ));
            }
            _ => anyhow::bail!("Unknown probe action"),
        }
        Ok(())
    }
    /// A02: labelled request and runtime parameters with a raw JSON view.
    fn manage_params(&mut self, action: &str, state: Value) -> Result<()> {
        let profile = self.current_profile().map(|(name, _)| name.to_owned());
        match action {
            "params-menu" => {
                let report = crate::params::show(&self.root, profile.as_deref())?;
                let mut items = vec![(
                    "Show raw JSON".into(),
                    "Every value, the exact request fields and the llama-server argv".into(),
                    "params-raw".into(),
                    json!({}),
                )];
                for row in report["parameters"].as_array().into_iter().flatten() {
                    let scope = if row["scope"] == "request" {
                        "request"
                    } else {
                        "own runtime"
                    };
                    items.push((
                        format!(
                            "{}: {}",
                            row["label"].as_str().unwrap_or(""),
                            crate::params::display(&row["value"])
                        ),
                        format!("{scope} · {}", row["hint"].as_str().unwrap_or("")),
                        "params-field".into(),
                        json!({"key":row["key"],"label":row["label"],"hint":row["hint"],"current":crate::params::display(&row["value"])}),
                    ));
                }
                self.manager_menu(
                    "Advanced parameters",
                    &format!(
                        "Request parameters belong to {}; runtime parameters apply when Alt starts its own llama-server. Unset values send nothing. Changes apply on the next connection.",
                        profile.as_deref().unwrap_or("the selected connection")
                    ),
                    items,
                );
            }
            "params-raw" => {
                let report = crate::params::show(&self.root, profile.as_deref())?;
                self.dialog = Some(Dialog::Notice {
                    title: "Advanced parameters (raw JSON)".into(),
                    body: serde_json::to_string_pretty(&report)?,
                    scroll: 0,
                });
            }
            "params-field" => {
                let current = state["current"].as_str().unwrap_or("default");
                self.manager_input(
                    &format!("Set {}", state["label"].as_str().unwrap_or("parameter")),
                    &format!(
                        "{} Leave blank to return to the default.",
                        state["hint"].as_str().unwrap_or("")
                    ),
                    "params-save",
                    state.clone(),
                    if current == "default" { "" } else { current },
                );
            }
            "params-save" => {
                ensure!(
                    !self.busy && !self.connecting,
                    "Stop the current task before changing parameters"
                );
                let key = state["key"].as_str().context("Parameter")?;
                let value = state["value"].as_str().unwrap_or("").trim();
                crate::params::change(
                    &self.root,
                    profile.as_deref(),
                    key,
                    (!value.is_empty()).then_some(value),
                )?;
                self.config = crate::config::Config::load(&self.root)?;
                self.preferences = crate::config::Preferences::load(&self.root)?;
                self.workspace = None;
                self.connected = false;
                self.notify(format!(
                    "{} saved. It applies to the next connection; the model and provider are unchanged.",
                    state["label"].as_str().unwrap_or("Parameter")
                ));
                self.manager_action("params-menu", json!({}))?;
            }
            _ => anyhow::bail!("Unknown parameter action"),
        }
        Ok(())
    }
    /// Labelled recovery after a reasoning-only cutoff. Nothing is resent
    /// automatically and spent tokens stay charged.
    pub(super) fn cutoff_recovery(&mut self) -> Result<()> {
        let status = self.inference_status.clone();
        let allowance = status
            .as_ref()
            .map(|s| s.output_allowance.to_string())
            .unwrap_or_else(|| "the selected".into());
        self.manager_menu(
            "The model spent its whole answer allowance thinking",
            &format!(
                "The last response used all {allowance} output tokens on reasoning and returned no answer or tool call. Those tokens stay charged. Nothing is resent automatically: choose a recovery, then press Enter to resend your message."
            ),
            vec![
                (
                    "Resend with thinking off".into(),
                    "This connection only; your last message goes back in the composer".into(),
                    "inference-cutoff-apply".into(),
                    json!({"thinking":"off"}),
                ),
                (
                    "Resend with low thinking".into(),
                    "Keeps short reasoning; this connection only".into(),
                    "inference-cutoff-apply".into(),
                    json!({"thinking":"low"}),
                ),
                (
                    "Raise the output allowance…".into(),
                    "Saved setting; reconnect with Allowance → Apply saved allocation".into(),
                    "inference-settings".into(),
                    json!({}),
                ),
                (
                    "Keep current settings".into(),
                    "Close; you can open this again from the palette".into(),
                    "close".into(),
                    json!({}),
                ),
            ],
        );
        Ok(())
    }
    fn apply_cutoff_thinking(&mut self, choice: crate::inference::Thinking) -> Result<()> {
        ensure!(
            self.connected && !self.busy && !self.connecting,
            "Reconnect and wait for the task to stop before changing thinking for this connection"
        );
        self.workspace
            .as_ref()
            .context("Connection closed")?
            .send(crate::workspace::Command::SetThinking(choice))?;
        // The one that got no answer comes first, above a message that waited.
        if let Some(last) = self.messages.iter().rev().find(|m| m.role == "You")
            && !self.composer.text.contains(last.text.trim())
        {
            let last = last.text.clone();
            self.give_back(last);
        }
        self.set_page(super::app::Page::Chat);
        self.notify(format!(
            "Thinking {} for this connection. Review your message and press Enter to resend it.",
            choice.label().to_lowercase()
        ));
        Ok(())
    }
    fn manage_live_allowance(&mut self, action: &str, mut state: Value) -> Result<()> {
        ensure!(
            self.session.is_some() && !self.busy && !self.connecting,
            "Wait for the task to stop before reviewing its saved allocation"
        );
        let status = self
            .inference_status
            .clone()
            .context("Waiting for the active connection's allowance report")?;
        if action != "inference-live" && action != "inference-live-inspect" {
            ensure!(
                state["connection"].as_str() == Some(&status.connection_id),
                "The connection changed. Reopen Allowance to review its current costs"
            );
        }
        match action {
            "inference-live" => self.manager_menu("Current connection allowance", "Costs are shared across messages on this connection. Adding allowance does not refund spent tokens, send a request, change your model or reset your task. Reconnecting starts a separately recorded connection.", vec![
                ("Inspect current allowance".into(),"Observed input, reserved output and remaining calls/tokens".into(),"inference-live-inspect".into(),json!({})),
                ("Add a finite allowance".into(),"Choose extra calls and tokens, then confirm".into(),"inference-live-requests".into(),json!({"connection":status.connection_id})),
                ("Change output or context settings".into(),"For an input-reserve error; save settings and reconnect".into(),"inference-settings".into(),json!({})),
                ("Apply saved allocation and reconnect".into(),"Keep this task and model; review new context/output settings".into(),"inference-live-reconnect-review".into(),json!({"connection":status.connection_id})),
            ]),
            "inference-live-inspect" => {
                let limit = |value: Option<u32>| value.map(|v| v.to_string()).unwrap_or_else(|| "No shared limit".into());
                let prompt = status.input_tokens.map(|v| format!("{v} tokens")).unwrap_or_else(|| "Unknown; the selected server has not supplied a count".into());
                let thinking = status.reasoning_allowance.map(|v| format!("{v} tokens inside the output allowance")).unwrap_or_else(|| "Selected server default".into());
                let body = format!("Stage: {}\nModel calls issued: {}\nModel calls remaining: {}\nGenerated tokens remaining: {}\n\nMeasured prompt: {}\nInput reserve: {} tokens\nOutput allowance for the last call: {} tokens\nThinking allowance: {}\nConfigured action headroom: {} tokens\n\nRemaining tokens exclude in-flight reservations. External input counts stay unknown unless measured. Waiting for output includes the server queue and prompt processing; it does not measure reasoning.\n\nFor an input-reserve error, reduce Total output tokens or choose a larger measured native context in Connections. Save settings, then use Allowance → Apply saved allocation and reconnect. The original request remains saved.", status.stage.label(), status.requests_issued, limit(status.remaining_requests), limit(status.remaining_generated_tokens), prompt, status.input_allowance, status.output_allowance, thinking, status.action_headroom);
                let body = format!("{body}\n\nProvider retries on this connection: {} · provider faults discarded: {}", status.provider_retries, status.provider_faults);
                let requested = self.session.as_ref().map(|s| s.profile.context_tokens);
                let body = match (status.ollama_context, requested) {
                    (Some(loaded), Some(requested)) if loaded != requested as u64 => format!("{body}\n\nOllama loaded this model with {loaded} context tokens (read from /api/ps), not the {requested} requested. This Ollama version ignores options.num_ctx on its OpenAI-compatible API: create a tag with PARAMETER num_ctx {requested}, or set OLLAMA_CONTEXT_LENGTH on the server."),
                    (Some(loaded), _) => format!("{body}\n\nOllama loaded context (from /api/ps): {loaded} tokens."),
                    _ => body,
                };
                self.dialog = Some(Dialog::Notice { title: "Observed inference allowance".into(), body, scroll: 0 });
            },
            "inference-live-requests" => {
                ensure!(self.connected,"Reconnect before adding allowance to an active connection");
                ensure!(status.remaining_requests.is_some() && status.remaining_generated_tokens.is_some(),"Configure both shared limits in Model effort first; this connection has no finite allowance to extend");
                self.manager_input("Extra model calls","Positive calls to add to this connection. Nothing runs until you send another message.","inference-live-tokens",state,"12");
            },
            "inference-live-tokens" => {
                let requests: u32=state["value"].as_str().unwrap_or("").trim().parse()?;
                ensure!(requests>0,"Choose a positive number of extra calls");
                state["requests"]=json!(requests);
                self.manager_input("Extra generated tokens","Positive total output allowance to add, shared across the extra calls. Thinking uses the same total.","inference-live-confirm",state,"8192");
            },
            "inference-live-confirm" => {
                let tokens: u32=state["value"].as_str().unwrap_or("").trim().parse()?;
                ensure!(tokens>0,"Choose a positive token allowance");
                let requests=state["requests"].as_u64().context("Missing extra calls")?;
                state["tokens"]=json!(tokens);
                self.manager_confirm("Add this connection allowance?",format!("Add {requests} model calls and {tokens} generated tokens.\n\nSpent costs stay charged. The selected model, source files and saved task remain the same. No model request runs automatically. This addition is saved in the request evidence and conversation."),"inference-live-add",state);
            },
            "inference-live-add" => {
                ensure!(self.connected,"The connection closed. Reconnect before adding allowance");
                let requests=u32::try_from(state["requests"].as_u64().context("Extra calls")?)?;
                let tokens=u32::try_from(state["tokens"].as_u64().context("Extra tokens")?)?;
                self.workspace.as_ref().context("Connection closed")?.send(crate::workspace::Command::AddAllowance{requests,tokens})?;
                self.notify("Adding the confirmed allowance; no model request has been sent.");
            },
            "inference-live-reconnect-review" => {
                let session=self.session.as_ref().context("No saved conversation")?;
                let configured=self.config.profiles.get(&session.profile_name).context("The saved connection is missing from Connections")?;
                let mut identity=configured.clone();
                identity.context_tokens=session.profile.context_tokens;
                identity.max_turns=session.profile.max_turns;
                identity.inference=session.profile.inference.clone();
                if identity.local_model.is_some() {identity.endpoint=session.profile.endpoint.clone();}
                ensure!(serde_json::to_value(&identity)?==serde_json::to_value(&session.profile)?,"That configured connection now selects a different model or endpoint. Restore the original selection before applying allocation to this task");
                let mut next=session.profile.clone();
                next.context_tokens=configured.context_tokens;
                next.max_turns=configured.max_turns;
                next.inference=configured.inference.clone();
                next.validate()?;
                state["allocation"]=serde_json::to_value(&next)?;
                self.manager_confirm("Reconnect with this allocation?",format!("Model: {}\nContext: {} → {} tokens\nOutput: {} → {} tokens\n\nKeep the original task, model and provider. This starts a new recorded connection allowance; earlier spent costs remain in evidence. Owned runtimes reload at the selected context. External servers must support that native window. No prompt is sent automatically.",next.model,session.profile.context_tokens,next.context_tokens,session.profile.effective_inference().output_tokens,next.effective_inference().output_tokens),"inference-live-reconnect",state);
            },
            "inference-live-reconnect" => {
                let id=self.session.as_ref().context("No saved conversation")?.id.clone();
                let profile=serde_json::from_value(state["allocation"].clone())?;
                let root=self.root.clone();
                self.launch_io("Saving reviewed allocation",move||Ok(JobResult::Resume(crate::store::Store::open(&root)?.update_allocation(&id,profile)?)))?;
            },
            _=>anyhow::bail!("Unknown live allowance action"),
        }
        Ok(())
    }
    fn manage_runtime(&mut self, action: &str, state: Value) -> Result<()> {
        let value = state["value"].as_str().unwrap_or("").to_owned();
        match action {
            "runtime-settings" => {
                let settings = &self.preferences.runtime;
                self.manager_menu("Model and runtime settings",&format!("GPU layers {} · threads {} (0 auto) · batch {} · K/V {} / {}",settings.gpu_layers,settings.threads,settings.batch,settings.cache_k,settings.cache_v),vec![("Reviewed instructions".into(),"Inspect, activate or roll back offline improvements".into(),"instructions-menu".into(),json!({})),("Explore verified candidates".into(),"Quick / Careful / Thorough under one shared allowance".into(),"candidates-start".into(),json!({})),("Test native model tools".into(),"Stream a real call and consume its host result".into(),"native-probe".into(),json!({})),("Task skills".into(),"Select a short procedure with executable helpers".into(),"skills-settings".into(),json!({})),("Task workflow".into(),"Model plan or host inspect/patch/check/recover".into(),"workflow-settings".into(),json!({})),("Model output and sampling".into(),"Set explicit output, thinking headroom and sampling".into(),"inference-settings".into(),json!({})),("GPU layers".into(),"0 CPU; -1 all layers. Requires compatible runtime/GPU.".into(),"runtime-field".into(),json!({"field":"gpu_layers","current":settings.gpu_layers.to_string()})),("CPU threads".into(),"0 uses automatic conservative choice.".into(),"runtime-field".into(),json!({"field":"threads","current":settings.threads.to_string()})),("Batch size".into(),"Lower reduces working memory; 128 is the default.".into(),"runtime-field".into(),json!({"field":"batch","current":settings.batch.to_string()})),("K cache".into(),"f16, q8_0 or q4_0; test exact runtime support.".into(),"runtime-field".into(),json!({"field":"cache_k","current":settings.cache_k})),("V cache".into(),"Quantization requires compatible flash attention.".into(),"runtime-field".into(),json!({"field":"cache_v","current":settings.cache_v})),("Flash attention".into(),"true or false; hardware support varies.".into(),"runtime-field".into(),json!({"field":"flash_attention","current":settings.flash_attention.to_string()})),("Reasoning mode".into(),format!("Current: {}. Only applies to templates with enable_thinking.",settings.thinking.map(|v|if v{"on"}else{"off"}).unwrap_or("model default")),"runtime-thinking".into(),json!({}))]);
            }
            "runtime-thinking" => self.manager_menu("Choose the model's reasoning mode","Only templates that use enable_thinking honor this setting. Off may reduce long reasoning output; compare independent task results before relying on it.",vec![("Model default".into(),"No override".into(),"runtime-thinking-save".into(),json!({"thinking":null})),("Reasoning on".into(),"May use more output tokens and time".into(),"runtime-thinking-save".into(),json!({"thinking":true})),("Reasoning off".into(),"Test task accuracy with shorter reasoning output".into(),"runtime-thinking-save".into(),json!({"thinking":false}))]),
            "runtime-thinking-save" => {
                ensure!(!self.busy&&!self.connecting,"Stop the current task first");
                self.preferences.runtime.thinking=state["thinking"].as_bool();self.preferences.save(&self.root)?;
                self.workspace=None;self.connected=false;self.notify("Reasoning choice saved for the next managed runtime. The selected model and access mode are unchanged.");
            }
            "runtime-field" => {
                let field = state["field"].as_str().context("Setting")?.to_owned();
                let initial = state["current"].as_str().unwrap_or("").to_owned();
                self.manager_input(
                    &format!("Set {field}"),
                    "Applies the next time the managed runtime starts; no model substitution.",
                    "runtime-save",
                    state,
                    &initial,
                );
            }
            "runtime-save" => {
                let mut s = self.preferences.runtime.clone();
                match state["field"].as_str().unwrap_or("") {
                    "gpu_layers" => s.gpu_layers = value.parse()?,
                    "threads" => s.threads = value.parse()?,
                    "batch" => s.batch = value.parse()?,
                    "cache_k" => s.cache_k = value,
                    "cache_v" => s.cache_v = value,
                    "flash_attention" => s.flash_attention = value.parse()?,
                    _ => anyhow::bail!("Unknown runtime setting"),
                };
                s.validate()?;
                self.preferences.runtime = s;
                self.preferences.save(&self.root)?;
                self.notify(
                    "Runtime settings saved. Restart the conversation connection to apply them.",
                );
            }
            "benchmark-preview" => {
                let (_, p) = self.current_profile().context("Select a model first")?;
                ensure!(
                    p.uncensored,
                    "Select and mark an uncensored/abliterated model before a live benchmark"
                );
                self.manager_confirm("Benchmark this exact model?",format!("{} · {} tokens\nLoads the managed model if selected and runs three short generation trials. Results describe this computer and do not establish coding-task accuracy.",p.model,p.context_tokens),"benchmark-run",json!({}));
            }
            "benchmark-run" => {
                let root = self.root.clone();
                let preferences = self.preferences.clone();
                let (_, p) = self.current_profile().context("Select a model")?;
                let profile = p.clone();
                self.launch_job("Measuring model performance", move |cancel, _| async move {
                    let result =
                        crate::benchmark::run(&root, &preferences, &profile, cancel).await?;
                    Ok(JobResult::Notice(
                        "Measured model report".into(),
                        serde_json::to_string_pretty(&result)?,
                    ))
                })?;
            }
            _ => anyhow::bail!("Unknown management action {action}"),
        }
        Ok(())
    }
    fn manage_storage(&mut self, action: &str, mut state: Value) -> Result<()> {
        let value = state["value"].as_str().unwrap_or("").to_owned();
        match action {
"manage-storage"=>self.manager_menu("Storage and recovery","Backups include Alt state, without keys and pasted pictures; project files and model weights stay where they are.",vec![("Storage usage".into(),"Inspect disk use by category".into(),"storage-usage".into(),json!({})),("Create state backup".into(),"Consistent conversation and checkpoint archive".into(),"backup".into(),json!({})),("Restore state backup".into(),"Choose a new data folder; existing state stays intact".into(),"restore".into(),json!({})),("Review diagnostics".into(),"Credentials, prompts, logs and project paths omitted".into(),"diagnostics".into(),json!({})),("Archive old conversations".into(),"Only user-archived conversations; compressed recovery copy before removal".into(),"history-days".into(),json!({})),("Restore a retained conversation".into(),"Choose a .jsonl.gz recovery archive".into(),"history-restore".into(),json!({})),("Clean old reports and finished jobs".into(),"Preview first; conversations and checkpoints are preserved".into(),"retention".into(),json!({}))]),
"storage-usage"|"diagnostics"=>{let root=self.root.clone();let diagnostics=action=="diagnostics";self.launch_job("Preparing storage report",move|_,_|async move {let result=tokio::task::spawn_blocking(move||if diagnostics{storage::diagnostics(&root)}else{storage::usage(&root)}).await??;Ok(JobResult::Manager("storage-report".into(),json!({"report":result,"diagnostics":diagnostics})))})?;},
"storage-report"=>{if state["diagnostics"]==true {self.manager_confirm("Save this redacted diagnostics report?",serde_json::to_string_pretty(&state["report"])?,"save-diagnostics",state);}else{self.dialog=Some(Dialog::Notice{title:"Storage usage in bytes".into(),body:serde_json::to_string_pretty(&state["report"])?,scroll:0});}},
"save-diagnostics"=>{let path=self.root.join("exports").join(format!("diagnostics-{}.json",uuid::Uuid::new_v4()));crate::config::atomic_write(&path,&serde_json::to_vec_pretty(&state["report"])?)?;self.notify(format!("Saved {}",path.display()));},
"backup"=>self.manager_input("Save a state backup","Enter an archive path outside Alt's data folder. Existing files are never overwritten.","backup-run",json!({}),""),
"backup-run"=>{let root=self.root.clone();let to=std::path::PathBuf::from(value);self.launch_job("Backing up saved state",move|_,_|async move{let r=tokio::task::spawn_blocking(move||storage::backup(&root,&to)).await??;Ok(JobResult::Notice("Backup saved".into(),serde_json::to_string_pretty(&r)?))})?;},
"restore"=>self.manager_input("Choose a backup archive","Enter its full file path.","restore-destination",json!({}),""),
"restore-destination"=>self.manager_input("Choose a new data folder","Restore requires a new or empty folder. Project files and weights are not changed.","restore-preview",json!({"archive":value}),""),
"restore-preview"=>{state["destination"]=json!(value);self.manager_confirm("Restore this backup into a new folder?",format!("Archive: {}\nDestination: {}\nAfter restore, launch Alt with --data-dir pointing to the new folder.",state["archive"],state["destination"]),"restore-run",state);},
"restore-run"=>{let from=std::path::PathBuf::from(state["archive"].as_str().context("Archive")?);let to=std::path::PathBuf::from(state["destination"].as_str().context("Destination")?);self.launch_job("Restoring state",move|_,_|async move{let r=tokio::task::spawn_blocking(move||storage::restore(&from,&to)).await??;Ok(JobResult::Notice("State restored".into(),serde_json::to_string_pretty(&r)?))})?;},
"history-days"=>self.manager_input("Keep how many days of archived conversations?","Unarchived conversations are always preserved. Preview before removing older archived history.","history-preview",json!({}),"30"),
"history-preview"=>{let days:u64=value.parse()?;let root=self.root.clone();self.launch_io("Previewing conversation retention",move || {let report=crate::store::Store::open(&root)?.retain_archived(&root,days,false)?;Ok(JobResult::Manager("history-preview-result".into(),json!({"days":days,"report":report})))})?;},
"history-preview-result"=>self.manager_confirm("Move these conversations into recovery archives?",serde_json::to_string_pretty(&state["report"])?,"history-run",state),
"history-run"=>{ensure!(!self.busy&&!self.connecting,"Stop the active task before retaining conversation history");let root=self.root.clone();let days=state["days"].as_u64().context("Days")?;self.launch_job("Archiving old conversations",move|_,_|async move {let result=tokio::task::spawn_blocking(move||crate::store::Store::open(&root)?.retain_archived(&root,days,true)).await??;Ok(JobResult::Notice("Conversations retained in recovery archives".into(),serde_json::to_string_pretty(&result)?))})?;},
"history-restore"=>self.manager_input("Conversation archive path","A .jsonl.gz file from history-archives; existing conversations are never overwritten.","history-restore-run",json!({}),""),
"history-restore-run"=>{let root=self.root.clone();self.launch_io("Restoring archived conversation",move || {let id=crate::store::Store::open(&root)?.restore_history(std::path::Path::new(&value))?;Ok(JobResult::Saved(format!("Conversation {id} restored under archived conversations.")))})?;self.pending_sessions=true;},
"retention"=>self.manager_input("Keep how many days of reports?","Preview removes only old exports, evaluation reports, pasted pictures and finished jobs; never checkpoints or conversations.","retention-preview",json!({}),"30"),
"retention-preview"=>{let days:u64=value.parse().context("Enter a whole number of days")?;let root=self.root.clone();self.launch_io("Previewing report retention",move || Ok(JobResult::Manager("retention-preview-result".into(),json!({"days":days,"report":storage::retain(&root,days,false)?}))))?;},
"retention-preview-result"=>self.manager_confirm("Delete the listed old reports?",serde_json::to_string_pretty(&state["report"])?,"retention-run",state),
"retention-run"=>{let root=self.root.clone();self.launch_io("Removing selected old reports",move || {storage::retain(&root,state["days"].as_u64().context("Days")?,true)?;Ok(JobResult::Saved("Old reports removed. Conversation databases, checkpoints and model files preserved.".into()))})?;},
            _=>anyhow::bail!("Unknown management action {action}"),
        }
        Ok(())
    }
    fn manage_models(&mut self, action: &str, state: Value) -> Result<()> {
        let value = state["value"].as_str().unwrap_or("").to_owned();
        match action {
"manage-models"=>{let mut items=vec![("Move managed model cache".into(),"Copy, verify and switch paths; keep originals until reviewed".into(),"cache-destination".into(),json!({})),("Private or gated Hub models".into(),"Use HF_TOKEN in Alt's environment; accept publisher access terms on the Hub".into(),"hub-auth-help".into(),json!({}))];for m in models::library(&self.root)?{items.push((format!("Remove {}",m.name),if m.source.is_some(){"Managed download; review weight deletion"}else{"Imported file; original always preserved"}.into(),"model-remove-preview".into(),json!({"id":m.id})));}self.manager_menu("Model files and cache",&format!("Active cache: {}",models::cache_root(&self.root)?.display()),items);},
"hub-auth-help"=>self.dialog=Some(Dialog::Notice{title:"Private Hub access".into(),body:"Alt reads HF_TOKEN from its environment and sends it only to https://huggingface.co. It does not store the token in profiles or diagnostic reports. For a gated repository, first accept its publisher's terms on the Hub. Open Models → Repository and enter publisher/model-name. An authenticated request still requires repository access.\n\nOn Linux, launch from a shell with HF_TOKEN already exported or configure it in your session's secret manager. Never paste a token into the repository name.".into(),scroll:0}),
"cache-destination"=>self.manager_input("Choose a model cache folder","Verified managed files are copied here. Imports and old copies are preserved.","cache-run",json!({}),""),
"cache-run"=>{let root=self.root.clone();self.launch_job("Relocating model cache",move|cancel,_|async move{let r=models::relocate(&root,std::path::Path::new(&value),cancel).await?;Ok(JobResult::Notice("Cache relocated; old copies retained".into(),serde_json::to_string_pretty(&r)?))})?;},
"model-remove-preview"=>{let m=models::artifact(&self.root,state["id"].as_str().context("Model ID")?)?;self.manager_confirm("Remove this model from the library?",format!("{}\n{}\nConnections using this model must be changed or removed first.",m.name,if m.source.is_some(){"Its managed downloaded weights will be deleted."}else{"Its imported original file will remain unchanged."}),"model-remove",state);},
"model-remove"=>{models::remove(&self.root,state["id"].as_str().context("Model ID")?,true)?;self.artifacts=models::library(&self.root)?;self.notify("Model removed; imported originals preserved.");},
            _=>anyhow::bail!("Unknown management action {action}"),
        }
        Ok(())
    }
    fn manage_extensions(&mut self, action: &str, mut state: Value) -> Result<()> {
        let value = state["value"].as_str().unwrap_or("").to_owned();
        match action {
"extensions"=>{let mut items=vec![("Add a tool…".into(),"A browser, documentation, web pages, GitHub or any MCP server".into(),"extension-pick".into(),json!({}))];for c in extensions::list(&self.root)?{items.push((c.name.clone(),format!("{} · {} selected tools",if c.enabled{"enabled"}else{"disabled"},c.selected_tools.len()),"extension-menu".into(),json!({"name":c.name})));}self.manager_menu("Tools for every source","Connect a tool once; subscriptions, API models and local models all get what you tick. Only with Full access: these programs run with your permissions.",items);},
"extension-pick"=>{let have:Vec<String>=extensions::list(&self.root)?.into_iter().map(|c|c.name).collect();let mut items:Vec<_>=extensions::KNOWN.iter().filter(|k|!have.iter().any(|n|n==k.name)).map(|k|(k.label.to_owned(),k.about.to_owned(),"extension-known".to_owned(),json!({"name":k.name}))).collect();items.push(("Something else".into(),"Any MCP server: a command or an address from its publisher".into(),"extension-new".into(),json!({})));self.manager_menu("Which tool?","Nothing starts until you check it.",items);},
"extension-known"=>{let name=state["name"].as_str().context("Tool")?;let known=extensions::KNOWN.iter().find(|k|k.name==name).context("Tool")?;extensions::save(&self.root,&known.connection())?;self.manager_action("extension-menu",json!({"name":name}))?;},
"extension-new"=>self.manager_input("Name this tool connection","Use letters, digits, underscores or hyphens.","extension-transport",json!({}),""),
"extension-transport"=>{state=json!({"name":value});self.manager_menu("How does this server connect?","Use the command or URL documented by the server publisher.",vec![("Local command (stdio)".into(),"Starts an installed server process".into(),"extension-command".into(),state.clone()),("Remote Streamable HTTP".into(),"Connects to an HTTP(S) MCP endpoint".into(),"extension-url".into(),state)]);},
"extension-command"=>self.manager_input("Server launch command","The command runs with your normal environment and host permissions. Use environment references for credentials.","extension-save-stdio",state,""),
"extension-url"=>self.manager_input("MCP server URL","HTTP or HTTPS without query credentials. Next choose an optional bearer-token environment variable.","extension-auth",state,""),
"extension-auth"=>{state["url"]=json!(value);self.manager_input("Authentication variable (optional)","Enter a variable name, such as MY_MCP_TOKEN, not the token. Leave blank for no authentication.","extension-save-http",state,"");},
"extension-save-http"|"extension-save-stdio"=>{let name=state["name"].as_str().context("Name")?.to_owned();let transport=if action=="extension-save-http"{extensions::Transport::Http{url:state["url"].as_str().context("URL")?.into(),auth_env:(!value.trim().is_empty()).then(||value.trim().into())}}else{ensure!(!value.trim().is_empty(),"Enter a server command");extensions::Transport::Stdio{command:"/bin/bash".into(),args:vec!["-c".into(),value],env_names:vec![]}};extensions::save(&self.root,&extensions::Connection{name:name.clone(),transport,enabled:false,selected_tools:vec![]})?;self.manager_action("extension-menu",json!({"name":name}))?;},
"extension-menu"=>{let name=state["name"].as_str().context("Connection")?.to_owned();self.manager_menu(&name,"Check the server, then choose a small set of tools.",vec![("Check connection and choose tools".into(),"Starts the server; discovers its capabilities".into(),"extension-probe".into(),state.clone()),("Disable tools".into(),"Preserve configuration for later".into(),"extension-disable".into(),state.clone()),("Remove connection".into(),"Remove saved configuration".into(),"extension-remove".into(),state)]);},
"extension-probe"=>{extensions::require_full_access(self.preferences.access_policy)?;let root=self.root.clone();let name=state["name"].as_str().context("Connection")?.to_owned();self.launch_job("Checking external server",move|cancel,_|async move{tokio::select!{r=extensions::probe(&root,&name)=>{r?;},_=models::cancelled(&cancel)=>anyhow::bail!("Connection check cancelled")};Ok(JobResult::Manager("extension-tools".into(),json!({"name":name})))})?;},
"extension-tools"=>{let name=state["name"].as_str().context("Connection")?;let c=extensions::load(&self.root,name)?;let inventory:Value=serde_json::from_slice(&std::fs::read(self.root.join("extensions/cache").join(format!("{name}.json")))?)?;let mut items:Vec<_>=inventory["tools"].as_array().context("Tool inventory")?.iter().map(|t|{let tool=t["name"].as_str().unwrap_or("");(format!("{} {tool}",if c.selected_tools.iter().any(|s|s==tool){"[selected]"}else{"[ ]"}),t["description"].as_str().unwrap_or("").into(),"extension-toggle".into(),json!({"name":name,"tool":tool}))}).collect();let usual=extensions::usual(name,&inventory);if c.selected_tools.is_empty()&&!usual.is_empty(){items.insert(0,(format!("Tick the usual ones ({})",usual.len()),"You can change each one afterwards".into(),"extension-usual".into(),json!({"name":name,"tools":usual})));}self.manager_menu("Choose tools to expose","Select to toggle. Esc finishes. Changes apply to the next conversation connection.",items);},
"extension-toggle"=>{ensure!(!self.busy&&!self.connecting,"Stop the active model before changing external tools");let name=state["name"].as_str().context("Name")?;let tool=state["tool"].as_str().context("Tool")?;let mut c=extensions::load(&self.root,name)?;if c.selected_tools.iter().any(|s|s==tool){c.selected_tools.retain(|s|s!=tool);}else{c.selected_tools.push(tool.into());}extensions::select(&self.root,name,c.selected_tools)?;self.workspace=None;self.connected=false;self.manager_action("extension-tools",state)?;},
"extension-usual"=>{ensure!(!self.busy&&!self.connecting,"Stop the active model before changing external tools");let name=state["name"].as_str().context("Name")?;extensions::select(&self.root,name,serde_json::from_value(state["tools"].clone())?)?;self.workspace=None;self.connected=false;self.manager_action("extension-tools",json!({"name":name}))?;},
"extension-disable"|"extension-remove"=>{ensure!(!self.busy&&!self.connecting,"Stop the active model before changing external tools");let name=state["name"].as_str().context("Name")?;if action=="extension-remove"{extensions::remove(&self.root,name)?;}else{let mut c=extensions::load(&self.root,name)?;c.enabled=false;extensions::save(&self.root,&c)?;}self.workspace=None;self.connected=false;self.manager_action("extensions",json!({}))?;},
            _=>anyhow::bail!("Unknown management action {action}"),
        }
        Ok(())
    }
    fn manage_workflows(&mut self, action: &str, mut state: Value) -> Result<()> {
        let value = state["value"].as_str().unwrap_or("").to_owned();
        match action {
"manage-tools"=>self.manager_menu("Tools and workflows","Choose only the tools you need. External tools execute with Full access.",vec![("Bundled skills on/off".into(),"Switch whole skills off; the model is never offered a disabled one".into(),"skills-manager".into(),json!({})),("Project workflows".into(),"Build, Git, HTTP, browser and security checks".into(),"packs".into(),json!({})),("Tools for every source (MCP)".into(),"A browser, documentation, GitHub or any MCP server, for whichever source you use".into(),"extensions".into(),json!({})),("Findings and evidence".into(),"Review and export actual workflow results".into(),"findings".into(),json!({})),("Language-server references or rename".into(),"Optional installed language server; preview checkpoints before applying".into(),"language-start".into(),json!({}))]),
"packs"=>self.manager_menu("Project workflows","Optional scanners and browsers must be installed. Every attempt saves evidence.",packs::catalog().into_iter().map(|p|(p.id.clone(),format!("{} · needs {}",p.description,p.prerequisite),"pack-configure".into(),json!({"pack":p.id,"input":{}}))).collect()),
"pack-configure"=>{match state["pack"].as_str().context("Pack")? {
    "build"=>self.manager_menu("Choose your project's language","Runs its existing test runner. A zero-test result is incomplete when the runner exposes a count.",["rust","python","javascript"].into_iter().map(|language|(language.into(),"Use installed project dependencies".into(),"pack-preview".into(),json!({"pack":"build","input":{"language":language}}))).collect()),
    "git"=>self.manager_menu("Git project actions","Inspect existing changes before staging or committing. Selected paths only.",["status","diff","branch","stage","commit"].into_iter().map(|action|(action.into(),"Uses this project's repository".into(),"git-configure".into(),json!({"pack":"git","input":{"action":action}}))).collect()),
    "http"|"browser"=>self.manager_input("Application URL","Start a development server from Terminal jobs if needed.","pack-url",state,"http://127.0.0.1:3000/"),
    "pip-audit"=>self.manager_input("Requirements file","Relative path to your pinned Python requirements.","pack-requirements",state,"requirements.txt"),
    _=>self.manager_action("pack-preview",state)?}},
"pack-url"=>{state["input"]["url"]=json!(value);if state["pack"]=="browser"{self.manager_input("Element to check","CSS selector for a visible element. Body checks the whole page.","pack-selector",state,"body");}else{self.manager_input("Expected response text","Leave blank to check HTTP 200 only.","pack-contains",state,"");}},
"pack-selector"=>{state["input"]["selector"]=json!(value);self.manager_input("Expected visible text","Leave blank to check that the element appears.","pack-contains",state,"");},
"pack-contains"=>{state["input"]["contains"]=json!(value);self.manager_action("pack-preview",state)?;},
"pack-requirements"=>{state["input"]["requirements"]=json!(value);self.manager_action("pack-preview",state)?;},
"git-configure"=>{match state["input"]["action"].as_str().unwrap_or(""){"branch"=>self.manager_input("New branch name","Creates and switches to this branch; existing changes remain.","git-branch",state,""),"stage"|"commit"=>self.manager_input("Select paths","Separate paths with |. Unrelated staged files are not included.","git-paths",state,""),_=>self.manager_action("pack-preview",state)?}},
"git-branch"=>{state["input"]["branch"]=json!(value);self.manager_action("pack-preview",state)?;},
"git-paths"=>{state["input"]["paths"]=json!(value.split('|').map(str::trim).filter(|s|!s.is_empty()).collect::<Vec<_>>());if state["input"]["action"]=="commit"{self.manager_input("Commit message","This commits only the chosen paths. Inspect their diff first if unsure.","git-message",state,"");}else{self.manager_action("pack-preview",state)?;}},
"git-message"=>{state["input"]["message"]=json!(value);self.manager_action("pack-preview",state)?;},
"pack-preview"=>self.manager_confirm("Run this workflow?",format!("Project: {}\nWorkflow: {}\nInputs:\n{}\n\nRuns installed tools with Full access. Git write actions change the actual repository.",self.preferences.project.display(),state["pack"],serde_json::to_string_pretty(&state["input"])?),"pack-run",state),
"pack-run"=>{let root=self.root.clone();let cwd=self.preferences.project.clone();let policy=self.preferences.access_policy;self.launch_job("Running project workflow",move|cancel,_|async move{let r=packs::run(&root,&cwd,state["pack"].as_str().context("Pack")?,state["input"].clone(),policy,cancel).await?;Ok(JobResult::Notice(format!("{} · {}",r.pack,r.status),format!("{} finding(s)\n{}\n\nEvidence ID: {}\n\n{}",r.findings.len(),r.error.as_deref().unwrap_or("Workflow completed. Review its actual coverage."),r.id,serde_json::to_string_pretty(&r)?)))})?;},
"findings"=>{let mut items=vec![("Retest a finding".into(),"Repeat its exact workflow inputs and link new evidence".into(),"finding-select".into(),json!({}))];items.extend(["markdown","json","sarif"].into_iter().map(|format|(format!("Export {format}"),"Includes evidence IDs and reproduction inputs".into(),"findings-export".into(),json!({"format":format}))));self.manager_menu("Findings and reports","Reports contain actual project evidence; review before sharing.",items);},
"finding-select"=>{let mut items=Vec::new();for r in packs::runs(&self.root,&self.preferences.project)? {for f in r.findings {items.push((f.title.clone(),format!("{} · {} · evidence {}",f.severity,f.confidence,r.id),"finding-preview".into(),json!({"finding":f.id,"pack":r.pack,"input":r.input})));}}self.manager_menu("Choose a finding to retest","A retest records what is observed now; it does not erase the original finding.",items);},
"finding-preview"=>self.manager_confirm("Repeat this finding's workflow?",serde_json::to_string_pretty(&state)?,"finding-run",state),
"finding-run"=>{let root=self.root.clone();let cwd=self.preferences.project.clone();let policy=self.preferences.access_policy;self.launch_job("Retesting finding",move|cancel,_|async move {let result=packs::run(&root,&cwd,state["pack"].as_str().context("Pack")?,state["input"].clone(),policy,cancel).await?;packs::retest(&root,&cwd,state["finding"].as_str().context("Finding")?,&result.id)?;Ok(JobResult::Notice("Retest evidence linked".into(),serde_json::to_string_pretty(&result)?))})?;},
"findings-export"=>{let format=state["format"].as_str().context("Format")?;let text=packs::export(&self.root,&self.preferences.project,format)?;let path=self.root.join("exports").join(format!("findings-{}.{}",uuid::Uuid::new_v4(),format));crate::config::atomic_write(&path,text.as_bytes())?;self.dialog=Some(Dialog::Notice{title:"Findings exported".into(),body:format!("{}\n\n{text}",path.display()),scroll:0});},
            _=>anyhow::bail!("Unknown management action {action}"),
        }
        Ok(())
    }
}
