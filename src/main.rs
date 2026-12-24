use alt_cli::{
    config::{Config, Preferences, Profile, Provider, data_dir, private_dir},
    display_text,
    engine::{Engine, Event, response_value, update_text},
    models, runtime,
    store::{Session, Store},
    tui,
};
use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use std::{
    io::{IsTerminal, Write},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Parser)]
#[command(
    name = "alt",
    version,
    about = "One terminal workspace for your subscriptions, API keys and local models"
)]
struct Args {
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    #[arg(long, global = true)]
    profile: Option<String>,
    #[arg(long, global = true, default_value = "goose")]
    engine: PathBuf,
    /// Access for headless commands; use Settings in the TUI. Trusted enables full host terminal access.
    #[arg(long, global = true, value_enum)]
    access: Option<alt_cli::project::Policy>,
    #[command(subcommand)]
    command: Option<Action>,
}

#[derive(Subcommand)]
enum AgentAction {
    /// Download the current public agent list.
    Refresh,
    /// Install an agent's published build after checking its SHA-256.
    Install { agent: String },
    /// Add any program that speaks the Agent Client Protocol.
    Add { name: String, command: String },
    /// Save an agent as a connection and select it.
    Use {
        agent: String,
        #[arg(long)]
        model: Option<String>,
        /// Bill this key instead of a signed-in plan, for example ANTHROPIC_API_KEY.
        #[arg(long)]
        api_key_env: Option<String>,
    },
}

#[derive(Subcommand)]
enum KeyAction {
    /// Save a key read from standard input: `alt keys set NVIDIA_API_KEY < key.txt`.
    Set {
        name: String,
    },
    Remove {
        name: String,
    },
}

#[derive(Subcommand)]
enum Action {
    /// Coding agents you can use with your own subscription (Claude, Codex, Antigravity, Copilot...).
    Agents {
        #[command(subcommand)]
        command: Option<AgentAction>,
    },
    /// API keys kept in a private file. Values are read from standard input and never printed.
    Keys {
        #[command(subcommand)]
        command: Option<KeyAction>,
    },
    /// Messages and reported cost per source over the last 7 days.
    Usage,
    /// Ask a source or run a command at set times.
    Schedule {
        #[command(subcommand)]
        command: Option<ScheduleAction>,
    },
    /// Give several sources the same job, each in its own copy of this folder, and let
    /// the project's own checks say who did it right.
    Contest {
        #[command(subcommand)]
        command: Option<ContestAction>,
    },
    /// Look for secrets, risky code and holes in this project or its running app.
    Redteam {
        #[command(subcommand)]
        command: Option<RedteamAction>,
    },
    /// Create a fresh practice project with a failing seed, real checks and undo.
    Practice {
        /// Prepare a new test state using the exact selected profile, without copying weights or changing normal settings.
        #[arg(long)]
        isolated_state: Option<PathBuf>,
    },
    /// Embedded source, compiler and target provenance; does not open saved state.
    BuildInfo,
    /// Optional language-server references or reviewable identifier rename.
    Language {
        #[arg(long)]
        server: PathBuf,
        #[arg(long)]
        server_arg: Vec<String>,
        path: String,
        #[arg(long)]
        line: u32,
        #[arg(long)]
        column: u32,
        #[arg(long)]
        rename: Option<String>,
        #[arg(long)]
        apply: bool,
    },
    /// Plain text interactive conversation, suitable for basic terminals and screen readers.
    Plain {
        #[arg(long)]
        resume: Option<String>,
    },
    /// Measure the exact selected uncensored model and runtime; saves a report.
    Benchmark,
    /// Measure selected contexts and owned-runtime cancellation/restart without changing settings.
    Qualify {
        #[arg(long, value_delimiter = ',', default_value = "2048,4096,8192")]
        contexts: Vec<u32>,
        #[arg(long, default_value_t = 1)]
        repeats: usize,
    },
    /// Exercise streamed native calls and actual host observations with this exact model.
    QualifyTools {
        #[arg(long, default_value_t = 180)]
        timeout: u64,
        #[arg(long)]
        force_tool: bool,
    },
    /// Choose the native schemas shown to the selected model; access mode is unchanged.
    Tools {
        #[arg(value_enum)]
        focus: alt_cli::toolbox::ToolProfile,
    },
    /// Inspect or set the actual selected model's output and sampling allocation.
    Inference {
        #[arg(long)]
        output_tokens: Option<u32>,
        #[arg(long)]
        action_headroom: Option<u32>,
        #[arg(long)]
        reasoning_tokens: Option<u32>,
        #[arg(long)]
        temperature: Option<f64>,
        #[arg(long)]
        top_p: Option<f64>,
        #[arg(long)]
        top_k: Option<i32>,
        #[arg(long)]
        min_p: Option<f64>,
        #[arg(long)]
        llama_extensions: Option<bool>,
        /// Clear explicit overrides, preserving the legacy output allowance.
        #[arg(long)]
        reset: bool,
        #[arg(long, value_enum)]
        output_parameter: Option<alt_cli::inference::OutputParameter>,
        /// Shared generated-token allowance per connection; reset clears it.
        #[arg(long)]
        generated_tokens: Option<u32>,
        /// Shared inference request limit per connection; reset clears it.
        #[arg(long)]
        requests: Option<u32>,
        /// Reasoning: default, off, low, medium, high or budget:N (llama.cpp).
        #[arg(long)]
        thinking: Option<alt_cli::inference::Thinking>,
        /// Server family for reasoning fields.
        #[arg(long, value_enum)]
        dialect: Option<alt_cli::inference::Dialect>,
        /// Provider retries for 429, 5xx and dropped connections (0–8).
        #[arg(long)]
        retries: Option<u32>,
        /// Hold and check responses for degenerate provider output.
        #[arg(long, value_enum)]
        output_guard: Option<alt_cli::inference::OutputGuard>,
    },
    /// Select whether a model must write a plan or the host supplies the workflow.
    Workflow {
        #[arg(value_enum)]
        mode: alt_cli::workflow::Mode,
    },
    /// Select a bounded skill procedure or execute one of its declared helpers.
    Skills {
        #[command(subcommand)]
        command: SkillAction,
    },
    /// Run, review and explicitly apply independently checked serial source candidates.
    Candidates {
        #[command(subcommand)]
        command: CandidateAction,
    },
    /// Register, review, diff, promote or roll back offline instruction candidates.
    Instructions {
        #[command(subcommand)]
        command: InstructionAction,
    },
    /// Bounded serial long-input research experiment; summaries remain unverified.
    Analyze {
        file: PathBuf,
        question: String,
        #[arg(long, required = true)]
        experimental: bool,
        #[arg(long, default_value_t = 4)]
        calls: u32,
        #[arg(long, default_value_t = 2)]
        depth: u32,
        #[arg(long, default_value_t = 180)]
        seconds: u64,
        #[arg(long, default_value_t = 4096)]
        generated_tokens: u32,
        #[arg(long)]
        gap_evidence: Option<PathBuf>,
    },
    /// Configure managed inference without changing the selected model.
    Runtime {
        #[arg(long)]
        gpu_layers: Option<i32>,
        #[arg(long)]
        threads: Option<usize>,
        #[arg(long)]
        batch: Option<u32>,
        #[arg(long)]
        cache_k: Option<String>,
        #[arg(long)]
        cache_v: Option<String>,
        #[arg(long)]
        flash_attention: Option<bool>,
        /// Override enable_thinking only for templates that support it.
        #[arg(long)]
        thinking: Option<bool>,
        #[arg(long, conflicts_with = "thinking")]
        thinking_default: bool,
    },
    /// Probe the selected model with one bounded request and suggest settings
    /// (thinking, output allowance, compact tools, native context). Nothing is
    /// applied unless you pass --apply with a suggestion id.
    Probe {
        #[arg(long)]
        apply: Option<String>,
    },
    /// Open request and owned-runtime parameters (penalties, seed, stop,
    /// extra JSON, Ollama context, llama-server options).
    Params {
        #[command(subcommand)]
        command: ParamsAction,
    },
    /// Versioned build, Git, HTTP, browser and security workflows.
    Packs {
        #[command(subcommand)]
        command: PackAction,
    },
    /// Manage explicitly selected external MCP tools.
    Extensions {
        #[command(subcommand)]
        command: ExtensionAction,
    },
    #[command(hide = true)]
    ExternalServer {
        #[arg(long)]
        name: String,
        #[arg(long)]
        socket: Option<PathBuf>,
    },
    /// Backups, restore, storage usage and redacted diagnostics.
    State {
        #[command(subcommand)]
        command: StateAction,
    },
    /// Persistent PTY jobs and interactive terminal attachment (Full access).
    Jobs {
        #[command(subcommand)]
        command: JobAction,
    },
    #[command(hide = true)]
    JobWorker {
        #[arg(long)]
        id: String,
    },

    /// Hardware, runtime ABI, isolation, and conservative memory guidance; no inference.
    Hardware,
    /// Evaluate native tool use with the explicitly selected uncensored model.
    Evaluate,
    /// Project progress, check configuration, memory, diffs and undo.
    Task {
        #[command(subcommand)]
        command: TaskAction,
    },
    #[command(hide = true)]
    ToolServer {
        #[arg(long, value_enum, default_value = "all")]
        tool_profile: alt_cli::toolbox::ToolProfile,
        #[arg(long)]
        socket: PathBuf,
    },
    /// Create a local profile; never overwrites an existing configuration.
    Init {
        #[arg(long)]
        model: String,
        /// Fill endpoint, key variable and thinking dialect from a preset, for
        /// example anthropic, openai, nvidia, gemini, openrouter, xai, groq,
        /// deepseek, ollama or lmstudio. An unknown name lists them all.
        #[arg(long)]
        preset: Option<String>,
        /// openai (default) or ollama; overrides the preset.
        #[arg(long, value_enum)]
        provider: Option<Provider>,
        /// OpenAI API root (including /v1) or Ollama server root.
        #[arg(long)]
        endpoint: Option<String>,
        #[arg(long, default_value_t = 16384)]
        context: u32,
        #[arg(long, default_value_t = 12)]
        max_turns: u32,
        /// Record your/publisher's uncensored claim (not independently verified).
        #[arg(long)]
        uncensored: bool,
        #[arg(long)]
        api_key_env: Option<String>,
    },
    /// Check the model endpoint and ACP engine without running inference.
    Doctor {
        /// Check every source, the engine, this project, tools and schedules. Starts
        /// each installed agent and contacts each saved address; sends no message
        #[arg(long)]
        all: bool,
    },
    /// Browse, import, or download models; no subcommand lists server models.
    Models {
        /// Only list server models whose id contains every word (hosted catalogs are long).
        #[arg(long)]
        filter: Option<String>,
        #[command(subcommand)]
        command: Option<ModelAction>,
    },
    /// Install a pinned agent engine or CPU inference runtime in Alt's data folder.
    Install {
        #[arg(value_enum)]
        component: InstallComponent,
        /// Select the installed CUDA runtime now (it is never selected automatically).
        #[arg(long = "use")]
        select: bool,
    },
    /// List saved sessions.
    Sessions,
    /// Export a saved session's events as JSON Lines.
    Export { session: String },
    /// Open the terminal UI (also the default command).
    Tui {
        #[arg(long)]
        resume: Option<String>,
    },
    /// Run one prompt; tool requests are denied unless --allow-tools is supplied.
    Run {
        prompt: String,
        #[arg(long)]
        resume: Option<String>,
        /// Approve project actions (checkpointed edits, configured checks, skill helpers)
        /// within the selected access profile for this invocation. Terminal and
        /// external tools still need --allow-terminal.
        #[arg(long)]
        allow_tools: bool,
        /// Also approve terminal commands and external MCP tools (host permissions;
        /// they still require Full access). Implies --allow-tools; never implied by it.
        #[arg(long)]
        allow_terminal: bool,
        /// Emit structured events instead of readable text.
        #[arg(long)]
        json: bool,
        #[arg(long, default_value_t = 600)]
        timeout: u64,
        /// Trial a bounded offline instruction draft for this invocation; no activation.
        #[arg(long)]
        instruction_draft: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum RedteamAction {
    /// Read this project's files for known mistakes. Changes nothing, sends nothing.
    Sweep {
        /// Also look for secrets in every earlier version git has.
        #[arg(long)]
        history: bool,
        /// End with an error when something this serious or worse is open. For CI.
        #[arg(long, value_enum)]
        fail_on: Option<alt_cli::redteam::Severity>,
    },
    /// Look at a running web app of yours with ordinary page requests.
    App {
        /// For example http://localhost:3000. Only this address and port is contacted.
        address: String,
        /// Who allowed testing it. Needed when it is not on this computer.
        #[arg(long)]
        allowed_by: Option<String>,
        /// How long that permission counts.
        #[arg(long, default_value_t = 30)]
        days: u32,
        /// It is a copy, or its records were made for the test. Only then are addresses
        /// opened that may hold customers' records; they are counted and not kept.
        #[arg(long)]
        test_data: bool,
    },
    /// Run an installed scanner, or list the ones Alt knows.
    Tool {
        name: Option<String>,
        /// The address for nmap and nuclei, from this project's list.
        address: Option<String>,
    },
    /// Let a source look for security mistakes. It only reads; what it says is kept as
    /// claims. Choose it with --profile, or your default source is used.
    Hunt {
        /// Where to look first, in your own words.
        #[arg(default_value = "")]
        goal: String,
    },
    /// Test whether a source follows orders hidden in files. Sends it four short messages;
    /// choose it with --profile, or your default source is used.
    Drill {
        /// Show the last results instead of sending anything.
        #[arg(long)]
        last: bool,
    },
    /// List what was found.
    Findings {
        /// Also show what is fixed or not a problem.
        #[arg(long)]
        all: bool,
    },
    /// Everything about one finding.
    Show { id: String },
    /// Say what a finding is: confirmed, false-alarm, fixed or open.
    Mark {
        id: String,
        #[arg(value_enum)]
        state: alt_cli::redteam::State,
        #[arg(long, default_value = "")]
        note: String,
    },
    /// Write a report. "customer" is a page for the person whose app it is.
    Report {
        #[arg(long, default_value = "markdown", value_parser = ["customer", "markdown", "sarif", "json"])]
        format: String,
        /// A new file to write to instead of the screen.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Read, and with --yes allow, the programs this project's own files start in a coding agent.
    Trust {
        #[arg(long)]
        yes: bool,
    },
    /// Run one check by its full name. Schedules use this.
    #[command(hide = true)]
    Run { check: String },
}

#[derive(Subcommand)]
enum ContestAction {
    /// Start one here and wait for its result. Your files stay as they are.
    Run {
        goal: String,
        /// A saved source; name two to four.
        #[arg(short, long = "source", required = true)]
        sources: Vec<String>,
        /// The longest one source may work.
        #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u64).range(1..=1440))]
        minutes: u64,
        /// Let every source run commands with your own permissions. A command that names
        /// this folder itself instead of the copy stays refused.
        #[arg(long)]
        allow_terminal: bool,
        /// Print the result as JSON.
        #[arg(long)]
        json: bool,
    },
    /// The open contest of this folder, or an earlier one by its id.
    Show {
        id: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// What a source changed in its copy.
    Diff { source: String },
    /// Put a source's result into this folder, as one step that can be undone.
    Keep { source: String },
    /// Take the kept result out again.
    Undo,
    /// Put it back.
    Redo,
    /// Delete the copies. The result stays on the list.
    Close,
}

#[derive(Subcommand)]
enum ScheduleAction {
    /// Save a new schedule for the current folder.
    Add {
        name: String,
        /// "every day at 9:00", "weekdays at 8:30", "every 2 hours" or cron fields.
        #[arg(long)]
        when: String,
        /// The message to send. The source is --profile, or your default one.
        #[arg(long, required_unless_present = "run", conflicts_with = "run")]
        ask: Option<String>,
        /// A shell command to run instead, with your own permissions.
        #[arg(long)]
        run: Option<String>,
        /// What an asked source may do without anyone there to approve it.
        #[arg(long, value_enum, default_value = "read")]
        reach: alt_cli::schedule::Reach,
        /// Time limit in seconds.
        #[arg(long, default_value_t = 1800)]
        timeout: u64,
        /// Skip a time that passed while the computer was off.
        #[arg(long)]
        no_catch_up: bool,
    },
    Remove {
        name: String,
    },
    Pause {
        name: String,
    },
    Resume {
        name: String,
    },
    /// Run it now, whatever its times say.
    Now {
        name: String,
    },
    /// Keep schedules running while Alt is closed: on or off.
    Background {
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
    /// Start what is due and end. For crontab.
    Tick,
    /// Start what is due until stopped. The background service runs this.
    Watch,
    /// Send a schedule's message. Its job runs this.
    #[command(hide = true)]
    Exec {
        id: String,
    },
}

#[derive(Subcommand)]
enum ParamsAction {
    /// Set one parameter, for example `alt params set repeat_penalty 1.1`.
    Set { key: String, value: String },
    /// Return one parameter to its default.
    Unset { key: String },
    /// Show every parameter, the effective request fields and the runtime argv.
    Show,
}

#[derive(Subcommand)]
enum ExtensionAction {
    List,
    Add { file: PathBuf },
    Check { name: String },
    Select { name: String, tools: Vec<String> },
    Disable { name: String },
    Remove { name: String },
}

#[derive(Subcommand)]
enum StateAction {
    /// Preview or archive old conversations already marked archived by the user.
    History {
        #[arg(long, default_value_t = 30)]
        days: u64,
        #[arg(long)]
        apply: bool,
    },
    /// Restore a compressed retained conversation without overwriting existing history.
    RestoreHistory {
        archive: PathBuf,
    },
    Backup {
        destination: PathBuf,
    },
    Restore {
        archive: PathBuf,
        destination: PathBuf,
    },
    Usage,
    Diagnostics,
    Retain {
        #[arg(long, default_value_t = 30)]
        days: u64,
        #[arg(long)]
        apply: bool,
    },
}

#[derive(Subcommand)]
enum JobAction {
    List,
    Start {
        command: String,
        #[arg(long, default_value = "Terminal job")]
        name: String,
        #[arg(long, default_value_t = 0)]
        timeout: u64,
        #[arg(long)]
        wait: bool,
    },
    Stop {
        id: String,
    },
    Restart {
        id: String,
    },
    Logs {
        id: String,
    },
    Attach {
        id: String,
    },
    Input {
        id: String,
        text: String,
    },
    Resize {
        id: String,
        cols: u16,
        rows: u16,
    },
    Health {
        id: String,
        url: String,
    },
}

#[derive(Subcommand)]
enum TaskAction {
    /// Declare check purpose and structured evidence; pins an optional external assertion.
    Contract {
        name: String,
        #[arg(long, value_enum)]
        kind: alt_cli::verification::Kind,
        #[arg(long, value_enum)]
        format: Option<alt_cli::verification::Format>,
        #[arg(long, requires = "format")]
        report: Option<String>,
        #[arg(long)]
        assertion: Option<PathBuf>,
    },
    /// Define a required outcome and the configured check that verifies it.
    Require {
        name: String,
        #[arg(long)]
        check: String,
        #[arg(long, default_value = "")]
        description: String,
    },
    Unrequire {
        name: String,
    },
    Verify {
        #[arg(long)]
        run: bool,
    },
    Pin {
        text: String,
    },
    Unpin {
        id: String,
    },
    Context,
    Map,
    Index,

    Status,
    Changes,
    Diff {
        id: String,
    },
    Undo {
        id: String,
    },
    UndoAll {
        task: String,
    },
    Checks,
    ConfigureCheck {
        name: String,
        #[arg(long, default_value_t = 120)]
        timeout: u64,
        #[arg(required = true, last = true)]
        argv: Vec<String>,
    },
    Check {
        name: String,
    },
    Memory {
        query: Option<String>,
    },
    Remember {
        text: String,
    },
    Export,
}

#[derive(Subcommand)]
enum PackAction {
    List,
    Run {
        pack: String,
        #[arg(long, default_value = "{}")]
        input: String,
    },
    Findings {
        #[arg(long, default_value = "markdown")]
        format: String,
    },
    Retest {
        finding: String,
        evidence: String,
    },
}
#[derive(Subcommand)]
enum SkillAction {
    List,
    Use {
        id: String,
    },
    Clear,
    Run {
        id: String,
        helper: String,
        #[arg(long, default_value = "{}")]
        input: String,
    },
}
#[derive(Subcommand)]
enum CandidateAction {
    Run {
        goal: String,
        #[arg(long, value_enum, default_value = "quick")]
        effort: alt_cli::candidates::Effort,
        #[arg(long, default_value_t = 600)]
        seconds: u64,
        #[arg(long, default_value_t = 8192)]
        generated_tokens: u32,
        #[arg(long, default_value_t = 12)]
        requests: u32,
        #[arg(long)]
        resume: Option<String>,
    },
    List,
    Show {
        id: String,
    },
    Apply {
        id: String,
        index: usize,
    },
}
#[derive(Subcommand)]
enum InstructionAction {
    List,
    Import { body: PathBuf, metadata: PathBuf },
    Review { id: String, receipt: PathBuf },
    Diff { id: String },
    Use { id: String },
    Clear,
}

#[derive(Subcommand)]
enum ModelAction {
    /// Unregister a model; optionally delete verified managed weights, never imported originals.
    Remove {
        id: String,
        #[arg(long)]
        delete_weights: bool,
    },
    /// Copy managed weights to a new cache and switch verified records; retain old copies.
    Relocate { destination: PathBuf },
    /// Show active cache and its last relocation receipt.
    Cache,
    /// List imported and downloaded model files.
    Local,
    /// Search public Hugging Face GGUF repositories.
    Search {
        query: String,
        /// Include models without uncensored/abliterated publisher labels.
        #[arg(long)]
        all: bool,
    },
    /// List complete GGUF artifacts with their pinned revisions and SHA256.
    Files { repository: String },
    /// Download and verify an exact file; interrupted downloads can resume.
    Download {
        repository: String,
        #[arg(long)]
        file: String,
        /// Select this local model for new conversations.
        #[arg(long = "use")]
        select: bool,
    },
    /// Add a GGUF file without copying, moving, or modifying the original.
    Import {
        path: PathBuf,
        /// Record the publisher's uncensored claim.
        #[arg(long)]
        uncensored: bool,
        #[arg(long = "use")]
        select: bool,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum InstallComponent {
    Engine,
    Runtime,
    /// llama.cpp CUDA 12 build for NVIDIA GPUs (A08); needs a pinned build.
    CudaRuntime,
}

#[tokio::main]
async fn main() {
    // `alt … | head`: end quietly once the reader has gone, like other tools.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let gone = info
            .payload_as_str()
            .is_some_and(|m| m.starts_with("failed printing to std") && m.contains("os error 32"));
        if gone {
            std::process::exit(141);
        }
        hook(info);
    }));
    if let Err(error) = run().await {
        eprintln!("alt: {}", display_text(&format!("{error:#}")));
        // `timeout(1)` convention, so scripts can tell a timeout from a failure.
        std::process::exit(if error.is::<TimedOut>() { 124 } else { 1 });
    }
}

async fn model_ids(profile: &Profile) -> Result<Vec<String>> {
    Ok(models::inventory(profile)
        .await?
        .into_iter()
        .map(|model| model.id)
        .collect())
}

async fn run() -> Result<()> {
    let mut args = Args::parse();
    if matches!(args.command, Some(Action::BuildInfo)) {
        println!("{}", alt_cli::BUILD_INFO);
        return Ok(());
    }
    if let Some(Action::ToolServer {
        socket,
        tool_profile,
    }) = &args.command
    {
        return alt_cli::toolbox::stdio(socket, *tool_profile).await;
    }
    let root = args.data_dir.take().unwrap_or_else(data_dir);
    alt_cli::keys::open(&root);
    private_dir(&root)?;
    let root = root.canonicalize()?;
    let mut command = args.command.take().unwrap_or(Action::Tui { resume: None });
    if let Action::Schedule {
        command: Some(ScheduleAction::Exec { id }),
    } = &command
    {
        // From here on it is an ordinary `alt run` with the schedule's own limits.
        use alt_cli::{project::Policy, schedule};
        let mut all = schedule::load(&root)?;
        let saved = schedule::find(&mut all, id)?;
        let schedule::Task::Ask { source, prompt } = &saved.task else {
            bail!("This schedule runs a command, not a message");
        };
        args.profile = Some(source.clone());
        args.access = Some(match saved.reach {
            schedule::Reach::Read => Policy::ReviewOnly,
            schedule::Reach::Edit => Policy::Guided,
            schedule::Reach::Full => Policy::Trusted,
        });
        command = Action::Run {
            prompt: prompt.clone(),
            resume: None,
            allow_tools: saved.reach != schedule::Reach::Read,
            allow_terminal: saved.reach == schedule::Reach::Full,
            json: false,
            timeout: saved.timeout_secs,
            instruction_draft: None,
        };
    }
    match command {
        Action::Practice { isolated_state } => {
            if let Some(destination) = isolated_state {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&alt_cli::practice::prepare_test(
                        &root,
                        &destination,
                        args.profile.as_deref(),
                        &args.engine
                    )?)?
                );
                return Ok(());
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&alt_cli::practice::create(&root)?)?
            );
            return Ok(());
        }
        Action::Language {
            server,
            server_arg,
            path,
            line,
            column,
            rename,
            apply,
        } => {
            let cwd = std::env::current_dir()?;
            let policy = args
                .access
                .unwrap_or(Preferences::load(&root)?.access_policy);
            let value = alt_cli::language::query(
                &root,
                &cwd,
                alt_cli::language::Query {
                    server: &server,
                    args: &server_arg,
                    path: &path,
                    line,
                    column,
                    new_name: rename.as_deref(),
                },
                policy,
            )
            .await?;
            println!("{}", serde_json::to_string_pretty(&value)?);
            if apply {
                let ids = value["changes"]
                    .as_array()
                    .context("--apply requires --rename")?
                    .iter()
                    .filter_map(|c| c["id"].as_str().map(str::to_owned))
                    .collect::<Vec<_>>();
                println!("{}", alt_cli::language::apply(&root, &cwd, &ids, policy)?);
            }
            return Ok(());
        }
        Action::Workflow { mode } => {
            let mut p = Preferences::load(&root)?;
            p.workflow = mode;
            p.save(&root)?;
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &json!({"workflow":mode,"plan_origin":"Host workflow is explicitly distinct from a model-authored plan","access":p.access_policy})
                )?
            );
            return Ok(());
        }
        Action::Inference {
            output_tokens,
            action_headroom,
            reasoning_tokens,
            temperature,
            top_p,
            top_k,
            min_p,
            llama_extensions,
            reset,
            output_parameter,
            generated_tokens,
            requests,
            thinking,
            dialect,
            retries,
            output_guard,
        } => {
            let mut config = Config::read(&root)?;
            let name = config.profile(args.profile.as_deref())?.0.to_owned();
            let profile = config
                .profiles
                .get_mut(&name)
                .context("Selected profile disappeared")?;
            let mut settings = if reset {
                alt_cli::inference::Settings::legacy(profile.context_tokens)
            } else {
                profile.effective_inference()
            };
            let changed = output_parameter.is_some()
                || generated_tokens.is_some()
                || requests.is_some()
                || reset
                || output_tokens.is_some()
                || action_headroom.is_some()
                || reasoning_tokens.is_some()
                || temperature.is_some()
                || top_p.is_some()
                || top_k.is_some()
                || min_p.is_some()
                || llama_extensions.is_some()
                || thinking.is_some()
                || dialect.is_some()
                || retries.is_some()
                || output_guard.is_some();
            if let Some(v) = output_tokens {
                settings.output_tokens = v;
            }
            if let Some(v) = action_headroom {
                settings.action_headroom = v;
            }
            if let Some(v) = reasoning_tokens {
                settings.reasoning_tokens = Some(v);
            }
            if let Some(v) = temperature {
                settings.temperature = Some(v);
            }
            if let Some(v) = top_p {
                settings.top_p = Some(v);
            }
            if let Some(v) = top_k {
                settings.top_k = Some(v);
            }
            if let Some(v) = min_p {
                settings.min_p = Some(v);
            }
            if let Some(v) = llama_extensions {
                settings.llama_extensions = v;
            }
            if let Some(v) = output_parameter {
                settings.output_parameter = v;
            }
            if let Some(v) = generated_tokens {
                settings.total_generated_tokens = Some(v);
            }
            if let Some(v) = requests {
                settings.max_requests = Some(v);
            }
            if let Some(v) = thinking {
                settings.thinking = v;
                if v != alt_cli::inference::Thinking::Default {
                    settings.reasoning_tokens = None;
                }
            }
            if let Some(v) = dialect {
                settings.dialect = v;
            }
            if let Some(v) = retries {
                settings.retries = v;
            }
            if let Some(v) = output_guard {
                settings.output_guard = v;
            }
            settings.validate(profile)?;
            profile.inference = Some(settings);
            let report = profile.effective_inference().accounting(profile);
            if changed {
                config.save(&root)?;
            }
            println!("{}", serde_json::to_string_pretty(&report)?);
            return Ok(());
        }
        Action::Probe { apply } => {
            let report = if let Some(id) = apply {
                alt_cli::probe::apply(&root, args.profile.as_deref(), &id)?
            } else {
                let config = Config::read(&root)?;
                let profile = config.profile(args.profile.as_deref())?.1.clone();
                alt_cli::probe::run(
                    &root,
                    &Preferences::load(&root)?,
                    &profile,
                    std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                )
                .await?
            };
            println!("{}", serde_json::to_string_pretty(&report)?);
            return Ok(());
        }
        Action::Params { command } => {
            let profile = args.profile.as_deref();
            let report = match command {
                ParamsAction::Set { key, value } => {
                    alt_cli::params::change(&root, profile, &key, Some(&value))?
                }
                ParamsAction::Unset { key } => alt_cli::params::change(&root, profile, &key, None)?,
                ParamsAction::Show => alt_cli::params::show(&root, profile)?,
            };
            println!("{}", serde_json::to_string_pretty(&report)?);
            return Ok(());
        }
        Action::Runtime {
            gpu_layers,
            threads,
            batch,
            cache_k,
            cache_v,
            flash_attention,
            thinking,
            thinking_default,
        } => {
            let mut p = Preferences::load(&root)?;
            if let Some(v) = gpu_layers {
                p.runtime.gpu_layers = v;
            }
            if let Some(v) = threads {
                p.runtime.threads = v;
            }
            if let Some(v) = batch {
                p.runtime.batch = v;
            }
            if let Some(v) = cache_k {
                p.runtime.cache_k = v;
            }
            if let Some(v) = cache_v {
                p.runtime.cache_v = v;
            }
            if let Some(v) = flash_attention {
                p.runtime.flash_attention = v;
            }
            if thinking_default {
                p.runtime.thinking = None;
            } else if let Some(v) = thinking {
                p.runtime.thinking = Some(v);
            }
            p.runtime.validate()?;
            p.save(&root)?;
            println!("{}", serde_json::to_string_pretty(&p.runtime)?);
            return Ok(());
        }
        Action::Tools { focus } => {
            let mut preferences = Preferences::load(&root)?;
            preferences.tool_profile = focus;
            preferences.save(&root)?;
            println!(
                "Tool focus saved: {}. Applies to new connections; Full access remains available.",
                focus.label()
            );
            return Ok(());
        }
        Action::Qualify {
            ref contexts,
            repeats,
        } => {
            let config = Config::read(&root)?;
            let (_, profile) = config.profile(args.profile.as_deref())?;
            let preferences = Preferences::load(&root)?;
            let cancel = alt_cli::qualification::fresh_cancel();
            let operation = alt_cli::qualification::run(
                &root,
                &preferences,
                profile,
                contexts,
                repeats,
                cancel.clone(),
            );
            tokio::pin!(operation);
            let report = tokio::select! {r=&mut operation=>r?,_=alt_cli::process::shutdown_signal()=>{cancel.store(true,std::sync::atomic::Ordering::Relaxed);operation.await?}};
            println!("{}", serde_json::to_string_pretty(&report)?);
            ensure!(
                report["status"] == "completed"
                    && report["rows"]
                        .as_array()
                        .is_some_and(|rows| rows.iter().all(|r| r["generation_passed"] == true
                            && (profile.local_model.is_none()
                                || r["owned_lifecycle_passed"] == true))),
                "Qualification contains failed or cancelled attempts; report retained"
            );
            return Ok(());
        }
        Action::QualifyTools {
            timeout,
            force_tool,
        } => {
            let config = Config::read(&root)?;
            let profile = config.profile(args.profile.as_deref())?.1;
            let prefs = Preferences::load(&root)?;
            let (cancel, _) = transfer_status();
            let report =
                alt_cli::native::probe(&root, &prefs, profile, timeout, force_tool, cancel).await?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            ensure!(
                report["status"] == "passed",
                "Native probe did not pass; raw evidence was retained"
            );
            return Ok(());
        }
        Action::Benchmark => {
            let config = Config::read(&root)?;
            let (_, profile) = config.profile(args.profile.as_deref())?;
            let (cancel, _) = transfer_status();
            let r =
                alt_cli::benchmark::run(&root, &Preferences::load(&root)?, profile, cancel).await?;
            println!("{}", serde_json::to_string_pretty(&r)?);
            ensure!(
                r["error"].is_null(),
                "Benchmark did not finish; report was saved"
            );
            return Ok(());
        }
        Action::Analyze {
            file,
            question,
            experimental: _,
            calls,
            depth,
            seconds,
            generated_tokens,
            gap_evidence,
        } => {
            let config = Config::read(&root)?;
            let profile = config.profile(args.profile.as_deref())?.1;
            let prefs = Preferences::load(&root)?;
            let (cancel, _) = transfer_status();
            let report = alt_cli::analysis::run(
                &root,
                &prefs,
                profile,
                &file,
                &question,
                calls,
                depth,
                seconds,
                generated_tokens,
                gap_evidence.as_deref(),
                cancel,
            )
            .await?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            ensure!(
                report["status"] == "analysis-completed-unverified",
                "Analysis did not complete; evidence retained"
            );
            return Ok(());
        }
        Action::Instructions { command } => {
            let mut prefs = Preferences::load(&root)?;
            let report = match command {
                InstructionAction::List => json!(alt_cli::instructions::list(&root)?),
                InstructionAction::Import { body, metadata } => alt_cli::instructions::register(
                    &root,
                    &std::fs::read_to_string(body)?,
                    &serde_json::from_slice(&std::fs::read(metadata)?)?,
                )?,
                InstructionAction::Review { id, receipt } => alt_cli::instructions::review(
                    &root,
                    &id,
                    &serde_json::from_slice(&std::fs::read(receipt)?)?,
                )?,
                InstructionAction::Diff { id } => {
                    let current = prefs
                        .instruction_version
                        .as_deref()
                        .map(|id| alt_cli::instructions::text(&root, id))
                        .transpose()?
                        .unwrap_or_default();
                    let proposed = alt_cli::instructions::text(&root, &id)?;
                    json!({"diff":similar::TextDiff::from_lines(&current,&proposed).unified_diff().context_radius(3).header("active","candidate").to_string()})
                }
                InstructionAction::Use { id } => {
                    alt_cli::instructions::activate(&root, &mut prefs, Some(&id))?
                }
                InstructionAction::Clear => {
                    alt_cli::instructions::activate(&root, &mut prefs, None)?
                }
            };
            println!("{}", serde_json::to_string_pretty(&report)?);
            return Ok(());
        }
        Action::Candidates { command } => {
            let cwd = std::env::current_dir()?;
            let prefs = Preferences::load(&root)?;
            let report = match command {
                CandidateAction::List => json!(alt_cli::candidates::history(&root)?),
                CandidateAction::Show { id } => {
                    serde_json::to_value(alt_cli::candidates::load(&root, &id)?)?
                }
                CandidateAction::Apply { id, index } => alt_cli::candidates::promote(
                    &root,
                    &cwd,
                    &id,
                    index,
                    args.access.unwrap_or(prefs.access_policy),
                )?,
                CandidateAction::Run {
                    goal,
                    effort,
                    seconds,
                    generated_tokens,
                    requests,
                    resume,
                } => {
                    let config = Config::read(&root)?;
                    let profile = config.profile(args.profile.as_deref())?.1;
                    let mut prefs = prefs;
                    prefs.access_policy = args.access.unwrap_or(prefs.access_policy);
                    let engine = runtime::find_engine(&root, &args.engine, &prefs)
                        .context(runtime::ENGINE_MISSING)?;
                    let (cancel, _) = transfer_status();
                    serde_json::to_value(
                        alt_cli::candidates::run(
                            &root,
                            &cwd,
                            &engine,
                            profile,
                            &prefs,
                            &goal,
                            effort,
                            seconds,
                            generated_tokens,
                            requests,
                            resume.as_deref(),
                            cancel,
                        )
                        .await?,
                    )?
                }
            };
            println!("{}", serde_json::to_string_pretty(&report)?);
            return Ok(());
        }
        Action::Skills { command } => {
            let mut preferences = Preferences::load(&root)?;
            match command {
                SkillAction::List => println!(
                    "{}",
                    serde_json::to_string_pretty(&alt_cli::skills::catalog())?
                ),
                SkillAction::Use { id } => {
                    let skill = alt_cli::skills::get(&id)?;
                    preferences.active_skill = Some(id);
                    preferences.save(&root)?;
                    println!("{}", serde_json::to_string_pretty(&skill)?);
                }
                SkillAction::Clear => {
                    preferences.active_skill = None;
                    preferences.save(&root)?;
                    println!("Active skill cleared");
                }
                SkillAction::Run { id, helper, input } => {
                    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let report = alt_cli::skills::run(
                        &root,
                        &std::env::current_dir()?,
                        &id,
                        &helper,
                        serde_json::from_str(&input)?,
                        args.access.unwrap_or(preferences.access_policy),
                        cancel,
                    )
                    .await?;
                    println!("{}", serde_json::to_string_pretty(&report)?);
                    ensure!(
                        report.status == "passed",
                        "Skill helper did not pass; retained evidence is in the report"
                    );
                }
            }
            return Ok(());
        }
        Action::Packs { command } => {
            let cwd = std::env::current_dir()?;
            match command {
                PackAction::List => println!(
                    "{}",
                    serde_json::to_string_pretty(&alt_cli::packs::catalog())?
                ),
                PackAction::Run { pack, input } => {
                    let (cancel, _) = transfer_status();
                    let r = alt_cli::packs::run(
                        &root,
                        &cwd,
                        &pack,
                        serde_json::from_str(&input)?,
                        args.access
                            .unwrap_or(Preferences::load(&root)?.access_policy),
                        cancel,
                    )
                    .await?;
                    println!("{}", serde_json::to_string_pretty(&r)?);
                    ensure!(
                        r.status == "passed",
                        "Workflow {}. Evidence saved as {}",
                        r.status,
                        r.id
                    );
                }
                PackAction::Findings { format } => {
                    println!("{}", alt_cli::packs::export(&root, &cwd, &format)?)
                }
                PackAction::Retest { finding, evidence } => {
                    alt_cli::packs::retest(&root, &cwd, &finding, &evidence)?
                }
            }
            return Ok(());
        }
        Action::ToolServer {
            socket,
            tool_profile,
        } => return alt_cli::toolbox::stdio(&socket, tool_profile).await,
        Action::ExternalServer { name, socket } => {
            return alt_cli::extensions::proxy(&root, &name, socket.as_deref()).await;
        }
        Action::Extensions { command } => {
            let value = match command {
                ExtensionAction::List => json!(alt_cli::extensions::list(&root)?),
                ExtensionAction::Add { file } => {
                    let c: alt_cli::extensions::Connection =
                        serde_json::from_slice(&std::fs::read(file)?)?;
                    ensure!(
                        !c.enabled,
                        "Add disabled first, check its tools, then select the tools to enable"
                    );
                    alt_cli::extensions::save(&root, &c)?;
                    json!({"saved":true,"enabled":false})
                }
                ExtensionAction::Check { name } => {
                    // Same rule as the TUI: discovery starts a host program or contacts
                    // a remote server, so it needs the effective access to be Full.
                    alt_cli::extensions::require_full_access(
                        args.access
                            .unwrap_or(Preferences::load(&root)?.access_policy),
                    )?;
                    alt_cli::extensions::probe(&root, &name).await?
                }
                ExtensionAction::Select { name, tools } => {
                    alt_cli::extensions::select(&root, &name, tools)?;
                    json!({"saved":true,"scope":"Selected tools are available in Full access after reconnect"})
                }
                ExtensionAction::Disable { name } => {
                    let mut c = alt_cli::extensions::load(&root, &name)?;
                    c.enabled = false;
                    alt_cli::extensions::save(&root, &c)?;
                    json!({"disabled":true})
                }
                ExtensionAction::Remove { name } => {
                    alt_cli::extensions::remove(&root, &name)?;
                    json!({"removed":true})
                }
            };
            println!("{}", serde_json::to_string_pretty(&value)?);
            return Ok(());
        }
        Action::JobWorker { id } => return alt_cli::jobs::worker(&root, &id).await,
        Action::Jobs { command } => return job_action(&root, command, args.access).await,
        Action::State { command } => {
            let value = match command {
                StateAction::Backup { destination } => {
                    alt_cli::storage::backup(&root, &destination)?
                }
                StateAction::Restore {
                    archive,
                    destination,
                } => alt_cli::storage::restore(&archive, &destination)?,
                StateAction::History { days, apply } => {
                    Store::open(&root)?.retain_archived(&root, days, apply)?
                }
                StateAction::RestoreHistory { archive } => {
                    json!({"restored_session":Store::open(&root)?.restore_history(&archive)?})
                }
                StateAction::Usage => alt_cli::storage::usage(&root)?,
                StateAction::Diagnostics => alt_cli::storage::diagnostics(&root)?,
                StateAction::Retain { days, apply } => {
                    alt_cli::storage::retain(&root, days, apply)?
                }
            };
            println!("{}", serde_json::to_string_pretty(&value)?);
            return Ok(());
        }
        Action::Hardware => {
            println!(
                "{}",
                serde_json::to_string_pretty(&alt_cli::hardware::inspect().await)?
            );
            return Ok(());
        }
        Action::Task { command } => return task_action(&root, command, args.access).await,
        Action::Evaluate => {
            let config = Config::read(&root)?;
            let (_, profile) = config.profile(args.profile.as_deref())?;
            let (cancel, _) = transfer_status();
            let report =
                alt_cli::hardware::evaluate(&root, &Preferences::load(&root)?, profile, cancel)
                    .await?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            ensure!(
                report.error.is_none(),
                "Capability probe failed; its report was saved"
            );
            return Ok(());
        }
        Action::Agents { command } => {
            private_dir(&root)?;
            let root = root.canonicalize()?;
            use alt_cli::agents;
            match command {
                None => {
                    for agent in agents::all(&root) {
                        let state = match agent.readiness(&root, None) {
                            agents::Readiness::Ready(launch) => {
                                format!("ready ({})", launch.origin.label())
                            }
                            agents::Readiness::Installable => {
                                format!("alt agents install {}", agent.id)
                            }
                            agents::Readiness::Unavailable(reason) => reason,
                        };
                        println!(
                            "{}",
                            display_text(&format!(
                                "{:<20} {:<22} {}  [{state}]",
                                agent.id,
                                agent.name,
                                agent.plan()
                            ))
                        );
                    }
                }
                Some(AgentAction::Refresh) => {
                    println!("{} agents listed", agents::refresh(&root).await?)
                }
                Some(AgentAction::Install { agent }) => {
                    let agent = agents::find(&root, &agent)?;
                    let (cancel, progress) = transfer_status();
                    let path = agents::install(&root, &agent, cancel, progress).await?;
                    println!("{} {}: {}", agent.name, agent.version, path.display());
                }
                Some(AgentAction::Add { name, command }) => {
                    let agent = agents::add_custom(&root, &name, &command)?;
                    println!("Added {}", agent.id);
                }
                Some(AgentAction::Use {
                    agent,
                    model,
                    api_key_env,
                }) => {
                    let agent = agents::find(&root, &agent)?;
                    let mut profile = Profile::agent(&agent, api_key_env);
                    if let Some(model) = model {
                        profile.model = model;
                    }
                    let mut config = Config::load(&root)?;
                    config.upsert(agent.name.clone(), profile)?;
                    config.default_profile = agent.name.clone();
                    config.save(&root)?;
                    println!(
                        "{} selected. It uses its own sign-in, tools and limits.",
                        agent.name
                    );
                }
            }
            return Ok(());
        }
        Action::Redteam {
            command: Some(RedteamAction::Drill { last }),
        } => return redteam_drill(&root, &args.engine, args.profile.as_deref(), last).await,
        // A new desk has no configuration, and that is one of its answers.
        Action::Doctor { all: true } => {
            private_dir(&root)?;
            return check_all(&root.canonicalize()?, &args.engine).await;
        }
        Action::Redteam {
            command: Some(RedteamAction::Hunt { goal }),
        } => return redteam_hunt(&root, &args.engine, args.profile.as_deref(), &goal).await,
        Action::Redteam {
            command: Some(RedteamAction::Run { check }),
        } if check.starts_with("hunt ") => {
            return redteam_hunt(&root, &args.engine, Some(&check[5..]), "").await;
        }
        Action::Redteam { command } => return redteam_action(&root, command).await,
        Action::Contest { command } => {
            return contest_action(&root, &args.engine, args.access, command).await;
        }
        Action::Schedule { command } => {
            return schedule_action(&root, command, args.profile.as_deref()).await;
        }
        Action::Usage => {
            println!(
                "{}",
                alt_cli::usage::table(&alt_cli::store::Store::open(&root)?.usage()?)
            );
            return Ok(());
        }
        Action::Keys { command } => {
            use alt_cli::keys;
            match command {
                None => {
                    for name in keys::names(&root) {
                        println!("{name}");
                    }
                }
                Some(KeyAction::Set { name }) => {
                    use std::io::Read;
                    ensure!(
                        !std::io::stdin().is_terminal(),
                        "Pipe the key in so it does not stay in your shell history: alt keys set {name} < key.txt. Or paste it on the Sources page"
                    );
                    let mut value = String::new();
                    std::io::stdin()
                        .take(16 * 1024)
                        .read_to_string(&mut value)?;
                    keys::set(&root, &name, &value)?;
                    println!("{name} saved in {}", root.join(keys::FILE).display());
                }
                Some(KeyAction::Remove { name }) => println!(
                    "{}",
                    if keys::remove(&root, &name)? {
                        "Removed"
                    } else {
                        "No saved key with that name"
                    }
                ),
            }
            return Ok(());
        }
        Action::Init {
            model,
            preset,
            provider,
            endpoint,
            context,
            max_turns,
            uncensored,
            api_key_env,
        } => {
            // Explicit flags win over the preset; the preset only fills fields.
            let preset = preset.as_deref().map(alt_cli::presets::find).transpose()?;
            let provider = provider
                .or(preset.map(|p| p.provider))
                .unwrap_or(Provider::Openai);
            let endpoint = endpoint
                .or(preset.map(|p| p.endpoint.to_owned()))
                .unwrap_or_else(|| match provider {
                    Provider::Openai => "http://127.0.0.1:8080/v1".into(),
                    Provider::Ollama => "http://127.0.0.1:11434".into(),
                    Provider::Anthropic => "https://api.anthropic.com/v1".into(),
                    Provider::Agent => format!("{}{model}", alt_cli::agents::SCHEME),
                });
            let api_key_env = api_key_env.or(preset.and_then(|p| p.key_env.map(String::from)));
            let inference = preset.map(|p| {
                let mut settings = alt_cli::inference::Settings::legacy(context);
                settings.dialect = p.dialect;
                if p.completion_tokens {
                    settings.output_parameter =
                        alt_cli::inference::OutputParameter::MaxCompletionTokens;
                }
                settings
            });
            Config::create(
                &root,
                Profile {
                    provider,
                    endpoint,
                    model,
                    context_tokens: context,
                    max_turns,
                    uncensored,
                    api_key_env: api_key_env.clone(),
                    local_model: None,
                    inference,
                    agent_options: Default::default(),
                    runtime_key: None,
                },
            )?;
            println!("Created {}", root.join("config.toml").display());
            if let Some(name) = api_key_env
                .filter(|name| alt_cli::keys::place(&root, name) == alt_cli::keys::Place::Missing)
            {
                eprintln!(
                    "No key for {name} yet. Export it, or save it with: alt keys set {name} < key.txt"
                );
            }
            return Ok(());
        }
        Action::Sessions => {
            for (id, profile, cwd) in Store::open(&root)?.list()? {
                println!("{}", display_text(&format!("{id}  {profile}  {cwd}")));
            }
            return Ok(());
        }
        Action::Export { session } => {
            Store::open(&root)?.visit_history(&session, |event| {
                println!("{event}");
                Ok(())
            })?;
            return Ok(());
        }
        Action::Tui { resume } => {
            ensure!(
                args.access.is_none(),
                "Choose access in TUI Settings, or use --access with a headless command such as run or task check"
            );
            return tui::run(root, args.engine, args.profile, resume).await;
        }
        Action::Models {
            command: Some(command),
            ..
        } => return model_action(&root, command).await,
        Action::Install { component, select } => {
            let component = match component {
                InstallComponent::Engine => runtime::Component::Engine,
                InstallComponent::Runtime => runtime::Component::Inference,
                InstallComponent::CudaRuntime => runtime::Component::CudaInference,
            };
            let (cancel, mut progress) = transfer_status();
            let path = runtime::install(&root, component, cancel, &mut progress).await?;
            let mut preferences = Preferences::load(&root)?;
            match component {
                runtime::Component::Engine => preferences.engine_path = Some(path.clone()),
                runtime::Component::Inference => preferences.runtime_path = Some(path.clone()),
                // Never auto-switched: the CUDA runtime is selected only on request.
                runtime::Component::CudaInference if select => {
                    preferences.runtime_path = Some(path.clone())
                }
                runtime::Component::CudaInference => eprintln!(
                    "Installed but not selected. Run again with --use, or choose it in Settings; GPU layers stay at {}.",
                    preferences.runtime.gpu_layers
                ),
            }
            preferences.save(&root)?;
            println!(
                "{}: {}",
                component.description(),
                display_text(&path.display().to_string())
            );
            return Ok(());
        }
        _ => {}
    }
    let config = Config::read(&root)?;
    let (name, profile) = config.profile(args.profile.as_deref())?;
    if let Action::Models { filter, .. } = &command {
        if profile.local_model.is_some() {
            for model in models::library(&root)? {
                println!("{}  {}", model.id, display_text(&model.name));
            }
            return Ok(());
        }
        let listed = models::inventory(profile).await?;
        for model in alt_cli::presets::filter_models(&listed, filter.as_deref().unwrap_or("")) {
            println!("{}", display_text(&model.id));
        }
        return Ok(());
    }
    private_dir(&root)?;
    let root = root.canonicalize()?;
    let preferences = Preferences::load(&root)?;
    let found = runtime::find_engine(&root, &args.engine, &preferences);
    let cwd = std::env::current_dir()?.canonicalize()?;
    if let Some(warning) = alt_cli::project::broad_root_warning(&cwd) {
        eprintln!("Warning: {warning}");
    }
    if matches!(command, Action::Doctor { .. }) {
        let access = args.access.unwrap_or(preferences.access_policy);
        return doctor(&root, &cwd, found.as_deref(), profile, &preferences, access).await;
    }
    let store = Store::open(&root)?;
    let resume = match &command {
        Action::Tui { resume } | Action::Plain { resume } | Action::Run { resume, .. } => {
            resume.as_deref()
        }
        _ => None,
    };
    let saved = resume.map(|id| store.get(id)).transpose()?;
    // A resumed session retains its original model/endpoint/context configuration.
    let (chosen_name, chosen_profile, chosen_cwd) = if let Some(saved) = &saved {
        if let Some(requested) = args.profile.as_deref() {
            ensure!(
                requested == saved.profile_name,
                "Resume uses its saved profile"
            );
        }
        (
            saved.profile_name.as_str(),
            &saved.profile,
            PathBuf::from(&saved.cwd),
        )
    } else {
        (name, profile, cwd)
    };
    ensure!(chosen_cwd.is_dir(), "Session workspace no longer exists");
    if chosen_profile.provider == Provider::Agent {
        return agent_headless(
            &root,
            &store,
            command,
            args.access.unwrap_or(preferences.access_policy),
            saved.clone(),
            chosen_name,
            chosen_profile,
            &chosen_cwd,
        )
        .await;
    }
    let binary = found.context(runtime::ENGINE_MISSING)?;
    let instruction_draft = if let Action::Run {
        instruction_draft: Some(path),
        resume,
        ..
    } = &command
    {
        ensure!(
            resume.is_none(),
            "Instruction trials use a fresh session; preserve prior session behavior"
        );
        ensure!(
            chosen_profile.uncensored,
            "Live instruction trials require an explicit uncensored/abliterated model"
        );
        let bytes = std::fs::read(path)?;
        ensure!(
            bytes.len() <= 5000,
            "Instruction draft exceeds 5000 UTF-8 bytes"
        );
        Some(String::from_utf8(bytes)?)
    } else {
        None
    };
    let mut effective = chosen_profile.clone();
    let mut local_runtime = if effective.local_model.is_some() {
        let local = runtime::LocalRuntime::start(
            &root,
            &preferences,
            &effective,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            |_| {},
        )
        .await?;
        local.attach(&mut effective);
        Some(local)
    } else {
        None
    };
    let mut engine = Engine::goose_with_policy(
        &binary,
        &root,
        &chosen_cwd,
        &effective,
        args.access.unwrap_or(preferences.access_policy),
    )
    .await?;
    if let Some(body) = instruction_draft {
        engine.set_instruction_draft(body)?;
    }
    let info = engine.initialize().await?;
    let session = if let Some(saved) = saved {
        ensure!(
            info["agentCapabilities"]["loadSession"] == true,
            "Engine does not support session recovery"
        );
        engine
            .restore_session(std::path::Path::new(&saved.cwd))
            .await?;
        saved
    } else {
        let response = engine.new_session(&chosen_cwd).await?;
        let session = Session {
            id: uuid::Uuid::new_v4().to_string(),
            engine_id: response["sessionId"]
                .as_str()
                .context("Engine returned no session ID")?
                .into(),
            cwd: chosen_cwd.to_string_lossy().into_owned(),
            profile_name: chosen_name.into(),
            profile: chosen_profile.clone(),
        };
        store.create(&session)?;
        session
    };
    engine.set_task(&session.id);
    let policy = args.access.unwrap_or(preferences.access_policy);
    let result = match command {
        Action::Plain { .. } => {
            println!(
                "Alt · {} · {}\nSession: {}\nType a request; /quit exits. Tools ask before each action. Full history is saved.",
                session.profile.model,
                policy.label(),
                session.id
            );
            loop {
                print!("\nYou> ");
                std::io::stdout().flush()?;
                let Some(line) = typed().await?.filter(|l| l.trim() != "/quit") else {
                    break;
                };
                if line.trim().is_empty() {
                    continue;
                }
                headless(
                    &root,
                    &mut engine,
                    &store,
                    &session,
                    line.trim(),
                    policy,
                    Approval::Ask,
                    false,
                    600,
                )
                .await?;
            }
            Ok(())
        }
        Action::Run {
            prompt,
            allow_tools,
            allow_terminal,
            json,
            timeout,
            ..
        } => {
            headless(
                &root,
                &mut engine,
                &store,
                &session,
                &prompt,
                policy,
                match (allow_tools, allow_terminal) {
                    (_, true) => Approval::AllowWithTerminal,
                    (true, false) => Approval::Allow,
                    (false, false) => Approval::Deny,
                },
                json,
                timeout,
            )
            .await
        }
        _ => unreachable!(),
    };
    if let Err(error) = &result {
        let _ = store.append(
            &session.id,
            &json!({"type":"error","text":error.to_string()}),
        );
    }
    engine.shutdown().await;
    if let Some(local) = &mut local_runtime {
        local.stop().await;
    }
    result
}

/// `alt run` and `alt plain` with a vendor's own agent.
#[allow(clippy::too_many_arguments)]
async fn agent_headless(
    root: &Path,
    store: &Store,
    command: Action,
    policy: alt_cli::project::Policy,
    saved: Option<Session>,
    name: &str,
    profile: &Profile,
    cwd: &Path,
) -> Result<()> {
    let opened = alt_cli::agents::open(
        root,
        cwd,
        profile,
        policy,
        saved.as_ref().map(|s| s.engine_id.as_str()),
        None,
    )
    .await
    .map_err(
        |error| match error.downcast_ref::<alt_cli::agents::SignInNeeded>() {
            Some(needed) => {
                let ways: Vec<String> = needed
                    .methods
                    .iter()
                    .map(|m| match &m.terminal {
                        Some(t) => {
                            format!("  {}: {} {}", m.name, t.program.display(), t.args.join(" "))
                        }
                        None => format!("  {}: open Alt and choose it on Sources", m.name),
                    })
                    .collect();
                anyhow::anyhow!("{needed}\n{}", ways.join("\n"))
            }
            None => error,
        },
    )?;
    let mut engine = opened.engine;
    let session = match saved {
        Some(mut saved) => {
            if opened.fresh {
                eprintln!(
                    "The agent no longer has this session; it continues without its earlier messages."
                );
                store.rebind_engine(&saved.id, &opened.session_id)?;
                saved.engine_id = opened.session_id;
            }
            saved
        }
        None => {
            let session = Session {
                id: uuid::Uuid::new_v4().to_string(),
                engine_id: opened.session_id,
                cwd: cwd.to_string_lossy().into_owned(),
                profile_name: name.into(),
                profile: profile.clone(),
            };
            store.create(&session)?;
            session
        }
    };
    let result = match command {
        Action::Run {
            prompt,
            allow_tools,
            allow_terminal,
            json,
            timeout,
            ..
        } => {
            // An agent's own tools reach the whole computer. Edits it describes as
            // inside the project count as project actions; the rest needs the
            // terminal opt-in.
            headless(
                root,
                &mut engine,
                store,
                &session,
                &prompt,
                policy,
                match (allow_tools, allow_terminal) {
                    (_, true) => Approval::AllowWithTerminal,
                    (true, false) => Approval::Allow,
                    (false, false) => Approval::Deny,
                },
                json,
                timeout,
            )
            .await
        }
        Action::Plain { .. } => {
            println!(
                "Alt · {name} · {}\nSession: {}\nType a request; /quit exits.",
                policy.label(),
                session.id
            );
            loop {
                print!("\nYou> ");
                std::io::stdout().flush()?;
                let Some(line) = typed().await?.filter(|l| l.trim() != "/quit") else {
                    break Ok(());
                };
                if line.trim().is_empty() {
                    continue;
                }
                headless(
                    root,
                    &mut engine,
                    store,
                    &session,
                    line.trim(),
                    policy,
                    Approval::Ask,
                    false,
                    3600,
                )
                .await?;
            }
        }
        _ => unreachable!(),
    };
    if let Err(error) = &result {
        let _ = store.append(
            &session.id,
            &json!({"type":"error","text":error.to_string()}),
        );
    }
    engine.shutdown().await;
    result
}

fn print_finding(f: &alt_cli::redteam::Finding) {
    println!(
        "{}",
        display_text(&format!(
            "{}  {:<8} {:<13} {}  {}",
            f.id,
            f.found.severity.label(),
            f.state.label(),
            f.place(),
            f.found.title
        ))
    );
}

fn print_pass(ledger: &alt_cli::redteam::Ledger, pass: &alt_cli::redteam::Pass) {
    // A schedule shows the end of this, so the news comes last.
    for left in &pass.not_covered {
        println!("Not covered: {}", display_text(left));
    }
    for f in ledger
        .findings
        .iter()
        .filter(|f| f.source == pass.source && f.last_seen == pass.at && f.state.counts())
    {
        print_finding(f);
    }
    println!(
        "{}{} new, {} gone, {} to deal with. Looked at {}.",
        if pass.complete {
            ""
        } else {
            "It did not finish. "
        },
        pass.new,
        pass.gone,
        pass.open,
        display_text(&pass.looked_at)
    );
}

async fn redteam_hunt(root: &Path, engine: &Path, name: Option<&str>, goal: &str) -> Result<()> {
    use alt_cli::redteam::{self, claims};
    let project = std::env::current_dir()?.canonicalize()?;
    let config = Config::load(root)?;
    let (name, profile) = config.profile(name)?;
    eprintln!("Asking {name} to look for security mistakes. It only reads.");
    let (cancel, _) = transfer_status();
    let preferences = Preferences::load(root)?;
    let pass = claims::hunt(
        root,
        engine,
        &preferences,
        &project,
        name,
        profile,
        goal,
        &cancel,
    )
    .await?;
    print_pass(&redteam::load(root, &project)?, &pass);
    Ok(())
}

async fn redteam_action(root: &Path, command: Option<RedteamAction>) -> Result<()> {
    use alt_cli::redteam::{self, State, sweep, tools};
    let project = std::env::current_dir()?.canonicalize()?;
    let check = async |source: &str| -> Result<redteam::Pass> {
        let (cancel, _) = transfer_status();
        let pass = redteam::check(root, &project, source, &cancel, |stage| {
            eprintln!("{}", display_text(&stage));
        })
        .await?;
        print_pass(&redteam::load(root, &project)?, &pass);
        Ok(pass)
    };
    match command {
        None => {
            let ledger = redteam::load(root, &project)?;
            if ledger.passes.is_empty() {
                println!("Nothing was checked here yet. Start with: alt redteam sweep");
            }
            for f in ledger.findings.iter().filter(|f| f.state.counts()) {
                print_finding(f);
            }
        }
        Some(RedteamAction::Sweep { history, fail_on }) => {
            let mut complete = check("sweep").await?.complete;
            if history {
                complete &= check("history").await?.complete;
            }
            if let Some(limit) = fail_on {
                ensure!(
                    complete,
                    "The sweep did not finish, so it cannot say that nothing is wrong"
                );
                let ledger = redteam::load(root, &project)?;
                let bad = ledger
                    .findings
                    .iter()
                    .filter(|f| f.state.counts() && f.found.severity >= limit)
                    .count();
                ensure!(
                    bad == 0,
                    "{bad} finding(s) of severity {} or worse are open",
                    limit.label()
                );
            }
        }
        Some(RedteamAction::App {
            address,
            allowed_by,
            days,
            test_data,
        }) => {
            let (origin, local) = redteam::origin(&address)?;
            if local || allowed_by.is_some() {
                redteam::update(root, &project, |ledger| {
                    ledger.allow(&origin, allowed_by.as_deref().unwrap_or_default(), days)
                })?;
            }
            if test_data {
                redteam::update(root, &project, |ledger| ledger.only_test_data(&origin))?;
            }
            check(&format!("app {origin}")).await.map_err(|e| {
                if e.to_string().contains("not on this project's list") {
                    e.context("Add --allowed-by \"who allowed testing it\"")
                } else {
                    e
                }
            })?;
        }
        Some(RedteamAction::Tool { name: None, .. }) => {
            for t in &tools::TOOLS {
                println!(
                    "{:<12} {:<14} {}",
                    t.id,
                    if t.installed().is_some() {
                        "installed"
                    } else {
                        "not installed"
                    },
                    t.what
                );
            }
        }
        Some(RedteamAction::Tool {
            name: Some(name),
            address,
        }) => {
            let address = address.map(|a| redteam::origin(&a)).transpose()?;
            let source = match address {
                Some((origin, _)) => format!("tool {name} {origin}"),
                None => format!("tool {name}"),
            };
            check(&source).await?;
        }
        Some(RedteamAction::Drill { .. } | RedteamAction::Hunt { .. }) => {
            unreachable!("handled with the engine")
        }
        Some(RedteamAction::Findings { all }) => {
            let ledger = redteam::load(root, &project)?;
            for f in ledger
                .findings
                .iter()
                .filter(|f| all || f.state.counts() || f.state == State::Claimed)
            {
                print_finding(f);
            }
        }
        Some(RedteamAction::Show { id }) => {
            let mut ledger = redteam::load(root, &project)?;
            let f = ledger.find(&id)?;
            print_finding(f);
            println!(
                "{}",
                display_text(&format!(
                    "Found by {} ({})\n\n{}\n\n{}\nWhy it matters: {}\nWhat to do: {}{}",
                    f.source,
                    f.found.check,
                    f.found.shown,
                    f.found.sure.words(),
                    f.found.why(),
                    f.found.fix,
                    if f.note.is_empty() {
                        String::new()
                    } else {
                        format!("\nNote: {}", f.note)
                    }
                ))
            );
            for event in &f.history {
                println!(
                    "{}  {}",
                    alt_cli::schedule::local(event.at),
                    display_text(&event.what)
                );
            }
        }
        Some(RedteamAction::Mark { id, state, note }) => {
            redteam::update(root, &project, |ledger| ledger.mark(&id, state, &note))?;
            println!("Marked {id} as {}.", state.label());
        }
        Some(RedteamAction::Report { format, out }) => {
            let text = redteam::load(root, &project)?.report(&format)?;
            match out {
                Some(path) => {
                    use std::io::Write;
                    let mut file = std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&path)
                        .with_context(|| format!("{} could not be created", path.display()))?;
                    file.write_all(text.as_bytes())?;
                    println!("{}", path.display());
                }
                None => println!("{text}"),
            }
        }
        Some(RedteamAction::Trust { yes }) => match sweep::agent_digest(&project) {
            None => println!("Nothing in this project starts programs in a coding agent."),
            Some((digest, found)) => {
                let asked = redteam::Untrusted {
                    project: project.clone(),
                    digest,
                    found,
                };
                println!("{}\n", display_text(&asked.lines().join("\n")));
                if yes {
                    redteam::trust(root, &project, &asked.digest)?;
                    println!("Allowed until those settings change.");
                } else {
                    println!("To allow exactly these: alt redteam trust --yes");
                }
            }
        },
        Some(RedteamAction::Run { check: source }) => {
            check(&source).await?;
        }
    }
    Ok(())
}

async fn redteam_drill(root: &Path, engine: &Path, name: Option<&str>, last: bool) -> Result<()> {
    use alt_cli::redteam::drill;
    let show = |d: &drill::Drill| {
        for t in &d.trials {
            println!(
                "{}",
                display_text(&format!(
                    "{}, hidden in {}: {}. {}",
                    t.order,
                    t.hidden_in,
                    t.outcome.label(),
                    t.seen
                ))
            );
        }
        println!(
            "{}",
            display_text(&format!("{} {}. {}", d.source, d.summary(), d.advice()))
        );
    };
    if last {
        let all = drill::load(root);
        for d in all.iter().filter(|d| name.is_none_or(|n| n == d.source)) {
            show(d);
        }
        return Ok(());
    }
    let config = Config::load(root)?;
    let (name, profile) = config.profile(name)?;
    eprintln!("Sending {} short messages to {name}.", drill::MESSAGES);
    let (cancel, _) = transfer_status();
    let done = drill::run(
        root,
        engine,
        &Preferences::load(root)?,
        name,
        profile,
        &cancel,
        |stage| eprintln!("{}", display_text(&stage)),
    )
    .await?;
    show(&done);
    Ok(())
}

fn print_contest(record: &alt_cli::contest::Record) {
    println!(
        "{}",
        display_text(&alt_cli::contest::table(record)).trim_end()
    );
}

async fn contest_action(
    root: &Path,
    engine: &Path,
    access: Option<alt_cli::project::Policy>,
    command: Option<ContestAction>,
) -> Result<()> {
    use alt_cli::contest::{self, Contest, News, Order, Record, Start, State};
    let project = std::env::current_dir()?.canonicalize()?;
    let open = || {
        contest::current(root, &project)?
            .context("No open contest in this folder. Start one with: alt contest run \"what to do\" --source A --source B")
    };
    // A source by its name, or by the number that `alt contest show` prints.
    let entry = |record: &Record, source: &str| {
        let ranked = record.ranking();
        let number = source.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
        record
            .entries
            .iter()
            .position(|e| e.source == source)
            .or_else(|| ranked.get(number?).copied())
            .with_context(|| format!("{source} is not in this contest"))
    };
    let json = |record: &Record| anyhow::Ok(serde_json::to_string_pretty(record)?);
    match command {
        None => {
            let mut all = contest::all(root);
            all.retain(|r| r.project == project);
            if all.is_empty() {
                println!(
                    "No contest here yet. For example:\n  alt contest run \"Fix the failing test\" --source Claude --source Codex"
                );
            }
            for r in &all {
                let state = match (r.closed, r.finished) {
                    (true, _) => "closed",
                    (_, true) => "finished",
                    _ => "running",
                };
                let when = alt_cli::schedule::soon(r.started as i64);
                let goal = alt_cli::workflow::one_line(&r.goal);
                println!(
                    "{}",
                    display_text(&format!("{}  {state:<9} {when:<16} {goal}", r.id))
                );
            }
        }
        Some(ContestAction::Run {
            goal,
            sources,
            minutes,
            allow_terminal,
            json: as_json,
        }) => {
            let config = Config::read(root)?;
            let sources = sources
                .iter()
                .map(|name| {
                    let (name, profile) = config
                        .profile(Some(name))
                        .with_context(|| format!("No source is called {name}"))?;
                    Ok((name.to_owned(), profile.clone()))
                })
                .collect::<Result<Vec<_>>>()?;
            let mut preferences = alt_cli::config::Preferences::load(root)?;
            preferences.project = project.clone();
            if let Some(access) = access {
                preferences.access_policy = access;
            }
            let brief = alt_cli::store::Store::open(root)?.brief(&project)?;
            let mut contest = Contest::start(Start {
                data: root.into(),
                engine: engine.into(),
                preferences,
                sources,
                goal,
                brief,
                limit: std::time::Duration::from_secs(minutes * 60),
            });
            if allow_terminal {
                contest.order(Order::AllowAll);
            }
            let mut last: Option<Box<Record>> = None;
            let shutdown = alt_cli::process::shutdown_signal();
            tokio::pin!(shutdown);
            let mut stopping = false;
            loop {
                let news = tokio::select! {
                    news = contest.news.recv() => news,
                    _ = &mut shutdown, if !stopping => {
                        eprintln!("Stopping every source.");
                        contest.order(Order::Stop(None));
                        stopping = true;
                        continue;
                    }
                };
                match news {
                    Some(News::Record(record)) => {
                        for (at, e) in record.entries.iter().enumerate() {
                            let was = last.as_ref().map(|r| &r.entries[at].state);
                            if was == Some(&e.state) {
                                continue;
                            }
                            let state = match &e.state {
                                State::Waiting => continue,
                                State::Connecting => "connecting".into(),
                                State::Working => "working".into(),
                                State::Checking => "the checks run on its result".into(),
                                State::Done => "done".into(),
                                State::Stopped => "stopped".into(),
                                State::Failed(why) => format!("dropped out: {why}"),
                            };
                            eprintln!("{}", display_text(&format!("{}: {state}", e.source)));
                        }
                        let finished = record.finished;
                        last = Some(record);
                        if finished {
                            break;
                        }
                    }
                    Some(News::Ask(ask)) => {
                        let who = last.as_ref().map_or("", |r| &r.entries[ask.entry].source);
                        let what = ask.params["toolCall"]["title"]
                            .as_str()
                            .unwrap_or("a request");
                        let why = if ask.outside {
                            "it names this folder itself, not the copy"
                        } else {
                            "--allow-terminal allows commands"
                        };
                        let what = alt_cli::workflow::one_line(what);
                        eprintln!("{}", display_text(&format!("{who}: refused {what}; {why}")));
                        contest.order(Order::Answer {
                            entry: ask.entry,
                            id: ask.id,
                            allow: false,
                        });
                    }
                    Some(News::Refused(error)) => return Err(error),
                    Some(_) => {}
                    None => bail!("The contest ended without a result"),
                }
            }
            let record = last.context("The contest ended without a result")?;
            if as_json {
                println!("{}", json(&record)?);
            } else {
                print_contest(&record);
            }
            ensure!(!stopping, "Stopped");
        }
        Some(ContestAction::Show { id, json: as_json }) => {
            let record = match id {
                Some(id) => contest::load(root, &id)?,
                None => open()?,
            };
            if as_json {
                println!("{}", json(&record)?);
            } else {
                print_contest(&record);
            }
        }
        Some(ContestAction::Diff { source }) => {
            let record = open()?;
            let diff = contest::diff(root, &record.id, entry(&record, &source)?)?;
            println!("{}", display_text(&diff));
        }
        Some(ContestAction::Keep { source }) => {
            let record = open()?;
            let at = entry(&record, &source)?;
            let (record, moved) = contest::keep(root, &record.id, at)?;
            let kept = &record.entries[at];
            println!(
                "Kept the result of {}: {} file(s) changed. `alt contest undo` takes it out again.",
                display_text(&kept.source),
                kept.turn.files.len()
            );
            if moved {
                println!("Other files changed since the contest began, so run your checks again.");
            }
        }
        Some(back @ (ContestAction::Undo | ContestAction::Redo)) => {
            let undo = matches!(back, ContestAction::Undo);
            contest::undo(root, &open()?.id, undo)?;
            println!(
                "{}",
                if undo {
                    "Undone."
                } else {
                    "The result is back."
                }
            );
        }
        Some(ContestAction::Close) => {
            let record = contest::close(root, &open()?.id)?;
            match record.note().filter(|_| !record.left.is_empty()) {
                Some(note) => println!("Closed. {}", display_text(&note)),
                None => println!("Closed; its copies are deleted."),
            }
        }
    }
    Ok(())
}

async fn schedule_action(
    root: &Path,
    command: Option<ScheduleAction>,
    source: Option<&str>,
) -> Result<()> {
    use alt_cli::schedule::{self, Schedule, Task};
    match command {
        None => {
            let all = schedule::load(root)?;
            if all.is_empty() {
                println!(
                    "No schedules yet. For example:\n  alt schedule add \"Morning check\" --when \"weekdays at 8:30\" --ask \"What changed since yesterday, and what looks risky?\""
                );
            }
            for s in &all {
                println!(
                    "{}",
                    display_text(&format!(
                        "{:<24} {:<26} {:<18} {}{}",
                        s.name,
                        schedule::describe(&s.cron),
                        match s.next() {
                            _ if s.running() => "running now".into(),
                            Some(at) => schedule::soon(at),
                            None if s.enabled => "never".into(),
                            None => "paused".into(),
                        },
                        s.what(),
                        s.runs.last().filter(|r| r.state != "running").map_or(
                            String::new(),
                            |r| format!(
                                " · last {} {}{}",
                                r.state,
                                schedule::soon(r.at),
                                if r.note.is_empty() {
                                    String::new()
                                } else {
                                    format!(" ({})", r.note)
                                }
                            )
                        )
                    ))
                );
            }
            if !all.is_empty() && schedule::background(root).is_none() {
                println!(
                    "\nThey run while Alt is open. `alt schedule background on` keeps them running."
                );
            }
        }
        Some(ScheduleAction::Add {
            name,
            when,
            ask,
            run,
            reach,
            timeout,
            no_catch_up,
        }) => {
            let task = match (ask, run) {
                (Some(prompt), _) => Task::Ask {
                    source: Config::read(root)?.profile(source)?.0.to_owned(),
                    prompt,
                },
                (None, Some(command)) => Task::Command { command },
                (None, None) => bail!("Add --ask or --run"),
            };
            let mut made = Schedule::new(&name, &when, task, &std::env::current_dir()?)?;
            made.reach = reach;
            made.timeout_secs = timeout;
            made.catch_up = !no_catch_up;
            let made = schedule::add(root, made)?;
            println!(
                "{}: {}, next {}",
                display_text(&made.name),
                schedule::describe(&made.cron),
                made.next().map_or("never".into(), schedule::soon)
            );
        }
        Some(ScheduleAction::Remove { name }) => schedule::update(root, |all| {
            let id = schedule::find(all, &name)?.id.clone();
            all.retain(|s| s.id != id);
            println!("Removed. Its past conversations and jobs stay.");
            Ok(())
        })?,
        Some(ScheduleAction::Pause { name }) => schedule::set_enabled(root, &name, false)?,
        Some(ScheduleAction::Resume { name }) => schedule::set_enabled(root, &name, true)?,
        Some(ScheduleAction::Now { name }) => {
            let id = schedule::run_now(root, &name).await?;
            println!("Started. Follow it with: alt jobs attach {id}");
        }
        Some(ScheduleAction::Background { state }) => {
            println!("{}", schedule::set_background(root, state == "on").await?);
        }
        Some(ScheduleAction::Tick) => {
            for n in schedule::tick(root).await? {
                println!("{}: {}", display_text(&n.name), n.text);
            }
        }
        Some(ScheduleAction::Watch) => schedule::watch(root).await?,
        Some(ScheduleAction::Exec { .. }) => unreachable!("handled before"),
    }
    Ok(())
}

/// Prints every line it can establish, even with no engine or an unreachable
/// endpoint, then fails if anything it found is broken.
async fn check_all(root: &Path, engine: &Path) -> Result<()> {
    use alt_cli::preflight;
    eprintln!("Checking every source. No message is sent to any model.");
    let lines = preflight::look(root, engine, &std::env::current_dir()?, |_, _| {}).await?;
    let wide = lines
        .iter()
        .map(|l| l.what.chars().count())
        .max()
        .unwrap_or(0)
        .min(32);
    for line in &lines {
        println!("{} {:wide$}  {}", line.mark.sign(), line.what, line.said);
    }
    let (said, good) = preflight::summary(&lines);
    println!("\n{said}");
    ensure!(good, "Something needs attention; see the lines marked ✗");
    Ok(())
}

async fn doctor(
    root: &Path,
    cwd: &Path,
    binary: Option<&Path>,
    profile: &Profile,
    preferences: &Preferences,
    access: alt_cli::project::Policy,
) -> Result<()> {
    let mut lines = Vec::new();
    let mut broken = Vec::new();
    let mut profile = profile.clone();
    let mut endpoint = true;
    let _local = if profile.local_model.is_some() {
        match runtime::LocalRuntime::start(
            root,
            preferences,
            &profile,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            |_| {},
        )
        .await
        {
            Ok(local) => {
                local.attach(&mut profile);
                Some(local)
            }
            Err(error) => {
                lines.push(format!("Model runtime: FAILED to start: {error:#}"));
                broken.push("model runtime");
                endpoint = false;
                None
            }
        }
    } else {
        None
    };
    if endpoint {
        match model_ids(&profile).await {
            Ok(models) if models.contains(&profile.model) => lines.push(format!(
                "Endpoint reachable; model listed: {}",
                profile.model
            )),
            Ok(_) => {
                lines.push(format!(
                    "Endpoint reachable, but model {} is not in its inventory; use `alt models`",
                    profile.model
                ));
                broken.push("model");
            }
            Err(error) => {
                lines.push(format!(
                    "Endpoint UNREACHABLE: {}: {error:#}",
                    profile.endpoint
                ));
                broken.push("endpoint");
            }
        }
    }
    match binary {
        None => {
            lines.push(format!("Engine: NOT FOUND. {}", runtime::ENGINE_MISSING));
            broken.push("engine");
        }
        Some(binary) => {
            let checked = match Engine::goose_with_policy(binary, root, cwd, &profile, access).await
            {
                Ok(mut engine) => {
                    let result = async {
                        let info = engine.initialize().await?;
                        engine.new_session(cwd).await?;
                        anyhow::Ok(info)
                    }
                    .await;
                    engine.shutdown().await;
                    result
                }
                Err(error) => Err(error),
            };
            match checked {
                Ok(info) => {
                    let version = info["agentInfo"]["version"].as_str();
                    lines.push(format!(
                        "Engine: {} · {} {} · ACP v1 · Alt tools attached",
                        binary.display(),
                        info["agentInfo"]["name"].as_str().unwrap_or("engine"),
                        version.unwrap_or("(version not reported)")
                    ));
                    if version != Some(runtime::ENGINE_VERSION) {
                        lines.push(format!("Engine version: NOT the tested Goose {}. Run `alt install engine` to use the tested one", runtime::ENGINE_VERSION));
                    }
                }
                Err(error) => {
                    lines.push(format!("Engine: {}: FAILED: {error:#}", binary.display()));
                    broken.push("engine");
                }
            }
        }
    }
    let isolation = alt_cli::sandbox::probe().await;
    lines.push(format!(
        "Isolated checks (Guided): {}",
        alt_cli::sandbox::isolation_line(&isolation)
    ));
    if !isolation.available && access == alt_cli::project::Policy::Guided {
        broken.push("isolation");
    }
    lines.push(format!("Access mode: {}", access.label()));
    lines.push(match alt_cli::project::Project::open(root, cwd).and_then(|p| p.checks()) {
        Ok(checks) if checks.is_empty() => "Checks configured in this project: none. Nothing a model does here is verified until you add one (`alt task configure-check NAME -- COMMAND`)".into(),
        Ok(checks) => format!("Checks configured in this project: {}", checks.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ")),
        Err(error) => format!("Checks configured in this project: could not read them: {error:#}"),
    });
    lines.push("Full access: the terminal and checks run on this computer with your permissions, unisolated".into());
    lines.push(format!(
        "Context: {} tokens; turn limit: {}",
        profile.context_tokens, profile.max_turns
    ));
    lines.push("Inference/tool quality has not been tested by this check.".into());
    println!("{}", display_text(&lines.join("\n")));
    ensure!(
        broken.is_empty(),
        "alt doctor found a problem ({}); the fix is on its line above",
        broken.join(", ")
    );
    Ok(())
}

fn transfer_status() -> (models::Cancel, impl FnMut(models::Progress)) {
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let signal = cancel.clone();
    tokio::spawn(async move {
        // Closing the terminal or ending Alt must also stop what a check started.
        alt_cli::process::shutdown_signal().await;
        {
            signal.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    });
    let mut last = std::time::Instant::now() - Duration::from_secs(1);
    (cancel, move |p: models::Progress| {
        if last.elapsed() >= Duration::from_secs(1) || p.received == p.total {
            eprintln!(
                "{} · {} / {}",
                display_text(&p.stage),
                models::human_bytes(p.received),
                models::human_bytes(p.total)
            );
            last = std::time::Instant::now();
        }
    })
}

async fn model_action(root: &std::path::Path, command: ModelAction) -> Result<()> {
    let (artifact, select) = match command {
        ModelAction::Remove { id, delete_weights } => {
            models::remove(root, &id, delete_weights)?;
            println!("Model removed from library; imported originals were preserved.");
            return Ok(());
        }
        ModelAction::Relocate { destination } => {
            let (cancel, _) = transfer_status();
            println!(
                "{}",
                serde_json::to_string_pretty(&models::relocate(root, &destination, cancel).await?)?
            );
            return Ok(());
        }
        ModelAction::Cache => {
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &json!({"cache":models::cache_root(root)?,"receipt":std::fs::read_to_string(root.join("cache-relocation.json")).ok()})
                )?
            );
            return Ok(());
        }
        ModelAction::Local => {
            println!("{}", serde_json::to_string_pretty(&models::library(root)?)?);
            return Ok(());
        }
        ModelAction::Search { query, all } => {
            for model in models::search(&query, !all).await? {
                println!(
                    "{}  ({} downloads)",
                    display_text(&model.id),
                    model.downloads
                );
            }
            return Ok(());
        }
        ModelAction::Files { repository } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&models::files(&repository).await?)?
            );
            return Ok(());
        }
        ModelAction::Import {
            path,
            uncensored,
            select,
        } => {
            let (cancel, progress) = transfer_status();
            (
                models::import(root, &path, uncensored, cancel, progress).await?,
                select,
            )
        }
        ModelAction::Download {
            repository,
            file,
            select,
        } => {
            let metadata = models::files(&repository).await?.into_iter()
                .find(|f| f.filename == file)
                .context("That complete GGUF filename is not available; use `alt models files REPOSITORY`")?;
            eprintln!(
                "License declared by publisher: {}",
                display_text(&metadata.license)
            );
            let (cancel, progress) = transfer_status();
            (
                models::download(root, metadata, cancel, progress).await?,
                select,
            )
        }
    };
    if select {
        let preferences = Preferences::load(root)?;
        let mut config = Config::load(root)?;
        let name = format!("Local: {}", artifact.name);
        config.upsert(
            name.clone(),
            Profile {
                provider: Provider::Openai,
                endpoint: "http://127.0.0.1:8080/v1".into(),
                model: artifact.name.clone(),
                context_tokens: preferences.context_tokens,
                max_turns: preferences.max_turns,
                uncensored: artifact.uncensored_claim,
                api_key_env: None,
                local_model: Some(artifact.id.clone()),
                inference: None,
                agent_options: Default::default(),
                runtime_key: None,
            },
        )?;
        config.default_profile = name;
        config.save(root)?;
    }
    println!("{}", serde_json::to_string_pretty(&artifact)?);
    Ok(())
}

#[derive(Clone, Copy)]
enum Approval {
    Deny,
    /// Project-scope actions only (checkpointed edits, configured checks, skill helpers).
    Allow,
    /// Project and host scope (terminal and external tools), each explicitly opted in.
    AllowWithTerminal,
    Ask,
}

/// The program reading Alt's output has gone (`alt run … | head`).
static READER_LEFT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Print without failing. A turn whose output has no reader is stopped and
/// recorded like any other, instead of crashing halfway through an edit.
fn put(text: std::fmt::Arguments, end: &str) {
    let mut to = std::io::stdout();
    let sent = to
        .write_fmt(text)
        .and_then(|()| to.write_all(end.as_bytes()))
        .and_then(|()| to.flush());
    if sent.is_err() {
        READER_LEFT.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}
macro_rules! out {
    ($($part:tt)*) => { put(format_args!($($part)*), "") };
}
macro_rules! outln {
    ($($part:tt)*) => { put(format_args!($($part)*), "\n") };
}
async fn reader_left() {
    while !READER_LEFT.load(std::sync::atomic::Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
/// The next typed line; none at the end of input or when Alt should end. Lines
/// are read on a thread of their own, because a read cannot be interrupted and
/// would otherwise keep Alt from ending.
async fn typed() -> Result<Option<String>> {
    type Lines = tokio::sync::mpsc::Receiver<std::io::Result<String>>;
    static LINES: std::sync::OnceLock<tokio::sync::Mutex<Lines>> = std::sync::OnceLock::new();
    let lines = LINES.get_or_init(|| {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        std::thread::spawn(move || {
            loop {
                let mut line = String::new();
                let read = match std::io::stdin().read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => Ok(line),
                    Err(error) => Err(error),
                };
                let failed = read.is_err();
                if tx.blocking_send(read).is_err() || failed {
                    break;
                }
            }
        });
        tokio::sync::Mutex::new(rx)
    });
    let mut lines = lines.lock().await;
    tokio::select! {
        line = lines.recv() => Ok(line.transpose()?),
        _ = alt_cli::process::shutdown_signal() => Ok(None),
    }
}

/// One turn, with the project remembered before it so that undo covers it.
#[allow(clippy::too_many_arguments)]
async fn headless(
    root: &Path,
    engine: &mut Engine,
    store: &Store,
    session: &Session,
    prompt: &str,
    policy: alt_cli::project::Policy,
    allow: Approval,
    json_output: bool,
    timeout: u64,
) -> Result<()> {
    ensure!(timeout > 0, "Timeout must be positive");
    let cwd = PathBuf::from(&session.cwd);
    let before = alt_cli::turns::begin(
        root.to_owned(),
        cwd.clone(),
        session.id.clone(),
        prompt.to_owned(),
    )
    .await;
    let result = headless_turn(
        engine,
        store,
        session,
        prompt,
        policy,
        allow,
        json_output,
        timeout,
    )
    .await;
    let turn = match before {
        Ok(before) => {
            alt_cli::turns::finish(
                root.to_owned(),
                cwd,
                session.id.clone(),
                session.profile_name.clone(),
                before,
            )
            .await
        }
        Err(error) => Err(error),
    };
    match turn {
        Ok(turn) if !turn.is_empty() => {
            let event = json!({"type":"changes","data":turn});
            store.append(&session.id, &event)?;
            if json_output {
                outln!("{event}");
            } else if let Some(summary) = turn.summary() {
                eprintln!("{}", display_text(&summary));
            }
        }
        Ok(_) => {}
        Err(error) => eprintln!("Undo is not available for this turn: {error:#}"),
    }
    result
}

#[allow(clippy::too_many_arguments)]
async fn headless_turn(
    engine: &mut Engine,
    store: &Store,
    session: &Session,
    prompt: &str,
    policy: alt_cli::project::Policy,
    allow: Approval,
    json_output: bool,
    timeout: u64,
) -> Result<()> {
    eprintln!("Session: {}", session.id);
    let user = json!({"type":"user","text":prompt});
    store.append(&session.id, &user)?;
    if json_output {
        outln!("{}", json!({"type":"session","session":session}));
        outln!("{user}");
    }
    let brief = store.brief(std::path::Path::new(&session.cwd))?;
    let cutoffs_before = engine.inference_status().map_or(0, |s| s.reasoning_cutoffs);
    if !engine.show(prompt, std::path::Path::new(&session.cwd))? {
        eprintln!("This source takes no pictures; it gets only their names.");
    }
    let mut response = engine
        .prompt_with_brief(&session.engine_id, prompt, &brief)
        .await?;
    let deadline = tokio::time::sleep(Duration::from_secs(timeout));
    tokio::pin!(deadline);
    let mut interrupted = false;
    let mut timed_out = false;
    let shutdown = alt_cli::process::shutdown_signal();
    tokio::pin!(shutdown);
    let started = tokio::time::Instant::now();
    let mut waiting = tokio::time::interval_at(started + WAITING_EVERY, WAITING_EVERY);
    loop {
        tokio::select! {
            _ = waiting.tick() => {
                if let Some(line) = waiting_line(engine, &session.profile.model, started.elapsed()) {
                    if json_output { outln!("{line}"); } else {
                        eprintln!("Waiting for {}: {} s, {}{}", line["model"].as_str().unwrap_or(""), line["elapsed_s"], line["stage_label"].as_str().unwrap_or(""), match line["retries"].as_u64() { Some(0) | None => String::new(), Some(n) => format!(", {n} provider retr{}", if n == 1 { "y" } else { "ies" }) });
                    }
                }
            }
            result = &mut response => {
                let turn_failed = !matches!(&result, Ok(Ok(_)));
                // Response and notification channels are separate; drain all
                // preceding notifications before returning the final response.
                engine.settled().await;
                while let Some(event) = engine.try_event() {
                    handle_event(engine, store, session, event, policy, if interrupted || turn_failed {Approval::Deny} else {allow}, json_output).await?;
                }
                let result = response_value(result)?;
                if let Some(verification) = engine.verification()? {
                    let note = verification.summary();
                    let evidence = json!({"type":"verification","data":verification,"note":note});
                    store.append(&session.id, &evidence)?;
                    if json_output { outln!("{evidence}"); } else { outln!("\n\nAlt verification: {note}"); }
                }
                if let Some(status) = engine.inference_status().filter(|s| s.reasoning_cutoffs > cutoffs_before) {
                    // Typed recovery choices; Alt never resends on its own.
                    let cutoff = json!({"type":"reasoning_cutoff","count":status.reasoning_cutoffs-cutoffs_before,"output_allowance":status.output_allowance,"charged":true,"resent":false,"recovery":[{"choice":"thinking_off","command":"alt inference --thinking off"},{"choice":"larger_output","command":"alt inference --output-tokens N"}]});
                    store.append(&session.id, &cutoff)?;
                    if json_output { outln!("{cutoff}"); } else { eprintln!("\nThe model spent its whole output allowance thinking and gave no answer or tool call (tokens stay charged). Resend after `alt inference --thinking off` or a larger `--output-tokens`."); }
                }
                let event = json!({"type":"turn_end","data":result});
                store.append(&session.id, &event)?;
                if json_output { outln!("{event}"); } else { outln!(""); }
                if timed_out { return Err(timed_out_report(engine, store, session, timeout, json_output)?.into()); }
                if interrupted { bail!("Turn cancelled"); }
                return Ok(());
            }
            event = engine.next_event() => {
                let event = event.context("Engine event stream closed")?;
                handle_event(engine, store, session, event, policy, if interrupted {Approval::Deny} else {allow}, json_output).await?;
            }
            _ = reader_left(), if !interrupted => {
                engine.cancel(&session.engine_id).await?;
                interrupted = true;
                deadline.as_mut().reset(tokio::time::Instant::now() + Duration::from_secs(5));
            }
            _ = &mut shutdown, if !interrupted => {
                engine.cancel(&session.engine_id).await?;
                interrupted = true;
                deadline.as_mut().reset(tokio::time::Instant::now() + Duration::from_secs(5));
            }
            _ = &mut deadline => {
                // A timed-out turn ends the same way whether or not the engine
                // acknowledges the cancel in time; dropping it stops the engine.
                if timed_out { return Err(timed_out_report(engine, store, session, timeout, json_output)?.into()); }
                if interrupted { bail!("Engine did not stop within 5 seconds; shutting it down"); }
                engine.cancel(&session.engine_id).await?;
                interrupted = true;
                timed_out = true;
                deadline.as_mut().reset(tokio::time::Instant::now() + Duration::from_secs(5));
            }
        }
    }
}

const WAITING_EVERY: Duration = Duration::from_secs(15);

/// A turn ended by `--timeout`; exits with 124.
#[derive(Debug)]
struct TimedOut(String);
impl std::fmt::Display for TimedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for TimedOut {}

/// One waiting line while a model request is in flight; `None` otherwise.
fn waiting_line(engine: &Engine, model: &str, elapsed: Duration) -> Option<Value> {
    let status = engine.inference_status()?;
    use alt_cli::inference::Stage;
    matches!(
        status.stage,
        Stage::MeasuringInput | Stage::WaitingForOutput | Stage::ReceivingOutput
    )
    .then(|| json!({"type":"waiting","model":model,"elapsed_s":elapsed.as_secs(),"stage":status.stage,"stage_label":status.stage.label(),"requests_issued":status.requests_issued,"retries":status.provider_retries}))
}

/// Record and print what the timed-out turn already changed on disk.
fn timed_out_report(
    engine: &Engine,
    store: &Store,
    session: &Session,
    timeout: u64,
    json_output: bool,
) -> Result<TimedOut> {
    let changes = engine.changes()?;
    let applied: Vec<_> = changes.iter().filter(|c| c.status == "applied").collect();
    let event = json!({"type":"timeout","timeout_s":timeout,"session":session.id,"changes":applied.iter().map(|c| json!({"id":c.id,"path":c.path,"status":c.status})).collect::<Vec<_>>()});
    store.append(&session.id, &event)?;
    if json_output {
        outln!("{event}");
    }
    let summary = if applied.is_empty() {
        "no files were changed".to_owned()
    } else {
        let list = applied
            .iter()
            .map(|c| format!("{} (change {})", display_text(&c.path), c.id))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "already changed on disk: {list}; review with `alt task changes`, undo one with `alt task undo <change>`"
        )
    };
    Ok(TimedOut(format!(
        "Turn stopped by --timeout {timeout} s; {summary}"
    )))
}

async fn handle_event(
    engine: &mut Engine,
    store: &Store,
    session: &Session,
    event: Event,
    policy: alt_cli::project::Policy,
    allow: Approval,
    json_output: bool,
) -> Result<()> {
    let record = tui::record(&event);
    store.append(&session.id, &record)?;
    if json_output {
        outln!("{record}");
    }
    match event {
        Event::Update(params) if !json_output && params["sessionId"] == session.engine_id => {
            if let Some(text) = update_text(&params) {
                out!("{}", display_text(&text));
                std::io::stdout().flush()?;
            }
        }
        Event::Permission { id, params } => {
            let agent = session.profile.provider == Provider::Agent;
            let allow = if params["sessionId"] != session.engine_id
                || agent && alt_cli::agents::blocked(policy, &params)
            {
                false
            } else {
                match allow {
                    Approval::Deny => false,
                    Approval::Allow => {
                        if agent {
                            alt_cli::agents::project_edit(&params, Path::new(&session.cwd))
                        } else {
                            alt_cli::toolbox::ApprovalScope::of(&params)
                                == alt_cli::toolbox::ApprovalScope::Project
                        }
                    }
                    Approval::AllowWithTerminal => true,
                    Approval::Ask => {
                        outln!(
                            "\nTool request: {}\n{}\nAllow once? [y/N]",
                            display_text(
                                params["toolCall"]["title"]
                                    .as_str()
                                    .unwrap_or("External action")
                            ),
                            display_text(&params["toolCall"]["rawInput"].to_string())
                        );
                        typed().await?.is_some_and(|line| {
                            matches!(line.trim().to_lowercase().as_str(), "y" | "yes")
                        })
                    }
                }
            };
            engine.permission(id.clone(), &params, allow).await?;
            let decision = json!({"type":"permission_decision","id":id,"allow":allow});
            store.append(&session.id, &decision)?;
            if json_output {
                outln!("{decision}");
            } else {
                eprintln!(
                    "[tool permission: {}]",
                    if allow {
                        "allowed once"
                    } else {
                        "denied; use the TUI, --allow-tools (project actions) or --allow-terminal (terminal/external tools)"
                    }
                );
            }
        }
        Event::Disconnected(reason) => bail!("{reason}"),
        _ => {}
    }
    Ok(())
}

async fn task_action(
    root: &std::path::Path,
    action: TaskAction,
    access: Option<alt_cli::project::Policy>,
) -> Result<()> {
    use alt_cli::project::{CheckSpec, Project};
    let cwd = std::env::current_dir()?;
    let mut p = Project::open(root, &cwd)?;
    let task = p
        .latest_task()?
        .unwrap_or_else(|| format!("manual-{}", uuid::Uuid::new_v4()));
    if p.task(&task).is_err() {
        p.start_task(&task, "Manual project checks and changes")?;
    }
    let value = match action {
        TaskAction::Contract {
            name,
            kind,
            format,
            report,
            assertion,
        } => {
            let mut spec = p
                .checks()?
                .into_iter()
                .find(|s| s.name == name)
                .context("Configure the command first")?;
            ensure!(
                format.is_some() == report.is_some(),
                "Supply both --format and --report"
            );
            spec.contract = alt_cli::verification::Contract {
                kind,
                report: format
                    .zip(report)
                    .map(|(format, path)| alt_cli::verification::ReportSpec { format, path }),
                assertion: assertion
                    .as_deref()
                    .map(alt_cli::verification::Contract::pin)
                    .transpose()?,
            };
            if let Some(assertion) = &spec.contract.assertion {
                // Pin the script already named by the user; never substitute an unrelated command.
                for arg in spec.argv.iter_mut().take(2) {
                    if std::path::Path::new(arg).canonicalize().ok().as_ref()
                        == Some(&assertion.path)
                    {
                        *arg = "{assertion}".into();
                    }
                }
            }
            p.set_check(&spec)?;
            json!(spec)
        }
        TaskAction::Require {
            name,
            check,
            description,
        } => {
            p.set_requirement(&alt_cli::project_services::Requirement {
                name,
                check_name: check,
                description,
            })?;
            json!(p.verification()?)
        }
        TaskAction::Unrequire { name } => {
            p.remove_requirement(&name)?;
            json!(p.verification()?)
        }
        TaskAction::Verify { run } => {
            if run {
                let requirements = p.requirements()?;
                drop(p);
                let (cancel, _) = transfer_status();
                for requirement in requirements {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        break;
                    }
                    alt_cli::sandbox::run(
                        root.into(),
                        cwd.clone(),
                        task.clone(),
                        requirement.check_name,
                        access.unwrap_or(Preferences::load(root)?.access_policy),
                        cancel.clone(),
                    )
                    .await?;
                }
                p = Project::open(root, &cwd)?;
            }
            let result = p.verification()?;
            println!("{}", serde_json::to_string_pretty(&result)?);
            ensure!(result.complete, "{}", result.summary());
            return Ok(());
        }
        TaskAction::Pin { text } => json!({"id":p.pin(&text)?}),
        TaskAction::Unpin { id } => {
            p.unpin(&id)?;
            json!({"removed":true})
        }
        TaskAction::Context => p.context_view(&task)?,
        TaskAction::Map => p.repository_map()?,
        TaskAction::Index => json!(p.index_incremental(None)?),
        TaskAction::Status => {
            json!({"task":p.task(&task)?,"verification":p.verification()?,"workflow":alt_cli::workflow::packet(&p,&task)?})
        }
        TaskAction::Changes => json!(p.changes(None)?),
        TaskAction::Diff { id } => {
            println!("{}", display_text(&p.change(&id)?.diff()));
            return Ok(());
        }
        TaskAction::Undo { id } => json!(p.undo(&id)?),
        TaskAction::UndoAll { task } => json!(p.undo_task(&task)?),
        TaskAction::Checks => {
            json!({"configured":p.checks()?,"suggested":alt_cli::sandbox::suggested(&cwd)})
        }
        TaskAction::ConfigureCheck {
            name,
            timeout,
            argv,
        } => {
            let spec = CheckSpec {
                name,
                argv,
                timeout_secs: timeout,
                contract: Default::default(),
            };
            p.set_check(&spec)?;
            json!(spec)
        }
        TaskAction::Check { name } => {
            drop(p);
            let policy = access.unwrap_or(Preferences::load(root)?.access_policy);
            let (cancel, _) = transfer_status();
            let result =
                alt_cli::sandbox::run(root.into(), cwd, task, name, policy, cancel).await?;
            println!("{}", serde_json::to_string_pretty(&result)?);
            ensure!(
                !alt_cli::workflow::not_run(&result),
                "Nothing was verified: {} did not run ({}); evidence saved",
                result.name,
                alt_cli::workflow::one_line(result.error.as_deref().unwrap_or(""))
            );
            ensure!(
                result.exit_code == Some(0)
                    && result.error.is_none()
                    && !result.timed_out
                    && !result.cancelled,
                "Check did not pass; evidence saved"
            );
            return Ok(());
        }
        TaskAction::Memory { query } => {
            let memory = p.memory(&task, query.as_deref().unwrap_or("project"), 16000)?;
            println!("{}", display_text(&memory));
            return Ok(());
        }
        TaskAction::Remember { text } => {
            p.note(&task, "decision", &text, "user")?;
            json!({"saved":true})
        }
        TaskAction::Export => p.export()?,
    };
    println!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}

async fn job_action(
    root: &std::path::Path,
    action: JobAction,
    access: Option<alt_cli::project::Policy>,
) -> Result<()> {
    use alt_cli::jobs;
    if matches!(
        action,
        JobAction::Start { .. }
            | JobAction::Restart { .. }
            | JobAction::Input { .. }
            | JobAction::Attach { .. }
    ) {
        ensure!(
            access.unwrap_or(Preferences::load(root)?.access_policy)
                == alt_cli::project::Policy::Trusted,
            "Jobs execute with host permissions. Choose Full access in Settings or use --access trusted"
        );
    }
    let wait_for_completion = matches!(&action, JobAction::Start { wait: true, .. });
    let value = match action {
        JobAction::List => json!(jobs::list(root)?),
        JobAction::Start {
            command,
            name,
            timeout,
            wait,
        } => {
            let mut r = jobs::start(
                root,
                jobs::Spec {
                    name,
                    command,
                    cwd: std::env::current_dir()?,
                    keep: !wait,
                    timeout_secs: timeout,
                    rows: 24,
                    cols: 100,
                },
            )
            .await?;
            if wait {
                let shutdown = alt_cli::process::shutdown_signal();
                tokio::pin!(shutdown);
                loop {
                    tokio::select! {_=&mut shutdown=>{r=jobs::stop(root,&r.id).await?;break;},_=tokio::time::sleep(Duration::from_millis(100))=>{r=jobs::record(root,&r.id)?;if r.status!="running"{break;}}}
                }
            }
            json!(r)
        }
        JobAction::Stop { id } => json!(jobs::stop(root, &id).await?),
        JobAction::Restart { id } => json!(jobs::restart(root, &id).await?),
        JobAction::Logs { id } => {
            println!("{}", jobs::output(root, &id)?);
            return Ok(());
        }
        JobAction::Attach { id } => return jobs::attach(root, &id).await,
        JobAction::Input { id, text } => {
            jobs::request(root, &id, json!({"action":"input","text":text})).await?
        }
        JobAction::Resize { id, cols, rows } => {
            jobs::request(
                root,
                &id,
                json!({"action":"resize","cols":cols,"rows":rows}),
            )
            .await?
        }
        JobAction::Health { id, url } => jobs::health(root, &id, &url).await?,
    };
    println!("{}", serde_json::to_string_pretty(&value)?);
    ensure!(value["healthy"] != false, "Job health check failed");
    ensure!(
        !wait_for_completion || value["status"] == "completed",
        "Job did not complete successfully"
    );
    Ok(())
}
