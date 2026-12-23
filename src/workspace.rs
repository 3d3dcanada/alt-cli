//! The UI talks to this worker so connection, inference, and shutdown never
//! block keyboard input or rendering. SQLite remains the source of saved work.
use crate::{
    config::{Preferences, Profile},
    engine::{Engine, Event, Response, response_value},
    models::{Cancel, Progress},
    runtime::{self, LocalRuntime},
    store::{Session, Store},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;

pub enum Command {
    Prompt {
        text: String,
        brief: String,
        /// The part a person wrote. Only a picture named there goes along: the
        /// rest can repeat what a model or a file says.
        written: String,
    },
    Permission {
        id: Value,
        params: Value,
        allow: bool,
    },
    Cancel,
    AddAllowance {
        requests: u32,
        tokens: u32,
    },
    /// Answer with one of the agent's own permission choices.
    PermissionOption {
        id: Value,
        option: String,
        allow: bool,
    },
    /// Switch an agent's model, effort or mode by its control id.
    Control {
        id: String,
        value: String,
    },
    /// Explicit thinking choice for the rest of this connection (A01 recovery).
    SetThinking(crate::inference::Thinking),
    Shutdown,
}

#[derive(Debug)]
pub enum Update {
    Ready(Box<Session>),
    Event(Event),
    Done(Value),
    Error(String),
    Progress(Progress),
    Inference(crate::inference::Status),
    /// The switches a vendor's agent offers now.
    Controls(Vec<crate::agents::Control>),
    /// The vendor's agent needs its owner to sign in; nothing was sent.
    SignIn(crate::agents::SignInNeeded),
    /// The project's own files start programs; the user decides first.
    Project(crate::redteam::Untrusted),
    /// The files a finished turn changed, for review and undo.
    Changes(crate::turns::Turn),
    Closed,
}

pub struct Workspace {
    pub commands: mpsc::Sender<Command>,
    pub updates: mpsc::Receiver<Update>,
    pub cancel: Cancel,
    task: Option<tokio::task::JoinHandle<()>>,
}

/// Conversations that were left and are still stopping their program and
/// recording what their last turn changed.
static RETIRED: std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>> =
    std::sync::Mutex::new(Vec::new());
pub async fn settle_retired() {
    let tasks = std::mem::take(&mut *RETIRED.lock().expect("retired conversations"));
    let end = tokio::time::Instant::now() + Duration::from_secs(10);
    for mut task in tasks {
        if tokio::time::timeout_at(end, &mut task).await.is_err() {
            task.abort();
            let _ = task.await;
        }
    }
}

pub struct Options {
    pub root: PathBuf,
    pub requested_engine: PathBuf,
    pub preferences: Preferences,
    pub profile_name: String,
    pub profile: Profile,
    pub resume: Option<Session>,
    /// One of the agent's own sign-in methods the user picked.
    pub sign_in: Option<String>,
    /// A conversation continuing from another source, oldest first.
    pub handoff: Option<Handoff>,
    /// The job this conversation belongs to, when it is one of several.
    pub part: Option<crate::store::Part>,
    /// Journal what each turn changes. Off for council members, which only read
    /// and share one project.
    pub journal: bool,
    /// How long one message may take, with the time the user needs to answer
    /// questions. `None` is the usual 20 minutes. Agents have no limit here.
    pub turn: Option<Duration>,
}

/// The usual limit for one message to an API or local source.
const TURN: Duration = Duration::from_secs(1200);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handoff {
    pub from: String,
    pub messages: Vec<(String, String)>,
}
impl Handoff {
    pub fn event(&self) -> Value {
        json!({"type":"handoff","from":self.from,"messages":self.messages})
    }
    /// The transcript for a source, bounded by what its context can hold.
    pub fn text(&self, profile: &Profile) -> String {
        let limit = if profile.provider == crate::config::Provider::Agent {
            60_000
        } else {
            // The brief allows 16,000 bytes; leave room for the user's own.
            (profile.context_tokens as usize).min(12_000)
        };
        let messages: Vec<(String, String)> = self
            .messages
            .iter()
            .filter_map(|(role, text)| {
                if role != "Changes" {
                    return Some((role.clone(), text.clone()));
                }
                let turn: crate::turns::Turn = serde_json::from_str(text).ok()?;
                Some(("Alt".into(), turn.summary()?))
            })
            .collect();
        crate::agents::handoff(&messages, &self.from, limit)
    }
}

/// Rebuild the visible transcript from saved events.
pub fn transcript(events: &[Value]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for event in events {
        match event["type"].as_str() {
            Some("user") => out.push((
                "User".into(),
                event["text"].as_str().unwrap_or_default().into(),
            )),
            Some("handoff") => {
                for row in event["messages"].as_array().into_iter().flatten() {
                    out.push((
                        row[0].as_str().unwrap_or_default().into(),
                        row[1].as_str().unwrap_or_default().into(),
                    ));
                }
            }
            Some("changes") => out.push(("Changes".into(), event["data"].to_string())),
            Some("changes_undone") => {
                for (role, text) in &mut out {
                    if role == "Changes"
                        && let Ok(mut turn) = serde_json::from_str::<crate::turns::Turn>(text)
                        && event["turn"] == turn.id.as_str()
                    {
                        turn.undone = event["undone"] == true;
                        *text = json!(turn).to_string();
                    }
                }
            }
            Some("update") if event["data"]["update"]["sessionUpdate"] == "agent_message_chunk" => {
                let text = event["data"]["update"]["content"]["text"]
                    .as_str()
                    .unwrap_or_default();
                match out.last_mut() {
                    Some((role, body)) if role == "Assistant" => body.push_str(text),
                    _ => out.push(("Assistant".into(), text.into())),
                }
            }
            _ => {}
        }
    }
    out
}

/// Remember the project before a turn. A project that cannot be surveyed still
/// gets its turn; the reason undo is unavailable is shown with the result.
/// Goose calls a stop a broken connection when the stream closes first.
fn broke_off(event: &Event) -> bool {
    matches!(event, Event::Update(params) if crate::engine::goose_provider_error(params).is_some())
}
/// How a turn ended. Whatever a stopped one fails with is the stop.
fn turn_result(
    result: std::result::Result<
        std::result::Result<Value, String>,
        tokio::sync::oneshot::error::RecvError,
    >,
    stopped: bool,
) -> Result<Value> {
    match response_value(result) {
        Err(error) if stopped => {
            Ok(json!({"stopReason":"cancelled","ended_with":error.to_string()}))
        }
        other => other,
    }
}

async fn begin_turn(root: &Path, cwd: &Path, session: &Session, text: &str) -> TurnStart {
    crate::turns::begin(root.into(), cwd.into(), session.id.clone(), text.into())
        .await
        .map_err(|e| format!("{e:#}"))
}
type TurnStart = std::result::Result<crate::turns::Baseline, String>;

async fn finish_turn(
    root: &Path,
    cwd: &Path,
    store: &mut Store,
    session: &Session,
    policy: crate::project::Policy,
    before: Option<TurnStart>,
    updates: &mpsc::Sender<Update>,
) -> Result<()> {
    let recorded = match before {
        None => return Ok(()),
        Some(Ok(before)) => crate::turns::finish(
            root.into(),
            cwd.into(),
            session.id.clone(),
            session.profile_name.clone(),
            before,
        )
        .await
        .map_err(|e| format!("{e:#}")),
        Some(Err(problem)) => Err(problem),
    };
    let mut turn = recorded.unwrap_or_else(|problem| crate::turns::Turn {
        source: session.profile_name.clone(),
        problem: Some(problem),
        ..Default::default()
    });
    turn.against_review = policy == crate::project::Policy::ReviewOnly && !turn.files.is_empty();
    if !turn.is_empty() {
        store.append(&session.id, &json!({"type":"changes","data":turn}))?;
        updates.send(Update::Changes(turn)).await?;
    }
    Ok(())
}

/// A transcript that was saved for a source but never answered by it, because the
/// connection failed first. It goes along with the next message again.
fn unread_handoff(events: &[Value]) -> Option<Handoff> {
    let at = events.iter().rposition(|e| e["type"] == "handoff")?;
    if events[at..].iter().any(|e| e["type"] == "turn_end") {
        return None;
    }
    Some(Handoff {
        from: events[at]["from"].as_str()?.into(),
        messages: serde_json::from_value(events[at]["messages"].clone()).ok()?,
    })
}

fn with_handoff(brief: &str, handoff: Option<String>) -> String {
    match handoff.filter(|h| !h.is_empty()) {
        Some(handoff) if brief.trim().is_empty() => handoff,
        Some(handoff) => format!("{brief}\n\n{handoff}"),
        None => brief.to_owned(),
    }
}

impl Workspace {
    /// A conversation with nobody at the other end.
    #[cfg(test)]
    pub(crate) fn unanswered() -> (Self, mpsc::Receiver<Command>) {
        let (commands, rx) = mpsc::channel(16);
        let (_, updates) = mpsc::channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let task = None;
        (
            Self {
                commands,
                updates,
                cancel,
                task,
            },
            rx,
        )
    }
    pub fn start(options: Options) -> Self {
        let (commands, rx) = mpsc::channel(16);
        let (tx, updates) = mpsc::channel(128);
        let cancel = Arc::new(AtomicBool::new(false));
        let cancellation = cancel.clone();
        let task = tokio::spawn(async move {
            let result = if options.profile.provider == crate::config::Provider::Agent {
                agent_worker(options, rx, &tx, cancellation).await
            } else {
                worker(options, rx, &tx, cancellation).await
            };
            if let Err(error) = result {
                let update = if let Some(needed) =
                    error.downcast_ref::<crate::agents::SignInNeeded>()
                {
                    Update::SignIn(needed.clone())
                } else if let Some(project) = error.downcast_ref::<crate::redteam::Untrusted>() {
                    Update::Project(project.clone())
                } else {
                    Update::Error(format!("{error:#}"))
                };
                let _ = tx.send(update).await;
            }
            let _ = tx.send(Update::Closed).await;
        });
        Self {
            commands,
            updates,
            cancel,
            task: Some(task),
        }
    }
    pub fn send(&self, command: Command) -> Result<()> {
        self.commands
            .try_send(command)
            .context("The workspace is busy or disconnected; wait a moment or reconnect")
    }
    pub async fn stop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        let _ = self.commands.try_send(Command::Shutdown);
        let Some(mut task) = self.task.take() else {
            return;
        };
        // Drain output while joining so a full event queue cannot deadlock exit.
        let deadline = tokio::time::sleep(Duration::from_secs(6));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                _=&mut task=>break,
                _=&mut deadline=>{task.abort();let _=(&mut task).await;break;},
                _=self.updates.recv()=>{},
            }
        }
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        // Left mid-turn, its files must still be recorded for undo. Closing its
        // channels ends its loop; it then stops its program and finishes.
        let Some(task) = self.task.take().filter(|t| !t.is_finished()) else {
            return;
        };
        let abort = task.abort_handle();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                tokio::time::sleep(Duration::from_secs(20)).await;
                abort.abort();
            });
        }
        let mut retired = RETIRED.lock().expect("retired conversations");
        retired.retain(|t| !t.is_finished());
        retired.push(task);
    }
}

async fn worker(
    options: Options,
    mut commands: mpsc::Receiver<Command>,
    updates: &mpsc::Sender<Update>,
    cancel: Cancel,
) -> Result<()> {
    let Options {
        root,
        requested_engine,
        preferences,
        profile_name,
        profile,
        resume,
        mut handoff,
        part,
        journal,
        turn,
        ..
    } = options;
    let mut profile = profile;
    let cwd = resume
        .as_ref()
        .map(|s| PathBuf::from(&s.cwd))
        .unwrap_or_else(|| preferences.project.clone());
    ensure!(
        cwd.is_dir(),
        "The project folder no longer exists. Choose another folder from Home"
    );
    let binary=runtime::find_engine(&root,&requested_engine,&preferences).with_context(|| match &preferences.engine_path {
            Some(selected)=>format!("The selected agent engine {} is missing or not executable. Alt does not substitute another engine: choose it again or clear it in Settings",selected.display()),
            None=>runtime::ENGINE_MISSING.into(),
        })?;
    let mut local_runtime = None;
    if profile.local_model.is_some() {
        // Two model servers rarely fit this computer: let the last one leave first.
        settle_retired().await;
        let tx = updates.clone();
        let runtime =
            LocalRuntime::start(&root, &preferences, &profile, cancel.clone(), move |p| {
                let _ = tx.try_send(Update::Progress(p));
            })
            .await?;
        runtime.attach(&mut profile);
        local_runtime = Some(runtime);
    }
    let _ = updates
        .send(Update::Progress(Progress {
            stage: "Connecting your model and tools".into(),
            ..Progress::default()
        }))
        .await;
    let mut engine =
        Engine::goose_with_policy(&binary, &root, &cwd, &profile, preferences.access_policy)
            .await?;
    if let Some(turn) = turn {
        engine.wait_for_answers(turn);
    }
    let info = engine.initialize().await?;
    ensure!(!cancel.load(Ordering::Relaxed), "Connection cancelled");
    let session = if let Some(saved) = resume {
        ensure!(
            info["agentCapabilities"]["loadSession"] == true,
            "This engine cannot resume sessions"
        );
        engine
            .restore_session(std::path::Path::new(&saved.cwd))
            .await?;
        saved
    } else {
        let result = engine.new_session(&cwd).await?;
        Session {
            id: uuid::Uuid::new_v4().to_string(),
            engine_id: result["sessionId"]
                .as_str()
                .context("Engine returned no session")?
                .into(),
            cwd: cwd.to_string_lossy().into(),
            profile_name,
            profile,
        }
    };
    engine.set_task(&session.id);
    let mut store = Store::open(&root)?;
    let mut before: Option<TurnStart> = None;
    if store.get(&session.id).is_err() {
        store.create(&session)?;
        if let Some(part) = &part {
            store.join(&session.id, part)?;
        }
        if let Some(handoff) = &handoff {
            store.append(&session.id, &handoff.event())?;
        }
    } else if handoff.is_none() {
        handoff = unread_handoff(&store.recent_history(&session.id)?);
    }
    updates
        .send(Update::Ready(Box::new(session.clone())))
        .await?;
    let mut response: Option<Response> = None;
    let mut deadline = tokio::time::Instant::now() + TURN;
    let mut cancelling = false;
    let mut heartbeat = tokio::time::interval(Duration::from_millis(200));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_inference = None;
    let mut carried = false;
    // Whatever ends this loop, the engine stops and the turn is recorded below.
    let ended: Result<()> = async {
    loop {
        tokio::select! {
            _=heartbeat.tick()=>{
                if let Some(status)=engine.inference_status() && Some(&status)!=last_inference.as_ref() {
                    store.append(&session.id,&json!({"type":"inference_status","data":status}))?;
                    updates.send(Update::Inference(status.clone())).await?;
                    last_inference=Some(status);
                }
            },
            result=async {response.as_mut().expect("guarded response").await},if response.is_some()=>{
                // The relay writes its last record on a channel of its own.
                engine.settled().await;
                if let Some(status)=engine.inference_status() && Some(&status)!=last_inference.as_ref() {
                    store.append(&session.id,&json!({"type":"inference_status","data":status}))?;
                    updates.send(Update::Inference(status.clone())).await?;
                    last_inference=Some(status);
                }
                // Flush notifications queued before the response.
                while let Some(event)=engine.try_event() {
                    store.append(&session.id,&crate::tui::record(&event))?;
                    if !(cancelling&&broke_off(&event)) {updates.send(Update::Event(event)).await?;}
                }
                finish_turn(&root,&cwd,&mut store,&session,preferences.access_policy,before.take(),updates).await?;
                match turn_result(result,cancelling) {
                    Ok(value)=>{if carried {handoff=None;}store.append(&session.id,&json!({"type":"turn_end","data":value}))?;updates.send(Update::Done(value)).await?;},
                    Err(error)=>{store.append(&session.id,&json!({"type":"error","text":error.to_string()}))?;updates.send(Update::Error(error.to_string())).await?;},
                }
                response=None;cancelling=false;
            }
            event=engine.next_event()=>{
                let event=event.context("The engine connection closed. Your session was saved; reconnect to continue")?;
                store.append(&session.id,&crate::tui::record(&event))?;
                if let Event::Permission{id,params}=&event && (cancelling || params["sessionId"]!=session.engine_id || params.get("unsupportedMethod").is_some()) {
                    engine.permission(id.clone(),params,false).await?;
                    store.append(&session.id,&json!({"type":"permission_decision","id":id,"allow":false}))?;
                    continue;
                }
                if cancelling&&broke_off(&event) {continue;}
                let disconnected=matches!(event,Event::Disconnected(_));
                updates.send(Update::Event(event)).await?;
                if disconnected {break;}
            }
            command=commands.recv()=> match command {
                Some(Command::Prompt{text,brief,written}) if response.is_none()=>{
                    match engine.show(&written,&cwd) {
                        Ok(true)=>{}
                        Ok(false)=>updates.send(Update::Progress(Progress{stage:"This source takes no pictures; it got only their names".into(),..Progress::default()})).await?,
                        Err(error)=>{updates.send(Update::Error(format!("{error:#}"))).await?;continue;}
                    }
                    if journal {before=Some(begin_turn(&root,&cwd,&session,&text).await);}
                    store.append(&session.id,&json!({"type":"user","text":text}))?;
                    if !brief.trim().is_empty() {store.append(&session.id,&json!({"type":"project_brief","text":brief}))?;}
                    carried=handoff.is_some();
                    let brief=with_handoff(&brief,handoff.as_ref().map(|h|h.text(&session.profile)));
                    // Prompt setup (project/memory/tokenizer work) runs before the
                    // engine turn. It must stay cancellable and bounded: an Esc during
                    // this phase raises the bridge's cancel flag and the setup future
                    // unwinds at its next cancel check, while a hard deadline stops a
                    // wedged setup from freezing the conversation forever.
                    let cancel_flag = engine.bridge_cancel();
                    let mut prompt = Box::pin(engine.prompt_with_brief(&session.engine_id,&text,&brief));
                    let setup_deadline = tokio::time::Instant::now() + Duration::from_secs(120);
                    let mut deferred: Option<Command> = None;
                    let outcome = loop {
                        tokio::select! {
                            result=&mut prompt=>{ break result; }
                            command=commands.recv()=>{
                                match command {
                                    Some(Command::Cancel)=>{
                                        if let Some(flag)=&cancel_flag { flag.store(true,Ordering::Relaxed); }
                                        // Keep waiting: the setup future observes the flag
                                        // at its next cancel check.
                                    }
                                    None=>{ break Err(anyhow::anyhow!("The conversation was closed")); }
                                    other=>{ deferred=other; }
                                }
                            }
                            _=tokio::time::sleep_until(setup_deadline)=>{
                                break Err(anyhow::anyhow!("Prompt setup did not finish within two minutes. Stop any busy project checks and try again; the conversation is saved"));
                            }
                        }
                    };
                    drop(prompt);
                    if let Some(flag)=&cancel_flag { flag.store(false,Ordering::Relaxed); }
                    match outcome {
                        Ok(future)=>{response=Some(future);deadline=tokio::time::Instant::now()+turn.unwrap_or(TURN);cancelling=false;}
                        Err(error)=>{
                            store.append(&session.id,&json!({"type":"error","text":error.to_string()}))?;
                            updates.send(Update::Error(error.to_string())).await?;
                        }
                    }
                    // A command that arrived during setup was deferred; deliver it now.
                    match deferred {
                        Some(Command::Permission{id,params,allow})=>{
                            let allow=allow&&!cancelling&&params["sessionId"]==session.engine_id;
                            engine.permission(id.clone(),&params,allow).await?;
                            store.append(&session.id,&json!({"type":"permission_decision","id":id,"allow":allow}))?;
                        }
                        Some(Command::AddAllowance{requests,tokens}) if response.is_none()=>{
                            match engine.add_allowance(requests,tokens) {
                                Ok(status)=>{
                                    store.append(&session.id,&json!({"type":"allowance_added","requests":requests,"generated_tokens":tokens,"data":status}))?;
                                    updates.send(Update::Inference(status.clone())).await?;
                                    updates.send(Update::Progress(Progress{stage:"Allowance added. Send a message to continue the saved task.".into(),..Progress::default()})).await?;
                                }
                                Err(error)=>{updates.send(Update::Error(error.to_string())).await?;}
                            }
                        }
                        Some(Command::Shutdown)=>return Ok(()),
                        Some(Command::Cancel) if response.is_some()=>{
                            engine.cancel(&session.engine_id).await?;cancelling=true;deadline=tokio::time::Instant::now()+Duration::from_secs(5);
                        }
                        _=>{}
                    }
                },
                Some(Command::Permission{id,params,allow})=>{
                    let allow=allow && !cancelling && params["sessionId"]==session.engine_id;
                    engine.permission(id.clone(),&params,allow).await?;
                    store.append(&session.id,&json!({"type":"permission_decision","id":id,"allow":allow}))?;
                },
                Some(Command::Cancel) if response.is_some()=>{
                    engine.cancel(&session.engine_id).await?;cancelling=true;
                    deadline=tokio::time::Instant::now()+Duration::from_secs(5);
                },
                Some(Command::AddAllowance{requests,tokens}) if response.is_none()=>{
                    match engine.add_allowance(requests,tokens) {
                        Ok(status)=>{
                            store.append(&session.id,&json!({"type":"allowance_added","requests":requests,"generated_tokens":tokens,"data":status}))?;
                            updates.send(Update::Inference(status.clone())).await?;
                            last_inference=Some(status);
                            updates.send(Update::Progress(Progress{stage:"Allowance added. Send a message to continue the saved task.".into(),..Progress::default()})).await?;
                        },
                        Err(error)=>{updates.send(Update::Error(error.to_string())).await?;},
                    }
                },
                Some(Command::SetThinking(choice)) if response.is_none()=>{
                    match engine.set_thinking(choice) {
                        Ok(status)=>{
                            store.append(&session.id,&json!({"type":"thinking_changed","thinking":String::from(choice),"data":status}))?;
                            updates.send(Update::Inference(status.clone())).await?;
                            last_inference=Some(status);
                            updates.send(Update::Progress(Progress{stage:format!("Thinking set to {} for this connection. Your last message is back in the composer; press Enter to resend it.",choice.label()),..Progress::default()})).await?;
                        },
                        Err(error)=>{updates.send(Update::Error(error.to_string())).await?;},
                    }
                },
                Some(Command::Shutdown)|None=>break,
                _=>{},
            },
            _=tokio::time::sleep_until(deadline),if response.is_some()=>{
                if cancelling {
                    store.append(&session.id,&json!({"type":"error","text":"The model did not respond to cancellation; its engine was stopped. Reconnect to continue."}))?;
                    anyhow::bail!("The model did not stop in 5 seconds. Alt stopped its engine. Your conversation is saved; reconnect to continue.");
                }
                engine.cancel(&session.engine_id).await?;cancelling=true;deadline=tokio::time::Instant::now()+Duration::from_secs(5);
            }
        }
    }
    Ok(())
    }
    .await;
    engine.shutdown().await;
    if let Some(runtime) = &mut local_runtime {
        runtime.stop().await;
    }
    finish_turn(
        &root,
        &cwd,
        &mut store,
        &session,
        preferences.access_policy,
        before,
        updates,
    )
    .await?;
    ended
}

/// Drive a vendor's own agent. It has its own tools, history and limits, so this
/// loop only relays messages, approvals and switches, and records everything.
async fn agent_worker(
    options: Options,
    mut commands: mpsc::Receiver<Command>,
    updates: &mpsc::Sender<Update>,
    cancel: Cancel,
) -> Result<()> {
    let Options {
        root,
        preferences,
        profile_name,
        profile,
        resume,
        sign_in,
        mut handoff,
        part,
        journal,
        ..
    } = options;
    let cwd = resume
        .as_ref()
        .map(|s| PathBuf::from(&s.cwd))
        .unwrap_or_else(|| preferences.project.clone());
    ensure!(
        cwd.is_dir(),
        "The project folder no longer exists. Choose another folder from Home"
    );
    let policy = preferences.access_policy;
    let agent = crate::agents::find(&root, profile.agent_id().unwrap_or_default())?;
    updates
        .send(Update::Progress(Progress {
            stage: if sign_in.is_some() {
                format!("Finish signing in to {} in your browser", agent.name)
            } else {
                format!("Starting {}. A first start may download it", agent.name)
            },
            ..Progress::default()
        }))
        .await?;
    let saved = resume.as_ref().map(|s| s.engine_id.clone());
    let crate::agents::Opened {
        mut engine,
        session_id,
        mut controls,
        fresh,
    } = tokio::select! {
        opened = crate::agents::open(&root, &cwd, &profile, policy, saved.as_deref(), sign_in.as_deref()) => opened?,
        _ = crate::models::cancelled(&cancel) => anyhow::bail!("Connection cancelled"),
    };
    // `&mut` keeps this future Send: SQLite connections are not Sync.
    let mut store = Store::open(&root)?;
    let session = match resume {
        Some(mut saved) => {
            if fresh {
                handoff = Some(Handoff {
                    from: format!("an earlier {} session", agent.name),
                    messages: transcript(&store.recent_history(&saved.id)?),
                });
                store.rebind_engine(&saved.id, &session_id)?;
                saved.engine_id = session_id.clone();
            }
            saved
        }
        None => Session {
            id: uuid::Uuid::new_v4().to_string(),
            engine_id: session_id.clone(),
            cwd: cwd.to_string_lossy().into(),
            profile_name,
            profile,
        },
    };
    if store.get(&session.id).is_err() {
        store.create(&session)?;
        if let Some(part) = &part {
            store.join(&session.id, part)?;
        }
        if let Some(handoff) = &handoff {
            store.append(&session.id, &handoff.event())?;
        }
    } else if handoff.is_none() {
        handoff = unread_handoff(&store.recent_history(&session.id)?);
    }
    updates
        .send(Update::Ready(Box::new(session.clone())))
        .await?;
    updates.send(Update::Controls(controls.clone())).await?;
    for params in engine.take_setup() {
        updates.send(Update::Event(Event::Update(params))).await?;
    }
    let mut response: Option<Response> = None;
    let mut before: Option<TurnStart> = None;
    // Only a cancelled turn has a deadline: an agent may rightly work for hours.
    let mut deadline: Option<tokio::time::Instant> = None;
    let mut carried = false;
    // Whatever ends this loop, the agent stops and the turn is recorded below.
    let ended: Result<()> = async {
    loop {
        tokio::select! {
            result=async {response.as_mut().expect("guarded response").await},if response.is_some()=>{
                while let Some(event)=engine.try_event() {
                    relay_agent_event(&mut engine,&mut store,&session,policy,updates,&mut controls,event,deadline.is_some()).await?;
                }
                finish_turn(&root,&cwd,&mut store,&session,policy,before.take(),updates).await?;
                match turn_result(result,deadline.is_some()) {
                    Ok(value)=>{if carried {handoff=None;}store.append(&session.id,&json!({"type":"turn_end","data":value}))?;updates.send(Update::Done(value)).await?;},
                    Err(error)=>{
                        let raw=error.to_string();
                        let text=crate::agents::plain_error(&raw);
                        store.append(&session.id,&json!({"type":"error","text":text}))?;
                        if crate::agents::auth_error(&raw) {
                            engine.shutdown().await;
                            let launch=agent.launch(&root,None)?;
                            // Ask again for the sign-in choices; the session is saved.
                            let mut fresh=Engine::agent(&launch,&cwd).await?;
                            let init=fresh.call_within("initialize",crate::agents::initialize_params(),Duration::from_secs(120)).await?;
                            fresh.shutdown().await;
                            return Err(anyhow::Error::new(crate::agents::SignInNeeded{agent:agent.name.clone(),methods:crate::agents::sign_ins(&init,&launch),reason:text}));
                        }
                        updates.send(Update::Error(text)).await?;
                    },
                }
                response=None;deadline=None;
            }
            event=engine.next_event()=>{
                let event=event.context("The agent closed. Your conversation was saved; reconnect to continue")?;
                if relay_agent_event(&mut engine,&mut store,&session,policy,updates,&mut controls,event,deadline.is_some()).await? {break;}
            }
            command=commands.recv()=>match command {
                Some(Command::Prompt{text,brief,written}) if response.is_none()=>{
                    match engine.show(&written,&cwd) {
                        Ok(true)=>{}
                        Ok(false)=>updates.send(Update::Progress(Progress{stage:"This source takes no pictures; it got only their names".into(),..Progress::default()})).await?,
                        Err(error)=>{updates.send(Update::Error(format!("{error:#}"))).await?;continue;}
                    }
                    if journal {before=Some(begin_turn(&root,&cwd,&session,&text).await);}
                    store.append(&session.id,&json!({"type":"user","text":text}))?;
                    if !brief.trim().is_empty() {store.append(&session.id,&json!({"type":"project_brief","text":brief}))?;}
                    carried=handoff.is_some();
                    let brief=with_handoff(&brief,handoff.as_ref().map(|h|h.text(&session.profile)));
                    response=Some(engine.prompt_with_brief(&session_id,&text,&brief).await?);
                    deadline=None;
                }
                Some(Command::Permission{id,params,allow})=>{
                    let allow=allow&&deadline.is_none();
                    engine.permission(id.clone(),&params,allow).await?;
                    store.append(&session.id,&json!({"type":"permission_decision","id":id,"allow":allow}))?;
                }
                Some(Command::PermissionOption{id,option,allow})=>{
                    engine.permission_option(id.clone(),&option).await?;
                    store.append(&session.id,&json!({"type":"permission_decision","id":id,"allow":allow,"option":option}))?;
                }
                Some(Command::Control{id,value})=>{
                    let Some(control)=controls.iter().find(|c|c.id==id).cloned() else {continue};
                    match crate::agents::set_control(&mut engine,&session_id,&mut controls,&control,&value).await {
                        Ok(())=>{
                            store.append(&session.id,&json!({"type":"control_changed","control":id,"value":value}))?;
                            updates.send(Update::Controls(controls.clone())).await?;
                        }
                        Err(error)=>updates.send(Update::Progress(Progress{stage:format!("{} was not changed: {error:#}",control.name),..Progress::default()})).await?,
                    }
                }
                Some(Command::Cancel) if response.is_some()=>{
                    engine.cancel(&session_id).await?;
                    deadline=Some(tokio::time::Instant::now()+Duration::from_secs(15));
                }
                Some(Command::AddAllowance{..}|Command::SetThinking(_))=>{
                    updates.send(Update::Progress(Progress{stage:"This agent manages its own limits; use its Model and Effort switches".into(),..Progress::default()})).await?;
                }
                Some(Command::Shutdown)|None=>break,
                _=>{}
            },
            _=async {tokio::time::sleep_until(deadline.expect("guarded deadline")).await},if deadline.is_some()=>{
                store.append(&session.id,&json!({"type":"error","text":"The agent did not stop; Alt ended its program."}))?;
                anyhow::bail!("{} did not stop in 15 seconds, so Alt ended its program. Your conversation is saved; reconnect to continue.",agent.name);
            }
        }
    }
    Ok(())
    }
    .await;
    engine.shutdown().await;
    // A turn cut short may still have changed files.
    finish_turn(&root, &cwd, &mut store, &session, policy, before, updates).await?;
    ended
}

/// Record and forward one agent event. Returns true when the agent has gone.
#[allow(clippy::too_many_arguments)]
async fn relay_agent_event(
    engine: &mut Engine,
    store: &mut Store,
    session: &Session,
    policy: crate::project::Policy,
    updates: &mpsc::Sender<Update>,
    controls: &mut Vec<crate::agents::Control>,
    event: Event,
    cancelling: bool,
) -> Result<bool> {
    store.append(&session.id, &crate::tui::record(&event))?;
    match &event {
        Event::Permission { id, params } => {
            let foreign = params["sessionId"] != session.engine_id;
            let blocked = crate::agents::blocked(policy, params);
            if cancelling || foreign || blocked || params.get("unsupportedMethod").is_some() {
                engine.permission(id.clone(), params, false).await?;
                store.append(
                    &session.id,
                    &json!({"type":"permission_decision","id":id,"allow":false}),
                )?;
                return Ok(false);
            }
        }
        Event::Update(params) if crate::agents::observe(controls, &params["update"]) => {
            updates.send(Update::Controls(controls.clone())).await?;
        }
        _ => {}
    }
    let gone = matches!(event, Event::Disconnected(_));
    updates.send(Update::Event(event)).await?;
    Ok(gone)
}
