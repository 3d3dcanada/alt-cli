//! Coding agents Alt can drive over the Agent Client Protocol (ACP).
//!
//! This is how a *subscription* works in Alt: Alt starts the vendor's own agent
//! program and talks to it. The vendor's program owns its sign-in, its tokens and
//! its billing. Alt never reads, stores or forwards those credentials.
use crate::{
    config::{atomic_write, private_dir},
    models::{self, Cancel, Progress},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const BUNDLED: &str = include_str!("../assets/agents.json");
pub const REGISTRY_URL: &str =
    "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";
/// The endpoint scheme that marks a connection as an agent, not a model API.
pub const SCHEME: &str = "agent://";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Package {
    pub package: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Binary {
    pub archive: String,
    pub cmd: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub sha256: Option<String>,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Distribution {
    #[serde(default)]
    pub npx: Option<Package>,
    #[serde(default)]
    pub uvx: Option<Package>,
    #[serde(default)]
    pub binary: BTreeMap<String, Binary>,
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Agent {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub website: Option<String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub distribution: Distribution,
    /// A command the user typed; used instead of any distribution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
}

/// What Alt knows about well-known agents beyond the registry entry.
struct Fact {
    id: &'static str,
    /// The plan or account this agent signs in with, in plain language.
    plan: &'static str,
    /// The command a user may already have installed, with its ACP arguments.
    local: Option<(&'static str, &'static [&'static str])>,
    /// Variables that would make this agent bill an API key instead of the
    /// signed-in plan. Withheld unless the connection names one.
    billing: &'static [&'static str],
}
const FACTS: &[Fact] = &[
    Fact {
        id: "claude-acp",
        plan: "Claude Pro, Max, Team or Enterprise",
        local: Some(("claude-agent-acp", &[])),
        billing: &["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"],
    },
    Fact {
        id: "codex-acp",
        plan: "ChatGPT Plus, Pro, Business or Enterprise",
        local: Some(("codex-acp", &[])),
        billing: &["OPENAI_API_KEY", "CODEX_API_KEY"],
    },
    Fact {
        id: "antigravity-acp",
        plan: "Google account (Antigravity plan)",
        local: Some(("agy", &["acp"])),
        billing: &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
    },
    Fact {
        id: "gemini",
        plan: "Google account or Gemini API key",
        local: Some(("gemini", &["--acp"])),
        billing: &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
    },
    Fact {
        id: "github-copilot-cli",
        plan: "GitHub Copilot plan",
        local: Some(("copilot", &["--acp"])),
        billing: &[],
    },
    Fact {
        id: "cursor",
        plan: "Cursor plan",
        local: Some(("cursor-agent", &["acp"])),
        billing: &["CURSOR_API_KEY"],
    },
    Fact {
        id: "grok-build",
        plan: "xAI / Grok account",
        local: Some(("grok", &["agent", "stdio"])),
        billing: &["XAI_API_KEY"],
    },
    Fact {
        id: "kimi-code",
        plan: "Kimi plan",
        local: Some(("kimi", &["acp"])),
        billing: &["MOONSHOT_API_KEY"],
    },
    Fact {
        id: "qwen-code",
        plan: "Qwen account",
        local: Some(("qwen", &["--acp"])),
        billing: &["DASHSCOPE_API_KEY"],
    },
    Fact {
        id: "opencode",
        plan: "OpenCode account or your own keys",
        local: Some(("opencode", &["acp"])),
        billing: &[],
    },
    Fact {
        id: "devin",
        plan: "Devin plan",
        local: Some(("devin", &["acp"])),
        billing: &[],
    },
    Fact {
        id: "amp-acp",
        plan: "Amp account",
        local: Some(("amp-acp", &[])),
        billing: &["AMP_API_KEY"],
    },
    Fact {
        id: "mistral-vibe",
        plan: "Mistral account",
        local: Some(("vibe-acp", &[])),
        billing: &["MISTRAL_API_KEY"],
    },
    Fact {
        id: "glm-acp-agent",
        plan: "Z.ai GLM coding plan",
        local: Some(("glm-acp-agent", &[])),
        billing: &[],
    },
    Fact {
        id: "minimax-code",
        plan: "MiniMax plan",
        local: None,
        billing: &["MINIMAX_API_KEY"],
    },
    Fact {
        id: "kiro",
        plan: "AWS Kiro plan",
        local: Some(("kiro-cli", &["acp"])),
        billing: &[],
    },
    Fact {
        id: "junie",
        plan: "JetBrains AI plan",
        local: Some(("junie", &["--acp=true"])),
        billing: &[],
    },
    Fact {
        id: "factory-droid",
        plan: "Factory plan",
        local: Some(("droid", &["exec", "--output-format", "acp-daemon"])),
        billing: &["FACTORY_API_KEY"],
    },
    Fact {
        id: "auggie",
        plan: "Augment plan",
        local: Some(("auggie", &["--acp"])),
        billing: &[],
    },
    Fact {
        id: "cline",
        plan: "Cline account or your own keys",
        local: Some(("cline", &["--acp"])),
        billing: &[],
    },
    Fact {
        id: "gitlab-duo",
        plan: "GitLab Duo plan",
        local: Some(("duo", &["acp"])),
        billing: &[],
    },
];

fn fact(id: &str) -> Option<&'static Fact> {
    FACTS.iter().find(|f| f.id == id)
}

/// Where a launch comes from, in the order Alt prefers them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// Already on this computer.
    Local,
    /// Downloaded by Alt and checked against its checksum.
    Installed,
    /// Fetched by npx/uvx at a pinned version on first use.
    Package(&'static str),
    Custom,
}
impl Origin {
    pub fn label(&self) -> String {
        match self {
            Self::Local => "installed on this computer".into(),
            Self::Installed => "installed by Alt".into(),
            Self::Package(tool) => format!("runs through {tool}"),
            Self::Custom => "your command".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub remove_env: Vec<String>,
    pub origin: Origin,
}
impl Launch {
    /// The exact command, for the details the user reviews before running it.
    pub fn describe(&self) -> String {
        std::iter::once(self.program.display().to_string())
            .chain(self.args.iter().cloned())
            .collect::<Vec<_>>()
            .join(" ")
    }
    pub fn command(&self, cwd: &Path) -> tokio::process::Command {
        let mut command = tokio::process::Command::new(&self.program);
        command
            .args(&self.args)
            .current_dir(cwd)
            .envs(&self.env)
            // Set when Alt itself was started from a Claude Code terminal.
            .env_remove("CLAUDECODE");
        for name in &self.remove_env {
            command.env_remove(name);
        }
        command
    }
}

/// Whether an agent can start now, and if not, what would make it startable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Readiness {
    Ready(Launch),
    /// Alt can download it, verified by the registry's checksum.
    Installable,
    Unavailable(String),
}

pub fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

pub(crate) fn on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|path| executable(path))
}
fn executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}
/// A path inside an archive that cannot leave the install folder.
fn relative(cmd: &str) -> Result<PathBuf> {
    let path: PathBuf = Path::new(cmd)
        .components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect();
    ensure!(
        !path.as_os_str().is_empty()
            && path
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_))),
        "The agent's command is not a plain path"
    );
    Ok(path)
}
fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

impl Agent {
    pub fn endpoint(&self) -> String {
        format!("{SCHEME}{}", self.id)
    }
    /// The plan or account behind this agent, or its own description.
    pub fn plan(&self) -> &str {
        fact(&self.id).map_or(self.description.as_str(), |f| f.plan)
    }
    pub fn featured(&self) -> bool {
        fact(&self.id).is_some()
    }
    pub fn billing_env(&self) -> &'static [&'static str] {
        fact(&self.id).map_or(&[], |f| f.billing)
    }
    fn local_names(&self) -> Vec<(String, Vec<String>)> {
        let mut names = Vec::new();
        if let Some((name, args)) = fact(&self.id).and_then(|f| f.local) {
            names.push((
                name.to_owned(),
                args.iter().map(|a| a.to_string()).collect(),
            ));
        }
        if let Some(binary) = self.distribution.binary.get(&platform())
            && let Some(name) = Path::new(&binary.cmd).file_name().and_then(|n| n.to_str())
            && !names.iter().any(|(n, _)| n == name)
        {
            names.push((name.to_owned(), binary.args.clone()));
        }
        names
    }
    fn folder(&self, root: &Path) -> Result<PathBuf> {
        ensure!(safe_id(&self.id), "Invalid agent id");
        let version: String = self
            .version
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '-') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        ensure!(
            !version.is_empty() && !version.starts_with('.'),
            "Invalid agent version"
        );
        Ok(root.join("agents").join(&self.id).join(version))
    }
    /// `key` is an explicitly chosen API-key variable: `(name, value)`.
    pub fn readiness(&self, root: &Path, key: Option<(&str, &str)>) -> Readiness {
        let finish = |program: PathBuf,
                      args: Vec<String>,
                      mut env: BTreeMap<String, String>,
                      origin: Origin| {
            let remove_env = self
                .billing_env()
                .iter()
                .filter(|name| key.is_none_or(|(chosen, _)| chosen != **name))
                .map(|name| name.to_string())
                .collect();
            if let Some((name, value)) = key {
                env.insert(name.into(), value.into());
            }
            Readiness::Ready(Launch {
                program,
                args,
                env,
                remove_env,
                origin,
            })
        };
        if let Some(command) = &self.command {
            let Some((program, args)) = command.split_first() else {
                return Readiness::Unavailable("This agent has no command".into());
            };
            let path = Path::new(program);
            let found = if path.components().count() > 1 {
                executable(path).then(|| path.to_path_buf())
            } else {
                on_path(program)
            };
            return match found {
                Some(path) => finish(path, args.to_vec(), BTreeMap::new(), Origin::Custom),
                None => Readiness::Unavailable(format!("{program} is not on this computer")),
            };
        }
        for (name, args) in self.local_names() {
            if let Some(path) = on_path(&name) {
                return finish(path, args, BTreeMap::new(), Origin::Local);
            }
        }
        let binary = self.distribution.binary.get(&platform());
        if let Some(binary) = binary
            && let (Ok(folder), Ok(cmd)) = (self.folder(root), relative(&binary.cmd))
        {
            let path = folder.join(cmd);
            if executable(&path) {
                return finish(
                    path,
                    binary.args.clone(),
                    binary.env.clone(),
                    Origin::Installed,
                );
            }
        }
        if let Some(package) = &self.distribution.npx
            && let Some(npx) = on_path("npx")
        {
            let mut args = vec!["-y".to_owned(), package.package.clone()];
            args.extend(package.args.clone());
            return finish(npx, args, package.env.clone(), Origin::Package("npx"));
        }
        if let Some(package) = &self.distribution.uvx
            && let Some(uvx) = on_path("uvx")
        {
            let mut args = vec![package.package.clone()];
            args.extend(package.args.clone());
            return finish(uvx, args, package.env.clone(), Origin::Package("uvx"));
        }
        match binary {
            Some(b) if b.sha256.is_some() && archive_kind(&b.archive).is_some() => {
                Readiness::Installable
            }
            Some(b) if b.sha256.is_none() => Readiness::Unavailable(format!(
                "The publisher lists no checksum, so Alt will not download it. Install it from {} and Alt will find it",
                self.website.as_deref().unwrap_or("the publisher")
            )),
            _ if self.distribution.npx.is_some() => Readiness::Unavailable(
                "Needs Node.js. Install Node.js 22 or newer (it includes npx), then reopen this page"
                    .into(),
            ),
            _ if self.distribution.uvx.is_some() => {
                Readiness::Unavailable("Needs uv. Install it from docs.astral.sh/uv".into())
            }
            _ => Readiness::Unavailable(format!("Not published for {}", platform())),
        }
    }
    pub fn launch(&self, root: &Path, key: Option<(&str, &str)>) -> Result<Launch> {
        match self.readiness(root, key) {
            Readiness::Ready(launch) => Ok(launch),
            Readiness::Installable => {
                bail!(
                    "{} is not installed yet. Choose it on Sources to install it",
                    self.name
                )
            }
            Readiness::Unavailable(reason) => bail!("{} cannot start here: {reason}", self.name),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Archive {
    TarGz,
    Raw,
}
fn archive_kind(url: &str) -> Option<Archive> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let name = path.rsplit('/').next().unwrap_or(path);
    if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        Some(Archive::TarGz)
    } else if [".zip", ".bz2", ".xz", ".dmg", ".exe"]
        .iter()
        .any(|e| name.ends_with(e))
    {
        None
    } else {
        Some(Archive::Raw)
    }
}

/// Download an agent's published Linux build, check its SHA-256 and unpack it
/// into the data folder. Nothing outside the data folder changes.
pub async fn install(
    root: &Path,
    agent: &Agent,
    cancel: Cancel,
    mut progress: impl FnMut(Progress),
) -> Result<PathBuf> {
    let binary = agent
        .distribution
        .binary
        .get(&platform())
        .with_context(|| format!("{} has no build for {}", agent.name, platform()))?
        .clone();
    let expected = binary
        .sha256
        .as_deref()
        .context("The publisher lists no checksum for this build, so Alt will not install it")?
        .to_owned();
    let kind = archive_kind(&binary.archive)
        .context("Alt cannot unpack this archive type; use the publisher's installer")?;
    let url = reqwest::Url::parse(&binary.archive)?;
    ensure!(url.scheme() == "https", "Agent downloads must use HTTPS");
    let folder = agent.folder(root)?;
    let command = relative(&binary.cmd)?;
    let parent = folder.parent().context("Invalid agent folder")?.to_owned();
    private_dir(&root.join("agents"))?;
    private_dir(&parent)?;
    progress(Progress {
        stage: format!("Finding {}", agent.name),
        ..Progress::default()
    });
    let response = models::client()?
        .get(url)
        .header(reqwest::header::ACCEPT_ENCODING, "identity")
        .send()
        .await
        .context("Cannot reach the publisher's download host")?
        .error_for_status()?;
    let size = response
        .content_length()
        .context("The publisher did not state the download size")?;
    ensure!(
        size <= 2 * 1024 * 1024 * 1024,
        "The download is larger than 2 GB"
    );
    drop(response);
    let archive = parent.join(format!("{expected}.download"));
    models::download_verified(
        &binary.archive,
        &archive,
        size,
        &expected,
        cancel.clone(),
        &mut progress,
    )
    .await?;
    progress(Progress {
        received: size,
        total: size,
        stage: format!("Installing {}", agent.name),
    });
    tokio::task::spawn_blocking(move || -> Result<PathBuf> {
        let temp = tempfile::tempdir_in(&parent)?;
        match kind {
            Archive::TarGz => {
                let gzip = flate2::read::GzDecoder::new(std::fs::File::open(&archive)?);
                tar::Archive::new(gzip)
                    .unpack(temp.path())
                    .context("Could not unpack the verified download")?;
            }
            Archive::Raw => {
                std::fs::copy(&archive, temp.path().join(&command))?;
            }
        }
        let program = temp.path().join(&command);
        ensure!(
            program.is_file(),
            "The verified download has no {}",
            command.display()
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))?;
        }
        let previous = tempfile::tempdir_in(&parent)?;
        if folder.exists() {
            std::fs::rename(&folder, previous.path().join("old"))?;
        }
        std::fs::rename(temp.keep(), &folder)?;
        // The verified copy is unpacked; keep the disk for the user.
        let _ = std::fs::remove_file(&archive);
        Ok(folder.join(command))
    })
    .await?
}

#[derive(Default, Serialize, Deserialize)]
struct Custom {
    #[serde(default)]
    agents: BTreeMap<String, Vec<String>>,
}
fn custom(root: &Path) -> Result<Custom> {
    let path = root.join("agents.toml");
    if !path.exists() {
        return Ok(Custom::default());
    }
    toml::from_str(&std::fs::read_to_string(path)?).context("agents.toml is not readable")
}

/// Register any ACP program by command line, for example `my-agent --acp`.
pub fn add_custom(root: &Path, name: &str, command: &str) -> Result<Agent> {
    let id: String = name
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let id = format!("custom-{}", id.trim_matches('-'));
    ensure!(
        safe_id(&id) && id.len() > 7,
        "Give the agent a short name with letters or digits"
    );
    let words = split_command(command)?;
    ensure!(!words.is_empty(), "Enter the command that starts the agent");
    let mut all = custom(root)?;
    all.agents.insert(id.clone(), words.clone());
    atomic_write(
        &root.join("agents.toml"),
        toml::to_string_pretty(&all)?.as_bytes(),
    )?;
    Ok(custom_agent(id, words))
}
fn custom_agent(id: String, words: Vec<String>) -> Agent {
    Agent {
        name: id
            .trim_start_matches("custom-")
            .split('-')
            .map(|w| match w.split_at_checked(1) {
                Some((first, rest)) => format!("{}{rest}", first.to_uppercase()),
                None => w.to_owned(),
            })
            .collect::<Vec<_>>()
            .join(" "),
        version: "custom".into(),
        description: format!("Your command: {}", words.join(" ")),
        website: None,
        license: None,
        distribution: Distribution::default(),
        command: Some(words),
        id,
    }
}
/// Split a command line on spaces, honouring simple quotes. No shell runs.
pub fn split_command(text: &str) -> Result<Vec<String>> {
    let (mut words, mut word, mut quote, mut open) = (Vec::new(), String::new(), None, false);
    for c in text.trim().chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                open = true;
            }
            (None, c) if c.is_whitespace() => {
                if open || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                open = false;
            }
            (None, c) => word.push(c),
        }
    }
    ensure!(quote.is_none(), "The command has an unclosed quote");
    if open || !word.is_empty() {
        words.push(word);
    }
    Ok(words)
}

fn parse(value: Value) -> Result<Vec<Agent>> {
    let rows = value["agents"]
        .as_array()
        .context("The agent list has no agents")?;
    let mut agents: Vec<Agent> = rows
        .iter()
        // One malformed or newer entry must not hide every other agent.
        .filter_map(|row| serde_json::from_value::<Agent>(row.clone()).ok())
        .filter(|a| safe_id(&a.id) && a.id != "opencode-v2")
        .map(|mut a| {
            a.command = None;
            a.name = crate::display_text(&a.name);
            a.description = crate::display_text(&a.description);
            a
        })
        .collect();
    ensure!(!agents.is_empty(), "The agent list is empty");
    let rank = |a: &Agent| {
        FACTS
            .iter()
            .position(|f| f.id == a.id)
            .unwrap_or(FACTS.len())
    };
    agents.sort_by(|a, b| rank(a).cmp(&rank(b)).then(a.name.cmp(&b.name)));
    Ok(agents)
}

/// Every known agent: the refreshed list if there is one, else the bundled
/// list, plus the user's own commands.
pub fn all(root: &Path) -> Vec<Agent> {
    let mut agents = std::fs::read(root.join("agents/registry.json"))
        .ok()
        .and_then(|bytes| parse(serde_json::from_slice(&bytes).ok()?).ok())
        .unwrap_or_else(|| {
            parse(serde_json::from_str(BUNDLED).expect("bundled agent list"))
                .expect("bundled agent list")
        });
    if let Ok(custom) = custom(root) {
        agents.extend(
            custom
                .agents
                .into_iter()
                .filter(|(id, _)| safe_id(id))
                .map(|(id, words)| custom_agent(id, words)),
        );
    }
    agents
}
pub fn find(root: &Path, id: &str) -> Result<Agent> {
    let id = id.trim().trim_start_matches(SCHEME);
    let short = |a: &Agent| {
        a.id == id
            || a.name.eq_ignore_ascii_case(id)
            || a.id.trim_end_matches("-acp") == id
            || fact(&a.id)
                .and_then(|f| f.local)
                .is_some_and(|(n, _)| n == id)
    };
    all(root)
        .into_iter()
        .find(short)
        .with_context(|| format!("Unknown agent `{id}`. `alt agents` lists them"))
}

/// Fetch the current public list. Explicit only; versions and checksums change.
pub async fn refresh(root: &Path) -> Result<usize> {
    let response = models::client()?
        .get(REGISTRY_URL)
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await
        .context("Cannot reach the agent list")?
        .error_for_status()?;
    ensure!(
        response.content_length().is_none_or(|n| n < 4 << 20),
        "The agent list is unexpectedly large"
    );
    let value: Value = response.json().await?;
    let count = parse(value.clone())?.len();
    private_dir(&root.join("agents"))?;
    atomic_write(
        &root.join("agents/registry.json"),
        &serde_json::to_vec(&value)?,
    )?;
    Ok(count)
}

/// One thing the user can switch on a live agent: its model, effort or mode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Control {
    pub id: String,
    pub name: String,
    pub kind: ControlKind,
    pub current: String,
    pub options: Vec<ControlOption>,
    /// False when the agent offers it through `session/set_mode` or
    /// `session/set_model` instead of a config option.
    pub config: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ControlKind {
    Model,
    Effort,
    Mode,
    Other,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ControlOption {
    pub value: String,
    pub name: String,
    pub description: String,
}
impl Control {
    pub fn label(&self) -> &str {
        self.options
            .iter()
            .find(|o| o.value == self.current)
            .map_or(self.current.as_str(), |o| o.name.as_str())
    }
    pub fn has(&self, value: &str) -> bool {
        self.options.iter().any(|o| o.value == value)
    }
}

fn text(value: &Value) -> String {
    crate::display_text(value.as_str().unwrap_or_default())
}
fn option(value: &Value, id: &str) -> Option<ControlOption> {
    let raw = value[id].as_str()?.to_owned();
    let name = text(&value["name"]);
    Some(ControlOption {
        name: if name.is_empty() { raw.clone() } else { name },
        description: text(&value["description"]),
        value: raw,
    })
}

/// Normalise the three ways agents describe their switches (config options,
/// modes and models) into one list. Config options win when both are present.
pub fn controls(session: &Value) -> Vec<Control> {
    let mut out = Vec::new();
    for row in session["configOptions"].as_array().into_iter().flatten() {
        let Some(id) = row["id"].as_str() else {
            continue;
        };
        let kind = match row["category"].as_str().unwrap_or(id) {
            "model" => ControlKind::Model,
            "mode" => ControlKind::Mode,
            "thought_level" | "effort" | "reasoning_effort" => ControlKind::Effort,
            _ => ControlKind::Other,
        };
        let (current, options) = if row["type"] == "boolean" {
            let choice = |value: &str, name: &str| ControlOption {
                value: value.into(),
                name: name.into(),
                description: String::new(),
            };
            (
                row["currentValue"].as_bool().unwrap_or(false).to_string(),
                vec![choice("true", "On"), choice("false", "Off")],
            )
        } else {
            let options = row["options"]
                .as_array()
                .into_iter()
                .flatten()
                // Options may be grouped by provider.
                .flat_map(|o| match o["options"].as_array() {
                    Some(group) => group.clone(),
                    None => vec![o.clone()],
                })
                .filter_map(|o| option(&o, "value"))
                .collect();
            (
                row["currentValue"].as_str().unwrap_or_default().to_owned(),
                options,
            )
        };
        out.push(Control {
            id: id.into(),
            name: text(&row["name"]),
            kind,
            current,
            options,
            config: true,
        });
    }
    for (kind, key, current, list, id, name) in [
        (
            ControlKind::Mode,
            "modes",
            "currentModeId",
            "availableModes",
            "id",
            "Mode",
        ),
        (
            ControlKind::Model,
            "models",
            "currentModelId",
            "availableModels",
            "modelId",
            "Model",
        ),
    ] {
        if out.iter().any(|c| c.kind == kind) || !session[key].is_object() {
            continue;
        }
        let state = &session[key];
        out.push(Control {
            id: key.into(),
            name: name.into(),
            kind,
            current: state[current].as_str().unwrap_or_default().into(),
            options: state[list]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|o| option(o, id))
                .collect(),
            config: false,
        });
    }
    out.retain(|c| !c.options.is_empty());
    out
}

/// The agent mode that matches Alt's access setting, if the agent has one.
/// Guided means the agent must ask first (Codex calls that mode read-only);
/// Review only means it must not change files.
/// Full access leaves the agent's own default in place.
pub fn mode_for(policy: crate::project::Policy, modes: &Control) -> Option<String> {
    let wanted: &[&str] = match policy {
        crate::project::Policy::ReviewOnly => &["plan", "read-only", "ask", "architect"],
        crate::project::Policy::Guided => &["default", "manual", "agent", "read-only", "code"],
        crate::project::Policy::Trusted => return None,
    };
    wanted
        .iter()
        .find_map(|want| {
            modes.options.iter().find(|o| {
                let id = o.value.rsplit(['#', '/']).next().unwrap_or(&o.value);
                id.eq_ignore_ascii_case(want)
            })
        })
        .map(|o| o.value.clone())
}

/// A sign-in choice the agent itself offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SignIn {
    pub id: String,
    pub name: String,
    pub description: String,
    /// The vendor's own sign-in command, run in the user's terminal.
    pub terminal: Option<Terminal>,
    /// Needs an API key variable rather than an account.
    pub api_key: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Terminal {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}
pub fn sign_ins(init: &Value, launch: &Launch) -> Vec<SignIn> {
    init["authMethods"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m["id"].as_str()?.to_owned();
            let words = |v: &Value| -> Vec<String> {
                v.as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| a.as_str().map(str::to_owned))
                    .collect()
            };
            let legacy = &m["_meta"]["terminal-auth"];
            let terminal = if m["type"] == "terminal" {
                // ACP: the same configured program, plus these arguments and
                // variables.
                let mut args = launch.args.clone();
                args.extend(words(&m["args"]));
                let mut env = launch.env.clone();
                for (name, value) in m["env"].as_object().into_iter().flatten() {
                    if let Some(value) = value.as_str() {
                        env.insert(name.clone(), value.into());
                    }
                }
                Some(Terminal {
                    program: launch.program.clone(),
                    args,
                    env,
                })
            } else {
                legacy["command"].as_str().map(|command| Terminal {
                    program: command.into(),
                    args: words(&legacy["args"]),
                    env: BTreeMap::new(),
                })
            };
            let api_key = m["type"] == "env_var"
                || m["_meta"]["api-key"].is_object()
                || id.contains("api-key");
            Some(SignIn {
                name: text(&m["name"]),
                description: text(&m["description"]),
                id,
                terminal,
                api_key,
            })
        })
        .collect()
}

/// The agent needs its owner to sign in before it accepts a session.
#[derive(Debug, Clone)]
pub struct SignInNeeded {
    pub agent: String,
    pub methods: Vec<SignIn>,
    pub reason: String,
}
impl std::fmt::Display for SignInNeeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} needs you to sign in. {}", self.agent, self.reason)
    }
}
impl std::error::Error for SignInNeeded {}

/// ACP reports a missing sign-in as error -32000; some agents only say so.
pub fn auth_error(error: &str) -> bool {
    let value: Value = serde_json::from_str(error).unwrap_or(Value::Null);
    let lower = error.to_lowercase();
    value["code"] == -32000
        || [
            "authentication required",
            "not logged in",
            "please run /login",
            "please log in",
            "invalid api key",
            "api key is missing",
        ]
        .iter()
        .any(|m| lower.contains(m))
}

/// A started agent with an open session.
pub struct Opened {
    pub engine: crate::engine::Engine,
    pub session_id: String,
    pub controls: Vec<Control>,
    /// The saved conversation could not be reopened by the agent itself, so the
    /// next message must carry it.
    pub fresh: bool,
}

pub fn initialize_params() -> Value {
    serde_json::json!({"protocolVersion":1,
        "clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false,"auth":{"terminal":true}},
        "clientInfo":{"name":"alt-cli","title":"Alt","version":env!("CARGO_PKG_VERSION")}})
}

/// Start the agent, open or reopen its session, and match Alt's access setting.
/// `sign_in` runs one of the agent's own non-terminal sign-in methods first.
pub async fn open(
    root: &Path,
    cwd: &Path,
    profile: &crate::config::Profile,
    policy: crate::project::Policy,
    resume: Option<&str>,
    sign_in: Option<&str>,
) -> Result<Opened> {
    use serde_json::json;
    use std::time::Duration;
    let id = profile
        .agent_id()
        .context("This connection is not an agent")?;
    let agent = find(root, id)?;
    let key = profile
        .api_key_env
        .as_deref()
        .map(|name| crate::keys::get(name).map(|value| (name, value)))
        .transpose()?;
    let launch = agent.launch(root, key.as_ref().map(|(n, v)| (*n, v.as_str())))?;
    {
        let (root, cwd) = (root.to_owned(), cwd.to_owned());
        tokio::task::spawn_blocking(move || crate::redteam::gate(&root, &cwd)).await??;
    }
    let mut engine = crate::engine::Engine::agent(&launch, cwd).await?;
    let init = engine
        .call_within("initialize", initialize_params(), Duration::from_secs(300))
        .await
        .with_context(|| {
            format!(
                "{} did not start. Command: {}",
                agent.name,
                launch.describe()
            )
        })?;
    engine.sees = crate::engine::sees(&init);
    ensure!(
        init["protocolVersion"] == 1,
        "{} speaks a newer protocol than Alt; update Alt or choose an older version",
        agent.name
    );
    let methods = sign_ins(&init, &launch);
    let method = sign_in
        .map(str::to_owned)
        // A chosen key is the user's explicit choice of the key method.
        .or_else(|| {
            key.as_ref()
                .and_then(|_| methods.iter().find(|m| m.api_key).map(|m| m.id.clone()))
        });
    if let Some(method) = method {
        engine
            .call_within(
                "authenticate",
                json!({"methodId":method}),
                Duration::from_secs(600),
            )
            .await
            .map_err(|e| {
                anyhow::Error::new(SignInNeeded {
                    agent: agent.name.clone(),
                    methods: methods.clone(),
                    reason: plain_error(&e.to_string()),
                })
            })?;
    }
    let servers = crate::extensions::for_agent(root, policy)?;
    let capabilities = &init["agentCapabilities"];
    let mut reopened = None;
    if let Some(saved) = resume {
        let method = if capabilities["sessionCapabilities"]["resume"].is_object() {
            Some("session/resume")
        } else if capabilities["loadSession"] == true {
            Some("session/load")
        } else {
            None
        };
        if let Some(method) = method {
            match engine
                .call_within(
                    method,
                    json!({"sessionId":saved,"cwd":cwd,"mcpServers":servers}),
                    Duration::from_secs(120),
                )
                .await
            {
                Ok(value) => reopened = Some((saved.to_owned(), value)),
                Err(error) if auth_error(&error.to_string()) => {
                    return Err(needs_sign_in(&agent, methods, &error));
                }
                // The agent may have deleted it. Alt still has the transcript.
                Err(_) => {}
            }
        }
    }
    let fresh = resume.is_some() && reopened.is_none();
    let (session_id, value) = match reopened {
        Some(found) => found,
        None => {
            let value = engine
                .call_within(
                    "session/new",
                    json!({"cwd":cwd,"mcpServers":servers}),
                    Duration::from_secs(120),
                )
                .await
                .map_err(|error| {
                    if auth_error(&error.to_string()) {
                        needs_sign_in(&agent, methods.clone(), &error)
                    } else {
                        anyhow::anyhow!(
                            "{} could not open a session: {}",
                            agent.name,
                            plain_error(&error.to_string())
                        )
                    }
                })?;
            let id = value["sessionId"]
                .as_str()
                .context("The agent returned no session")?
                .to_owned();
            (id, value)
        }
    };
    let mut opened = Opened {
        engine,
        session_id,
        controls: controls(&value),
        fresh,
    };
    let mut wanted = Vec::new();
    if let Some(modes) = opened.controls.iter().find(|c| c.kind == ControlKind::Mode)
        && let Some(mode) = mode_for(policy, modes)
    {
        wanted.push((modes.id.clone(), mode));
    }
    // A reopened session keeps the model and options it was using.
    let chosen = resume.is_none() || fresh;
    if chosen
        && profile.model != "default"
        && let Some(models) = opened
            .controls
            .iter()
            .find(|c| c.kind == ControlKind::Model)
    {
        wanted.push((models.id.clone(), profile.model.clone()));
    }
    wanted.extend(
        profile
            .agent_options
            .iter()
            .filter(|_| chosen)
            .map(|(k, v)| (k.clone(), v.clone())),
    );
    for (id, value) in wanted {
        let Some(control) = opened.controls.iter().find(|c| c.id == id).cloned() else {
            continue;
        };
        if control.current == value || !control.has(&value) {
            continue;
        }
        let session = opened.session_id.clone();
        set_control(
            &mut opened.engine,
            &session,
            &mut opened.controls,
            &control,
            &value,
        )
        .await
        .with_context(|| format!("{} refused {}", agent.name, control.name))?;
    }
    Ok(opened)
}

fn needs_sign_in(agent: &Agent, methods: Vec<SignIn>, error: &anyhow::Error) -> anyhow::Error {
    anyhow::Error::new(SignInNeeded {
        agent: agent.name.clone(),
        methods,
        reason: plain_error(&error.to_string()),
    })
}

/// JSON-RPC errors arrive as JSON; show their message, not the envelope.
pub fn plain_error(error: &str) -> String {
    let Ok(value) = serde_json::from_str::<Value>(error) else {
        return crate::display_text(error);
    };
    let message = value["message"].as_str().unwrap_or(error);
    let detail = ["details", "message", "error"]
        .iter()
        .find_map(|k| value["data"][*k].as_str())
        .or_else(|| value["data"].as_str())
        .filter(|d| !message.contains(d));
    crate::display_text(&match detail {
        Some(detail) => format!("{message}: {detail}"),
        None => message.to_owned(),
    })
}

/// Switch a model, effort or mode on a live session.
pub async fn set_control(
    engine: &mut crate::engine::Engine,
    session: &str,
    all: &mut Vec<Control>,
    control: &Control,
    value: &str,
) -> Result<()> {
    use serde_json::json;
    ensure!(
        control.has(value),
        "{} is not offered for {}",
        value,
        control.name
    );
    let (method, params) = if control.config {
        let typed = match (control.kind, value) {
            (_, "true" | "false") if control.options.len() == 2 && control.has("true") => {
                json!(value == "true")
            }
            _ => json!(value),
        };
        let mut params = json!({"sessionId":session,"configId":control.id,"value":typed});
        if typed.is_boolean() {
            params["type"] = json!("boolean");
        }
        ("session/set_config_option", params)
    } else if control.kind == ControlKind::Mode {
        (
            "session/set_mode",
            json!({"sessionId":session,"modeId":value}),
        )
    } else {
        (
            "session/set_model",
            json!({"sessionId":session,"modelId":value}),
        )
    };
    let reply = engine
        .call(method, params)
        .await
        .map_err(|e| anyhow::anyhow!(plain_error(&e.to_string())))?;
    // A new model can change the other options; the reply carries the full set.
    if reply["configOptions"].is_array() {
        merge(all, controls(&reply));
    }
    if let Some(current) = all.iter_mut().find(|c| c.id == control.id)
        && !reply["configOptions"].is_array()
    {
        current.current = value.into();
    }
    Ok(())
}

/// Replace every config option, keeping switches the update does not describe.
pub fn merge(all: &mut Vec<Control>, update: Vec<Control>) {
    let kept: Vec<Control> = all
        .iter()
        .filter(|c| !c.config && !update.iter().any(|u| u.kind == c.kind))
        .cloned()
        .collect();
    *all = update;
    all.extend(kept);
}

/// Apply a live update to the switches; true if anything changed.
pub fn observe(all: &mut Vec<Control>, update: &Value) -> bool {
    match update["sessionUpdate"].as_str() {
        Some("config_option_update") => {
            let next = controls(update);
            if next.is_empty() {
                return false;
            }
            merge(all, next);
            true
        }
        Some("current_mode_update") => {
            let Some(mode) = update["currentModeId"].as_str() else {
                return false;
            };
            match all.iter_mut().find(|c| c.kind == ControlKind::Mode) {
                Some(control) if control.current != mode => {
                    control.current = mode.into();
                    true
                }
                _ => false,
            }
        }
        _ => false,
    }
}

/// Review only holds even for an agent that has no read-only mode of its own.
pub fn blocked(policy: crate::project::Policy, params: &Value) -> bool {
    let kind = params["toolCall"]["kind"].as_str().unwrap_or("other");
    policy == crate::project::Policy::ReviewOnly
        && !matches!(kind, "read" | "search" | "fetch" | "think")
}

/// Whether an agent's request only reads, or edits files inside the project, as
/// far as the agent describes it. Commands, deletions and unknown requests do not
/// count, nor does an edit that names no file.
pub fn project_edit(params: &Value, cwd: &Path) -> bool {
    let call = &params["toolCall"];
    // Agents name files as locations, in the diff they show, or both.
    let places: Vec<&str> = ["locations", "content"]
        .iter()
        .filter_map(|part| call[*part].as_array())
        .flatten()
        .filter_map(|l| l["path"].as_str())
        .collect();
    let inside = |p: &&str| {
        let path = Path::new(p);
        let path = if path.is_absolute() {
            path.to_owned()
        } else {
            cwd.join(path)
        };
        if path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return false;
        }
        // The nearest folder that exists shows where a link really leads.
        path.ancestors()
            .find_map(|a| a.canonicalize().ok())
            .is_some_and(|real| real.starts_with(cwd))
            && !path
                .strip_prefix(cwd)
                .is_ok_and(|rel| rel.starts_with(".git"))
    };
    match call["kind"].as_str() {
        Some("read" | "search" | "think") => places.iter().all(inside),
        Some("edit" | "move") => !places.is_empty() && places.iter().all(inside),
        _ => false,
    }
}

/// The part of a conversation another source needs to continue it, newest last
/// and bounded. Tool output is omitted: the files on disk are the current truth.
pub fn handoff(messages: &[(String, String)], from: &str, limit: usize) -> String {
    let mut kept = Vec::new();
    let mut size = 0;
    for (role, text) in messages.iter().rev() {
        let mut body: String = text.chars().take(6000).collect();
        if body.len() < text.len() {
            body.push_str(" […]");
        }
        let entry = format!("{role}: {body}");
        let room = limit - size;
        if entry.len() > room {
            // Part of the newest message is worth more than no transcript.
            if kept.is_empty() {
                let mut end = room.saturating_sub(8);
                while !entry.is_char_boundary(end) {
                    end -= 1;
                }
                kept.push(format!("{} […]", &entry[..end]));
            }
            break;
        }
        size += entry.len();
        kept.push(entry);
    }
    if kept.is_empty() {
        return String::new();
    }
    let omitted = messages.len() - kept.len();
    kept.reverse();
    format!(
        "This conversation started with {from} and continues with you. Below is its transcript{}. The project files on disk are current; check them rather than trusting the transcript.\n\n{}",
        if omitted > 0 {
            format!(" ({omitted} earlier messages omitted)")
        } else {
            String::new()
        },
        kept.join("\n\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(id: &str) -> Agent {
        parse(serde_json::from_str(BUNDLED).unwrap())
            .unwrap()
            .into_iter()
            .find(|a| a.id == id)
            .unwrap()
    }

    #[test]
    fn bundled_list_leads_with_the_well_known_subscriptions() {
        let agents = parse(serde_json::from_str(BUNDLED).unwrap()).unwrap();
        assert!(agents.len() > 40);
        assert_eq!(
            agents
                .iter()
                .take(3)
                .map(|a| a.id.as_str())
                .collect::<Vec<_>>(),
            ["claude-acp", "codex-acp", "antigravity-acp"]
        );
        for fact in FACTS {
            assert!(agents.iter().any(|a| a.id == fact.id), "{}", fact.id);
        }
    }

    #[test]
    fn a_plan_never_turns_into_api_billing_unless_a_key_was_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let mut agent = entry("claude-acp");
        agent.command = Some(vec!["/bin/true".into()]);
        let launch = agent.launch(dir.path(), None).unwrap();
        assert!(launch.remove_env.contains(&"ANTHROPIC_API_KEY".to_string()));
        assert!(launch.env.is_empty());
        let launch = agent
            .launch(dir.path(), Some(("ANTHROPIC_API_KEY", "k")))
            .unwrap();
        assert!(!launch.remove_env.contains(&"ANTHROPIC_API_KEY".to_string()));
        assert_eq!(launch.env["ANTHROPIC_API_KEY"], "k");
    }

    #[test]
    fn downloads_need_a_checksum_and_stay_inside_their_folder() {
        assert!(relative("../../bin/sh").is_err());
        assert!(relative("/bin/sh").is_err());
        assert_eq!(relative("./dist/x").unwrap(), Path::new("dist/x"));
        assert_eq!(archive_kind("https://h/a.tar.gz?x=1"), Some(Archive::TarGz));
        assert_eq!(archive_kind("https://h/a.zip"), None);
        assert_eq!(archive_kind("https://h/tool-linux"), Some(Archive::Raw));
        let mut agent = entry("antigravity-acp");
        agent.id = "zz".into();
        for binary in agent.distribution.binary.values_mut() {
            binary.cmd = "./zz-not-installed".into();
            binary.sha256 = None;
        }
        let dir = tempfile::tempdir().unwrap();
        if agent.distribution.binary.contains_key(&platform()) {
            assert!(
                matches!(agent.readiness(dir.path(), None), Readiness::Unavailable(r) if r.contains("checksum"))
            );
        }
    }

    #[test]
    fn custom_commands_are_split_without_a_shell_and_saved() {
        assert_eq!(
            split_command("a 'b c' \"\" d").unwrap(),
            ["a", "b c", "", "d"]
        );
        assert!(split_command("a 'b").is_err());
        let dir = tempfile::tempdir().unwrap();
        add_custom(dir.path(), "My Agent", "/bin/true --acp").unwrap();
        let agent = find(dir.path(), "custom-my-agent").unwrap();
        assert_eq!(
            agent.launch(dir.path(), None).unwrap().describe(),
            "/bin/true --acp"
        );
        assert!(add_custom(dir.path(), "??", "x").is_err());
    }

    #[test]
    fn unattended_edits_stay_in_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().canonicalize().unwrap();
        std::os::unix::fs::symlink("/etc", cwd.join("link")).unwrap();
        let ask = |kind: &str, paths: &[&str]| {
            let places: Vec<_> = paths.iter().map(|p| json!({"path":p})).collect();
            project_edit(&json!({"toolCall":{"kind":kind,"locations":places}}), &cwd)
        };
        let file = cwd.join("new/a.txt");
        let file = file.to_str().unwrap();
        assert!(ask("edit", &[file]) && ask("edit", &["a.txt"]) && ask("read", &[]));
        for (kind, paths) in [
            ("edit", vec![]),
            ("edit", vec![file, "/etc/passwd"]),
            ("edit", vec!["../a.txt"]),
            ("edit", vec!["link/passwd"]),
            ("edit", vec![".git/hooks/pre-commit"]),
            ("read", vec!["/etc/shadow"]),
            ("execute", vec![file]),
            ("delete", vec![file]),
            ("other", vec![]),
        ] {
            assert!(!ask(kind, &paths), "{kind} {paths:?}");
        }
        // A diff that leads elsewhere outweighs a harmless location.
        let shown = |diff: &str| {
            json!({"toolCall":{"kind":"edit","locations":[{"path":"a.txt"}],
                "content":[{"type":"diff","path":diff}]}})
        };
        assert!(project_edit(&shown("b.txt"), &cwd));
        assert!(!project_edit(&shown("/etc/passwd"), &cwd));
    }

    #[test]
    fn controls_merge_modes_models_and_grouped_options() {
        let found = controls(&json!({
            "modes":{"currentModeId":"auto","availableModes":[{"id":"default","name":"Manual"},{"id":"auto","name":"Auto"},{"id":"plan","name":"Plan"}]},
            "configOptions":[
                {"id":"model","name":"Model","category":"model","type":"select","currentValue":"b","options":[{"group":"g","options":[{"value":"a","name":"A"},{"value":"b","name":"B"}]}]},
                {"id":"fast","name":"Fast","type":"boolean","currentValue":true}]}));
        assert_eq!(found.len(), 3);
        assert_eq!(found[0].label(), "B");
        assert_eq!(found[1].label(), "On");
        let modes = &found[2];
        assert!(!modes.config);
        use crate::project::Policy;
        assert_eq!(mode_for(Policy::Guided, modes).as_deref(), Some("default"));
        assert_eq!(mode_for(Policy::ReviewOnly, modes).as_deref(), Some("plan"));
        assert_eq!(mode_for(Policy::Trusted, modes), None);
    }

    #[test]
    fn sign_in_uses_the_vendors_own_command() {
        let launch = Launch {
            program: "/usr/bin/npx".into(),
            args: vec!["-y".into(), "pkg@1".into(), "--acp".into()],
            env: BTreeMap::new(),
            remove_env: vec![],
            origin: Origin::Package("npx"),
        };
        let methods = sign_ins(
            &json!({"authMethods":[
            {"id":"claude-login","name":"Log in","type":"terminal","args":["--cli"]},
            {"id":"copilot-login","name":"Copilot","_meta":{"terminal-auth":{"command":"/x/copilot","args":["login"]}}},
            {"id":"chat-gpt","name":"ChatGPT"},
            {"id":"api-key","name":"Key"}]}),
            &launch,
        );
        assert_eq!(
            methods[0].terminal.as_ref().unwrap().args,
            ["-y", "pkg@1", "--acp", "--cli"]
        );
        assert_eq!(
            methods[1].terminal.as_ref().unwrap().program,
            Path::new("/x/copilot")
        );
        assert!(methods[2].terminal.is_none() && !methods[2].api_key);
        assert!(methods[3].api_key);
        assert!(auth_error(
            r#"{"code":-32000,"message":"Authentication required"}"#
        ));
        assert!(!auth_error("rate limited"));
    }
}
