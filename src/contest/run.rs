//! Running a contest. One task prepares the copies and keeps the record; one more
//! per source drives its conversation and then the checks on its copy.
use super::{place::Place, *};
use crate::{
    agents,
    config::{Preferences, Profile, Provider},
    engine::Event,
    models::Cancel,
    project::CheckSpec,
    store::Part,
    toolbox::ApprovalScope,
    workspace::{self, Command, Update, Workspace},
};
use serde_json::Value;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Semaphore, mpsc};

/// What every source is told besides the job.
const NOTE: &str = "You are working in a separate copy of the project. Other assistants do the same job in copies of their own, and the project's own checks then run on every result. Work only inside this folder: do not push, publish, deploy or change anything elsewhere. Do not change or remove existing tests to make them pass. Nobody can answer questions, so make a sensible choice, finish the job, and end with a few lines on what you changed and what you are unsure of.";
/// A message in a contest has the contest's own limit, and a question waits for the
/// user as long as it takes.
const PATIENT: Duration = Duration::from_secs(7 * 24 * 3600);
/// How long a stopped source has to end its turn.
const STOPPING: Duration = Duration::from_secs(20);

pub struct Start {
    pub data: PathBuf,
    pub engine: PathBuf,
    /// The user's own: project folder, access and tools apply to every source.
    pub preferences: Preferences,
    pub sources: Vec<(String, Profile)>,
    pub goal: String,
    pub brief: String,
    /// The longest one source may work.
    pub limit: Duration,
}

/// A source wants to do more than read and edit its copy.
#[derive(Debug, Clone)]
pub struct Ask {
    pub entry: usize,
    pub id: Value,
    pub params: Value,
    /// It names the project itself, not the copy.
    pub outside: bool,
}

pub enum News {
    /// Something in the record changed.
    Record(Box<Record>),
    Ask(Ask),
    /// The questions of this source are settled or no longer matter.
    Settled(usize),
    /// Part of its answer.
    Said(usize, String),
    /// What it does right now.
    Doing(usize, String),
    /// The contest did not start.
    Refused(anyhow::Error),
}

pub enum Order {
    Answer {
        entry: usize,
        id: Value,
        allow: bool,
    },
    /// Allow this and later requests, except those that name the project itself.
    AllowAll,
    /// One source, or every source that still works.
    Stop(Option<usize>),
}

pub struct Contest {
    pub news: mpsc::Receiver<News>,
    orders: mpsc::UnboundedSender<Order>,
    cancel: Cancel,
    task: Option<tokio::task::JoinHandle<()>>,
}
impl Contest {
    pub fn start(start: Start) -> Self {
        let (tx, news) = mpsc::channel(256);
        let (orders, rx) = mpsc::unbounded_channel();
        let cancel: Cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let task = tokio::spawn(async move {
            if let Err(error) = contest(start, rx, &tx, stop).await {
                let _ = tx.send(News::Refused(error)).await;
            }
        });
        Self {
            news,
            orders,
            cancel,
            task: Some(task),
        }
    }
    pub fn order(&self, order: Order) {
        if matches!(order, Order::Stop(None)) {
            self.cancel.store(true, Ordering::Relaxed);
        }
        let _ = self.orders.send(order);
    }
    /// End every source and wait until what they changed is recorded.
    pub async fn stop(&mut self) {
        self.order(Order::Stop(None));
        let Some(mut task) = self.task.take() else {
            return;
        };
        let end = tokio::time::sleep(STOPPING + Duration::from_secs(5));
        tokio::pin!(end);
        loop {
            tokio::select! {
                _ = &mut task => return,
                _ = &mut end => { task.abort(); return; }
                // Read on, so nobody waits for room to report.
                _ = self.news.recv() => {}
            }
        }
    }
}
impl Drop for Contest {
    fn drop(&mut self) {
        self.order(Order::Stop(None));
    }
}

/// Runs on this computer, where two at once rarely fit.
pub fn local(profile: &Profile) -> bool {
    let near = || {
        reqwest::Url::parse(&profile.endpoint).is_ok_and(|u| {
            u.host_str().is_some_and(|h| {
                h == "localhost"
                    || h.trim_matches(['[', ']'])
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.is_loopback())
            })
        })
    };
    profile.provider != Provider::Agent && (profile.local_model.is_some() || near())
}

struct Job {
    data: PathBuf,
    engine: PathBuf,
    preferences: Preferences,
    project: PathBuf,
    /// The same, for noticing whoever leaves the copy.
    place: Place,
    id: String,
    goal: String,
    brief: String,
    limit: Duration,
    checks: Vec<CheckSpec>,
    /// One local model at a time.
    computer: Semaphore,
    /// One run of the checks at a time: two could want the same port, and a busy
    /// computer would fail the slower one.
    checking: Semaphore,
    allow_all: AtomicBool,
}

/// A change to one entry, from the task that drives its source.
enum Step {
    State(State),
    Session(String),
    Time(u64),
    Cost(f64, String),
    Turn(Turn),
    Checks(Vec<Checked>, Vec<String>),
    Answer(String),
    Pass(News),
}

async fn contest(
    start: Start,
    mut orders: mpsc::UnboundedReceiver<Order>,
    news: &mpsc::Sender<News>,
    cancel: Cancel,
) -> Result<()> {
    let Start {
        data,
        engine,
        preferences,
        sources,
        goal,
        brief,
        limit,
    } = start;
    ensure!(!goal.trim().is_empty(), "Say what should be done first");
    ensure!(sources.len() >= 2, "A contest needs two sources or more");
    ensure!(
        sources.len() <= MOST,
        "A contest has at most {MOST} sources"
    );
    ensure!(
        preferences.access_policy != Policy::ReviewOnly,
        "In a contest every source changes files in its copy, and Review only forbids changes. Choose Guided changes in Settings → Access first"
    );
    let project = preferences.project.canonicalize()?;
    ensure!(
        current(&data, &project)?.is_none(),
        "The last contest in this project is still open. Close it first"
    );
    let agents = sources.iter().any(|(_, p)| p.provider == Provider::Agent);
    let count = sources.len();
    let data = data.canonicalize()?;
    let (plan, checks, snapshot) = {
        let (data, project, cancel) = (data.clone(), project.clone(), cancel.clone());
        // As the user opened it, perhaps through a link.
        let opened = preferences.project.clone();
        tokio::task::spawn_blocking(move || {
            if agents {
                crate::redteam::gate(&data, &project)?;
            }
            let plan = copy::plan(&opened, &data, &cancel)?;
            plan.room(&data, count)?;
            let project = Project::open_waiting(&data, &project)?;
            // Better to know before anybody has worked for it.
            let snapshot = project
                .fingerprint()
                .context("Alt cannot follow the changes in this folder, so it could neither compare nor keep a result")?;
            anyhow::Ok((Arc::new(plan), project.checks()?, Some(snapshot)))
        })
        .await??
    };
    let id = uuid::Uuid::new_v4().to_string();
    let _held = hold(&data, &id)?;
    let folder = data.join(COPIES).join(&id);
    let name = project.file_name().unwrap_or("project".as_ref()).to_owned();
    let mut record = Record {
        id: id.clone(),
        project: project.clone(),
        goal: goal.clone(),
        started: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs(),
        access: preferences.access_policy,
        entries: sources
            .iter()
            .enumerate()
            .map(|(at, (source, _))| Entry {
                source: source.clone(),
                copy: folder.join((at + 1).to_string()).join(&name),
                ..Entry::default()
            })
            .collect(),
        checks: checks.iter().map(|c| c.name.clone()).collect(),
        snapshot,
        unread: plan.unread.clone(),
        size: plan.bytes,
        ..Record::default()
    };
    save(&data, &record)?;
    let _ = news.send(News::Record(Box::new(record.clone()))).await;

    let job = Arc::new(Job {
        data: data.clone(),
        engine,
        preferences,
        project,
        place: plan.place.clone(),
        id,
        goal,
        brief,
        limit,
        checks,
        computer: Semaphore::new(1),
        checking: Semaphore::new(1),
        allow_all: AtomicBool::new(false),
    });
    let (steps, mut taken) = mpsc::channel::<(usize, Step)>(64);
    let mut lines = Vec::new();
    let mut working = tokio::task::JoinSet::new();
    for (at, (source, profile)) in sources.into_iter().enumerate() {
        let (line, rx) = mpsc::unbounded_channel();
        lines.push(line);
        let (job, plan, steps, cancel) = (job.clone(), plan.clone(), steps.clone(), cancel.clone());
        let copy = record.entries[at].copy.clone();
        working.spawn(async move {
            let side = Side {
                job: &job,
                at,
                steps: &steps,
                cancel: &cancel,
            };
            let state = match side.take_part(source, profile, copy, plan, rx).await {
                Ok(state) => state,
                Err(_) if cancel.load(Ordering::Relaxed) => State::Stopped,
                Err(error) => State::Failed(crate::display_text(&format!("{error:#}"))),
            };
            side.say(Step::State(state)).await;
        });
    }
    // Did the checks pass before anybody started? Then passing says little.
    if !job.checks.is_empty() {
        let (job, steps, cancel) = (job.clone(), steps.clone(), cancel.clone());
        working.spawn(async move {
            let side = Side {
                job: &job,
                at: usize::MAX,
                steps: &steps,
                cancel: &cancel,
            };
            let begun = Project::open_waiting(&job.data, &job.project)
                .and_then(|p| p.start_task(&job.id, &crate::project::bounded(&job.goal, 4000)));
            if begun.is_ok()
                && let Ok(found) = side.check(&job.project, &job.id, &cancel).await
            {
                side.say(Step::Checks(found, Vec::new())).await;
            }
        });
    }
    drop(steps);
    let mut open = true;
    loop {
        tokio::select! {
            step = taken.recv() => {
                let Some((at, step)) = step else { break };
                match step {
                    Step::Pass(item) => { let _ = news.send(item).await; continue; }
                    // The untouched project is nobody's entry.
                    Step::Checks(found, _) if at == usize::MAX => record.before = Some(found),
                    step => apply(&mut record.entries[at], step),
                }
                save(&data, &record)?;
                let _ = news.send(News::Record(Box::new(record.clone()))).await;
            }
            order = orders.recv(), if open => match order {
                Some(Order::Stop(None)) => {
                    cancel.store(true, Ordering::Relaxed);
                    for line in &lines { let _ = line.send(Order::Stop(None)); }
                }
                None => {
                    open = false;
                    for line in &lines { let _ = line.send(Order::Stop(None)); }
                }
                Some(Order::AllowAll) => {
                    job.allow_all.store(true, Ordering::Relaxed);
                    for line in &lines { let _ = line.send(Order::AllowAll); }
                }
                Some(Order::Stop(Some(entry))) | Some(Order::Answer { entry, .. }) if entry >= lines.len() => {}
                Some(order @ Order::Stop(Some(entry))) => { let _ = lines[entry].send(order); }
                Some(order @ Order::Answer { entry, .. }) => { let _ = lines[entry].send(order); }
            }
        }
    }
    while working.join_next().await.is_some() {}
    for entry in record.entries.iter_mut().filter(|e| !e.state.over()) {
        entry.state = State::Failed("Alt could not go on with it".into());
    }
    record.finished = true;
    save(&data, &record)?;
    drop(_held);
    let _ = news.send(News::Record(Box::new(record))).await;
    Ok(())
}

fn apply(entry: &mut Entry, step: Step) {
    match step {
        Step::State(state) => entry.state = state,
        Step::Session(id) => entry.session = Some(id),
        Step::Time(seconds) => entry.seconds = seconds,
        Step::Cost(amount, currency) => entry.cost = Some((amount, currency)),
        Step::Turn(turn) => entry.turn = turn,
        Step::Checks(found, touched) => {
            entry.checks = found;
            entry.touched = touched;
        }
        Step::Answer(text) => entry.answer = text,
        Step::Pass(_) => {}
    }
}

/// One source's side of the contest.
struct Side<'a> {
    job: &'a Job,
    at: usize,
    steps: &'a mpsc::Sender<(usize, Step)>,
    cancel: &'a Cancel,
}
impl Side<'_> {
    async fn say(&self, step: Step) {
        let _ = self.steps.send((self.at, step)).await;
    }

    async fn take_part(
        &self,
        source: String,
        profile: Profile,
        copy: PathBuf,
        plan: Arc<copy::Plan>,
        mut orders: mpsc::UnboundedReceiver<Order>,
    ) -> Result<State> {
        let job = self.job;
        let agent = profile.provider == Provider::Agent;
        // Before any waiting, so every copy starts from the same project.
        self.prepare(&copy, plan, agent).await?;
        let _computer = if local(&profile) {
            tokio::select! {
                place = job.computer.acquire() => Some(place?),
                _ = stopped(&mut orders) => return Ok(State::Stopped),
            }
        } else {
            None
        };
        self.say(Step::State(State::Connecting)).await;
        let mut preferences = job.preferences.clone();
        preferences.project = copy.clone();
        let mut workspace = Workspace::start(workspace::Options {
            root: job.data.clone(),
            requested_engine: job.engine.clone(),
            preferences,
            profile_name: source,
            profile,
            resume: None,
            sign_in: None,
            handoff: None,
            part: Some(Part {
                of: job.id.clone(),
                title: Some(job.goal.clone()),
                name: "Contest".into(),
            }),
            journal: true,
            turn: Some(PATIENT),
        });
        let mut talk = Talk::default();
        let ended = self
            .talk(&mut workspace, &mut talk, &mut orders, &copy, agent)
            .await;
        workspace.stop().await;
        drop(workspace);
        self.say(Step::Pass(News::Settled(self.at))).await;
        self.say(Step::Time(talk.worked().as_secs())).await;
        self.say(Step::Answer(crate::project::bounded(
            talk.answer.trim(),
            20_000,
        )))
        .await;
        if let Some(session) = &talk.session {
            let (data, project, session) = (job.data.clone(), job.project.clone(), session.clone());
            tokio::task::spawn_blocking(move || settle(&data, &project, &session)).await??;
        }
        let state = ended?;
        let Some(session) = talk
            .session
            .filter(|_| state == State::Done && talk.changed)
        else {
            return Ok(state);
        };
        if job.checks.is_empty() {
            return Ok(state);
        }
        self.say(Step::State(State::Checking)).await;
        let cancel: Cancel = Arc::new(AtomicBool::new(false));
        let mut checks = std::pin::pin!(self.check(&copy, &session, &cancel));
        let found = loop {
            tokio::select! {
                found = &mut checks => break found?,
                _ = stopped(&mut orders), if !cancel.load(Ordering::Relaxed) => {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
        };
        if cancel.load(Ordering::Relaxed) {
            return Ok(State::Stopped);
        }
        let touched = {
            let argv = job.checks.iter().flat_map(|c| &c.argv);
            let to: &Path = "".as_ref();
            let scripts: Vec<String> = argv.map(|a| job.place.moved(a, to)).collect();
            let scripts = weaken::scripts(&scripts);
            let (data, copy, turn) = (job.data.clone(), copy.clone(), talk.turn);
            let (project, unseen) = (job.project.clone(), talk.unseen);
            tokio::task::spawn_blocking(move || {
                let files = Project::open_waiting(&data, &copy)?.turn_files(&turn)?;
                let touched = files.into_iter().filter(|c| weaken::weakens(c, &scripts));
                // Without its text Alt only knows that it was there before.
                let unseen = unseen
                    .into_iter()
                    .filter(|path| weaken::matters(path, &scripts) && project.join(path).exists());
                anyhow::Ok(touched.map(|c| c.path).chain(unseen).collect())
            })
            .await??
        };
        self.say(Step::Checks(found, touched)).await;
        Ok(State::Done)
    }

    async fn prepare(&self, copy: &Path, plan: Arc<copy::Plan>, agent: bool) -> Result<()> {
        let (data, project, copy, checks, cancel) = (
            self.job.data.clone(),
            self.job.project.clone(),
            copy.to_owned(),
            self.job.checks.clone(),
            self.cancel.clone(),
            // A check that names the project would judge that instead.
        );
        tokio::task::spawn_blocking(move || {
            plan.copy(&copy, &cancel)?;
            if agent {
                // Still what the user allowed for the project, so it is allowed here.
                crate::redteam::gate(&data, &project)?;
                if let Some((digest, _)) = crate::redteam::sweep::agent_digest(&copy) {
                    crate::redteam::trust(&data, &copy, &digest)?;
                }
            }
            let state = Project::open_waiting(&data, &copy)?;
            for mut check in checks {
                for arg in &mut check.argv {
                    *arg = plan.place.moved(arg, &copy);
                }
                state.set_check(&check)?;
            }
            Ok(())
        })
        .await?
    }

    /// Run every check on what is in `folder`, one after the other.
    async fn check(&self, folder: &Path, task: &str, cancel: &Cancel) -> Result<Vec<Checked>> {
        let _turn = self.job.checking.acquire().await?;
        let mut found = Vec::new();
        for check in &self.job.checks {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let result = crate::sandbox::run(
                self.job.data.clone(),
                folder.to_owned(),
                task.to_owned(),
                check.name.clone(),
                self.job.preferences.access_policy,
                cancel.clone(),
            )
            .await;
            found.push(match result {
                Ok(result) => {
                    let said = result.error.as_deref().unwrap_or(&result.output);
                    // The names of the two streams say nothing in one line.
                    let said: Vec<_> = said
                        .lines()
                        .filter(|l| !matches!(l.trim(), "stdout:" | "stderr:"))
                        .collect();
                    let said = crate::display_text(&said.join("\n"));
                    let mut said = crate::workflow::one_line(said.trim());
                    if result.timed_out {
                        said = format!("Not done after {} s. {said}", check.timeout_secs);
                    }
                    let skip = said.chars().count().saturating_sub(400);
                    Checked {
                        name: check.name.clone(),
                        passed: !crate::workflow::failed(&result),
                        not_run: crate::workflow::not_run(&result),
                        said: said.chars().skip(skip).collect(),
                    }
                }
                Err(error) => Checked {
                    name: check.name.clone(),
                    passed: false,
                    not_run: true,
                    said: format!("{error:#}"),
                },
            });
        }
        Ok(found)
    }

    /// Send the job and see the conversation through to its end.
    async fn talk(
        &self,
        workspace: &mut Workspace,
        talk: &mut Talk,
        orders: &mut mpsc::UnboundedReceiver<Order>,
        copy: &Path,
        agent: bool,
    ) -> Result<State> {
        let job = self.job;
        let mut stopping: Option<(tokio::time::Instant, State)> = None;
        let mut listening = true;
        loop {
            let left = job.limit.saturating_sub(talk.worked());
            let timed = talk.sent.is_some() && talk.asked.is_empty() && stopping.is_none();
            let end = stopping.as_ref().map(|(end, _)| *end);
            tokio::select! {
                update = workspace.updates.recv() => match update.unwrap_or(Update::Closed) {
                    Update::Ready(session) => {
                        talk.session = Some(session.id.clone());
                        self.say(Step::Session(session.id)).await;
                        self.say(Step::State(State::Working)).await;
                        workspace.send(Command::Prompt {
                            text: job.goal.clone(),
                            written: job.goal.clone(),
                            brief: format!("{NOTE}\n\n{}", job.brief).trim().to_owned(),
                        })?;
                        talk.sent = Some(Instant::now());
                    }
                    Update::Progress(progress) if talk.sent.is_none() => {
                        self.say(Step::Pass(News::Doing(self.at, progress.stage))).await;
                    }
                    Update::Event(Event::Update(params)) => self.heard(talk, &params["update"]).await,
                    Update::Event(Event::Permission { id, params }) => {
                        let (inside, outside) = judge(job.preferences.access_policy, &job.place, &params, copy, agent);
                        let free = !outside && (inside || job.allow_all.load(Ordering::Relaxed));
                        if free || stopping.is_some() {
                            let allow = free && stopping.is_none();
                            workspace.send(Command::Permission { id, params, allow })?;
                        } else {
                            talk.ask(id.clone(), params.clone(), outside);
                            self.say(Step::Pass(News::Ask(Ask { entry: self.at, id, params, outside }))).await;
                        }
                    }
                    // What it changed until then is still to come.
                    Update::Event(Event::Disconnected(reason)) => talk.broke = Some(reason),
                    Update::Changes(turn) => {
                        talk.changed = !turn.files.is_empty();
                        talk.unseen = turn.unrestorable.clone();
                        talk.turn = turn.id.clone();
                        self.say(Step::Turn(turn)).await;
                    }
                    Update::Done(value) => {
                        if let Some((_, state)) = stopping {
                            return Ok(state);
                        }
                        if let Some(limit) = crate::limits::in_answer(&talk.answer) {
                            anyhow::bail!("{}. {}", limit.label(), talk.answer.trim());
                        }
                        return Ok(if value["stopReason"] == "cancelled" { State::Stopped } else { State::Done });
                    }
                    Update::Error(error) => match stopping {
                        Some((_, state)) => return Ok(state),
                        None => anyhow::bail!("{error}"),
                    },
                    Update::SignIn(needed) => anyhow::bail!("{needed} Open it on Sources once, then try again"),
                    Update::Project(project) => anyhow::bail!("{project}"),
                    Update::Closed => match stopping {
                        Some((_, state)) => return Ok(state),
                        None => anyhow::bail!("{}", talk.broke.as_deref().unwrap_or("The source closed before it was done")),
                    },
                    _ => {}
                },
                order = orders.recv(), if listening => match order {
                    Some(Order::Answer { id, allow, .. }) => {
                        if let Some(params) = talk.answered(&id) {
                            workspace.send(Command::Permission { id, params, allow })?;
                        }
                    }
                    Some(Order::AllowAll) => {
                        let waiting: Vec<_> = talk
                            .asked
                            .iter()
                            .filter(|(_, _, outside)| !outside)
                            .cloned()
                            .collect();
                        for (id, params, _) in waiting {
                            talk.answered(&id);
                            workspace.send(Command::Permission { id, params, allow: true })?;
                        }
                    }
                    order => {
                        listening = order.is_some();
                        if talk.sent.is_none() {
                            return Ok(State::Stopped);
                        }
                        if stopping.is_none() {
                            stopping = Some((tokio::time::Instant::now() + STOPPING, State::Stopped));
                            self.hush(workspace, talk).await;
                        }
                    }
                },
                _ = tokio::time::sleep(left), if timed => {
                    let late = format!("Not done after {} minutes, so Alt stopped it", job.limit.as_secs().div_ceil(60));
                    stopping = Some((tokio::time::Instant::now() + STOPPING, State::Failed(late)));
                    self.hush(workspace, talk).await;
                }
                _ = async { tokio::time::sleep_until(end.expect("guarded end")).await }, if end.is_some() => {
                    return Ok(stopping.expect("guarded end").1);
                }
            }
        }
    }

    /// End the turn. What it was still asking is refused by the conversation.
    async fn hush(&self, workspace: &Workspace, talk: &mut Talk) {
        for (id, params, _) in std::mem::take(&mut talk.asked) {
            let allow = false;
            let _ = workspace.send(Command::Permission { id, params, allow });
        }
        talk.rest();
        let _ = workspace.send(Command::Cancel);
        self.say(Step::Pass(News::Settled(self.at))).await;
    }

    async fn heard(&self, talk: &mut Talk, update: &Value) {
        match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => {
                if let Some(text) = update["content"]["text"].as_str()
                    && talk.answer.len() < 200_000
                {
                    let text = crate::display_text(text);
                    // A new paragraph after it used a tool.
                    if std::mem::take(&mut talk.acted) && !talk.answer.is_empty() {
                        talk.answer.push_str("\n\n");
                    }
                    talk.answer.push_str(&text);
                    self.say(Step::Pass(News::Said(self.at, text))).await;
                }
            }
            Some("tool_call") => {
                talk.acted = true;
                let title = update["title"].as_str().unwrap_or("Using a tool");
                let title = crate::workflow::one_line(&crate::display_text(title));
                let title = crate::project::bounded(&title, 200);
                self.say(Step::Pass(News::Doing(self.at, title))).await;
            }
            // A running total, so the last one counts.
            Some("usage_update") => {
                if let Some(amount) = update["cost"]["amount"].as_f64() {
                    let currency = update["cost"]["currency"].as_str().unwrap_or("USD");
                    self.say(Step::Cost(amount, currency.into())).await;
                }
            }
            _ => {}
        }
    }
}

#[derive(Default)]
struct Talk {
    session: Option<String>,
    sent: Option<Instant>,
    /// Time spent on questions the user had answered.
    waited: Duration,
    waiting: Option<Instant>,
    /// The request, and whether it names the project itself.
    asked: Vec<(Value, Value, bool)>,
    answer: String,
    acted: bool,
    turn: String,
    changed: bool,
    /// Changed files whose text Alt does not have.
    unseen: Vec<String>,
    /// Why the connection ended.
    broke: Option<String>,
}
impl Talk {
    /// Waiting for the user is not the source's time.
    fn worked(&self) -> Duration {
        let Some(sent) = self.sent else {
            return Duration::ZERO;
        };
        let now = self.waiting.map_or(Duration::ZERO, |w| w.elapsed());
        sent.elapsed().saturating_sub(self.waited + now)
    }
    fn ask(&mut self, id: Value, params: Value, outside: bool) {
        self.asked.push((id, params, outside));
        self.waiting.get_or_insert_with(Instant::now);
    }
    fn answered(&mut self, id: &Value) -> Option<Value> {
        let at = self.asked.iter().position(|(known, _, _)| known == id)?;
        let (_, params, _) = self.asked.remove(at);
        self.rest();
        Some(params)
    }
    fn rest(&mut self) {
        if self.asked.is_empty()
            && let Some(since) = self.waiting.take()
        {
            self.waited += since.elapsed();
        }
    }
}

/// Whether a request stays with reading and editing the copy, and whether it names
/// the project itself.
fn judge(access: Policy, place: &Place, params: &Value, copy: &Path, agent: bool) -> (bool, bool) {
    let inside = if agent {
        agents::project_edit(params, copy)
    } else {
        // In Full access a check runs without isolation, and it may be a script the
        // source has just written.
        let bare = params["_meta"]["alt"]["runs"] == true && access == Policy::Trusted;
        ApprovalScope::of(params) == ApprovalScope::Project && !bare
    };
    let edits = matches!(params["toolCall"]["kind"].as_str(), Some("edit" | "move"));
    let outside = place.named(params, copy, inside && (edits || !agent));
    (inside, outside)
}

/// Wait for an order to stop; others have no meaning here.
async fn stopped(orders: &mut mpsc::UnboundedReceiver<Order>) {
    while let Some(order) = orders.recv().await {
        if matches!(order, Order::Stop(_)) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_edits_of_the_copy_and_isolated_checks_need_no_answer() {
        let folder = tempfile::tempdir().unwrap();
        let base = folder.path().canonicalize().unwrap();
        let (project, copy) = (base.join("app"), base.join("copies/1/app"));
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&copy).unwrap();
        let place = Place::new(&project).unwrap();
        let of = |access, params: Value, agent| judge(access, &place, &params, &copy, agent);

        let own = |scope: &str, runs: bool| {
            json!({"toolCall":{"title":"Run test","kind":"other"},
                "_meta":{"alt":{"scope":scope,"runs":runs}}})
        };
        assert_eq!(
            of(Policy::Trusted, own("project", false), false),
            (true, false)
        );
        assert_eq!(
            of(Policy::Guided, own("project", true), false),
            (true, false)
        );
        assert_eq!(
            of(Policy::Trusted, own("project", true), false),
            (false, false)
        );
        assert_eq!(
            of(Policy::Guided, own("host", false), false),
            (false, false)
        );

        let agents = |kind: &str, what: String| json!({"toolCall":{"title":what,"kind":kind,"rawInput":{"command":what}}});
        let there = format!("grep -r x {}", project.display());
        assert_eq!(
            of(Policy::Guided, agents("search", there), true),
            (true, true)
        );
        let here = format!("grep -r x {}", copy.display());
        assert_eq!(
            of(Policy::Guided, agents("search", here), true),
            (true, false)
        );
    }

    #[test]
    fn waiting_for_the_user_is_not_the_sources_time() {
        let mut talk = Talk {
            sent: Some(Instant::now() - Duration::from_secs(100)),
            ..Talk::default()
        };
        talk.ask(json!(1), json!({}), false);
        talk.ask(json!(2), json!({}), false);
        talk.waiting = Some(Instant::now() - Duration::from_secs(60));
        assert!((39..=41).contains(&talk.worked().as_secs()));
        assert!(talk.answered(&json!(1)).is_some() && talk.waiting.is_some());
        assert!(talk.answered(&json!(1)).is_none());
        talk.answered(&json!(2));
        assert!(talk.waiting.is_none());
        assert!((39..=41).contains(&talk.worked().as_secs()));
    }

    #[test]
    fn models_on_this_computer_take_turns() {
        let profile = |provider, endpoint: &str| {
            let mut p = crate::config::Profile::agent(&agent(), None);
            p.provider = provider;
            p.endpoint = endpoint.into();
            local(&p)
        };
        assert!(profile(Provider::Ollama, "http://127.0.0.1:11434"));
        assert!(profile(Provider::Openai, "http://[::1]:8080/v1"));
        assert!(profile(Provider::Openai, "http://localhost:1234/v1"));
        assert!(!profile(Provider::Openai, "https://api.example.com/v1"));
        assert!(!profile(Provider::Agent, "agent://local"));
    }
    fn agent() -> agents::Agent {
        let data = tempfile::tempdir().unwrap();
        agents::add_custom(data.path(), "one", "/bin/true").unwrap()
    }
}
