use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub default_profile: String,
    pub profiles: BTreeMap<String, Profile>,
    #[serde(skip)]
    pub loaded: Loaded,
}

/// Settings as this program last read or wrote them. Two windows share one file,
/// so a save writes only what this window changed and keeps the rest of the file:
/// otherwise an old window would bring back, say, Full access.
#[derive(Debug, Default)]
pub struct Loaded(std::sync::Mutex<Option<toml::Table>>);
impl Clone for Loaded {
    fn clone(&self) -> Self {
        Self(std::sync::Mutex::new(
            self.0.lock().expect("loaded settings").clone(),
        ))
    }
}
impl Loaded {
    fn note<T: Serialize>(&self, value: &T) -> Result<()> {
        *self.0.lock().expect("loaded settings") = Some(toml::Table::try_from(value)?);
        Ok(())
    }
}
/// Apply the difference between `was` and `now` to `kept`.
fn merge(kept: &mut toml::Table, was: &toml::Table, now: &toml::Table) {
    kept.retain(|key, _| now.contains_key(key) || !was.contains_key(key));
    for (key, value) in now {
        match (kept.get_mut(key), was.get(key), value) {
            (_, Some(old), new) if old == new => {}
            (
                Some(toml::Value::Table(kept)),
                Some(toml::Value::Table(was)),
                toml::Value::Table(now),
            ) => merge(kept, was, now),
            _ => {
                kept.insert(key.clone(), value.clone());
            }
        }
    }
}
/// The file's settings with this window's changes, and the lock to write them under.
fn combined<T: Serialize + serde::de::DeserializeOwned>(
    root: &Path,
    file: &str,
    now: &T,
    loaded: &Loaded,
) -> Result<(T, std::fs::File)> {
    private_dir(root)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("settings.lock"))?;
    fs2::FileExt::lock_exclusive(&lock)?;
    let mine = toml::Table::try_from(now)?;
    let was = loaded.0.lock().expect("loaded settings").clone();
    // An unreadable file is replaced, as it always was; recovery keeps a copy.
    let kept = std::fs::read_to_string(root.join(file))
        .ok()
        .and_then(|text| toml::from_str::<T>(&text).ok())
        .and_then(|value| toml::Table::try_from(&value).ok());
    let table = match (was, kept) {
        (Some(was), Some(mut kept)) => {
            merge(&mut kept, &was, &mine);
            kept
        }
        _ => mine,
    };
    Ok((table.try_into()?, lock))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub provider: Provider,
    /// API root including /v1 for OpenAI-compatible servers; server root for Ollama.
    pub endpoint: String,
    pub model: String,
    pub context_tokens: u32,
    pub max_turns: u32,
    /// A claim supplied by the user/publisher, not a capability assessment.
    #[serde(default)]
    pub uncensored: bool,
    pub api_key_env: Option<String>,
    /// A verified/imported artifact identifier in the local model library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_model: Option<String>,
    /// Missing older settings are materialized on the next save, preserving their allocation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inference: Option<crate::inference::Settings>,
    /// Saved choices for an agent connection (for example its effort level),
    /// keyed by the agent's own option id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub agent_options: BTreeMap<String, String>,
    /// Per-launch key of an Alt-owned runtime. Never saved.
    #[serde(skip)]
    pub runtime_key: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    /// Any OpenAI-compatible chat-completions server.
    Openai,
    Ollama,
    /// Anthropic's Messages API, spoken natively.
    Anthropic,
    /// A vendor's own agent program over ACP (subscriptions); `agent://ID`.
    Agent,
}
impl Provider {
    pub fn label(self) -> &'static str {
        match self {
            Self::Openai => "OpenAI-compatible API",
            Self::Ollama => "Ollama",
            Self::Anthropic => "Anthropic API",
            Self::Agent => "Agent (your subscription)",
        }
    }
}

impl Profile {
    /// The agent id of an agent connection.
    pub fn agent_id(&self) -> Option<&str> {
        (self.provider == Provider::Agent)
            .then(|| self.endpoint.strip_prefix(crate::agents::SCHEME))
            .flatten()
    }
    /// A connection to an agent; the agent owns its model, context and limits.
    pub fn agent(agent: &crate::agents::Agent, api_key_env: Option<String>) -> Self {
        Self {
            provider: Provider::Agent,
            endpoint: agent.endpoint(),
            model: "default".into(),
            context_tokens: 200_000,
            max_turns: 100,
            uncensored: false,
            api_key_env,
            local_model: None,
            inference: None,
            agent_options: BTreeMap::new(),
            runtime_key: None,
        }
    }
    /// The field holds a variable's name. Someone who pastes the key itself there
    /// must not find it saved, shown or repeated in an error.
    fn check_key_name(&self) -> Result<()> {
        let Some(name) = &self.api_key_env else {
            return Ok(());
        };
        let word = !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        let has = |class: fn(&char) -> bool| name.chars().any(|c| class(&c));
        let secret = name.len() > 24
            && has(char::is_ascii_lowercase)
            && (has(char::is_ascii_uppercase) || has(char::is_ascii_digit));
        if !word || secret {
            bail!(
                "That looks like a key, not the name of one. Enter a name such as OPENAI_API_KEY here, and paste the key itself under Sources → API keys"
            );
        }
        Ok(())
    }
    pub fn validate(&self) -> Result<()> {
        if self.provider == Provider::Agent {
            self.check_key_name()?;
            if self.agent_id().is_none_or(str::is_empty) || self.model.trim().is_empty() {
                bail!("An agent connection needs an address like agent://claude-acp");
            }
            return Ok(());
        }
        self.check_key_name()?;
        let url = reqwest::Url::parse(&self.endpoint).context("Invalid endpoint URL")?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            bail!("Endpoint must be an HTTP(S) URL without credentials, query, or fragment");
        }
        if self.model.trim().is_empty() {
            bail!("A model name is required");
        }
        if self.context_tokens < 2048 || self.max_turns == 0 || self.max_turns > 100 {
            bail!("Use at least 2048 context tokens and between 1 and 100 turns");
        }
        self.effective_inference().validate(self)?;
        Ok(())
    }
    pub fn effective_inference(&self) -> crate::inference::Settings {
        self.inference
            .clone()
            .unwrap_or_else(|| crate::inference::Settings::legacy(self.context_tokens))
    }

    /// Direct measurements speak chat completions to a model server; an agent or
    /// a native Anthropic connection has none to measure.
    pub fn measurable(&self) -> Result<()> {
        if matches!(self.provider, Provider::Agent | Provider::Anthropic) {
            bail!(
                "This measurement needs a model server Alt can call directly (local, Ollama or OpenAI-compatible). This source is: {}",
                self.provider.label()
            );
        }
        Ok(())
    }

    pub fn models_url(&self) -> String {
        format!(
            "{}/{}",
            self.endpoint.trim_end_matches('/'),
            match self.provider {
                Provider::Openai => "models",
                Provider::Anthropic => "models?limit=1000",
                Provider::Ollama => "api/tags",
                Provider::Agent => "",
            }
        )
    }

    pub fn key(&self) -> Result<Option<String>> {
        if let Some(key) = &self.runtime_key {
            return Ok(Some(key.clone()));
        }
        self.api_key_env
            .as_ref()
            .map(|name| crate::keys::get(name))
            .transpose()
    }
}

impl Config {
    pub fn load(root: &Path) -> Result<Self> {
        if !root.join("config.toml").exists() {
            return Ok(Self::default());
        }
        Self::read(root)
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        for (name, profile) in &self.profiles {
            if name.trim().is_empty() || name.chars().any(char::is_control) {
                bail!("Give the connection a readable name");
            }
            profile.validate()?;
        }
        if !self.profiles.is_empty() && !self.profiles.contains_key(&self.default_profile) {
            bail!("Choose an existing connection as the default");
        }
        let (mut all, _lock) = combined(root, "config.toml", self, &self.loaded)?;
        // Another window may have removed the connection this one still uses.
        if let Some(mine) = self.profiles.get(&self.default_profile)
            && !all.profiles.contains_key(&all.default_profile)
        {
            all.default_profile = self.default_profile.clone();
            all.profiles
                .insert(self.default_profile.clone(), mine.clone());
        }
        atomic_write(
            &root.join("config.toml"),
            toml::to_string_pretty(&all)?.as_bytes(),
        )?;
        self.loaded.note(self)
    }

    pub fn upsert(&mut self, name: String, profile: Profile) -> Result<()> {
        profile.validate()?;
        if name.trim().is_empty() {
            bail!("Give this connection a name");
        }
        self.profiles.insert(name.clone(), profile);
        if self.default_profile.is_empty() {
            self.default_profile = name;
        }
        Ok(())
    }
    pub fn read(root: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(root.join("config.toml")).context(
            "No Alt configuration. Open `alt` for guided setup, or run `alt init --model MODEL`",
        )?;
        let mut config: Self = toml::from_str(&text).context("Invalid Alt configuration")?;
        config.loaded.note(&config)?;
        for profile in config.profiles.values_mut() {
            if profile.inference.is_none() && profile.provider != Provider::Agent {
                profile.inference = Some(profile.effective_inference());
            }
            // An earlier version could save a pasted key here. It never worked as
            // a name; the next save removes it.
            if profile.check_key_name().is_err() {
                profile.api_key_env = None;
            }
            profile.validate()?;
        }
        if !config.profiles.is_empty() && !config.profiles.contains_key(&config.default_profile) {
            bail!("The default connection is missing from the configuration");
        }
        Ok(config)
    }

    pub fn profile(&self, name: Option<&str>) -> Result<(&str, &Profile)> {
        self.profiles
            .get_key_value(name.unwrap_or(&self.default_profile))
            .map(|(name, profile)| (name.as_str(), profile))
            .context("Unknown profile; check config.toml")
    }

    pub fn create(root: &Path, profile: Profile) -> Result<()> {
        use std::io::Write;
        profile.validate()?;
        private_dir(root)?;
        let config = Self {
            default_profile: "local".into(),
            profiles: BTreeMap::from([("local".into(), profile)]),
            loaded: Loaded::default(),
        };
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join("config.toml"))
            .context("Configuration already exists or cannot be created")?;
        file.write_all(toml::to_string_pretty(&config)?.as_bytes())?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Preferences {
    pub access_policy: crate::project::Policy,
    pub project: PathBuf,
    pub recent_projects: Vec<PathBuf>,
    pub context_tokens: u32,
    pub max_turns: u32,
    pub mouse: bool,
    pub engine_path: Option<PathBuf>,
    pub runtime_path: Option<PathBuf>,
    pub tool_profile: crate::toolbox::ToolProfile,
    pub runtime: crate::runtime::Settings,
    pub workflow: crate::workflow::Mode,
    pub active_skill: Option<String>,
    pub instruction_version: Option<String>,
    #[serde(default = "default_theme")]
    pub theme: String,
    /// Saved layout mode: sidebar | top | bottom | split.
    #[serde(default = "default_layout")]
    pub layout: String,
    /// Bundled skills the user switched off. Off means the model is never
    /// offered them; nothing is deleted.
    #[serde(default)]
    pub skills_disabled: Vec<String>,
    /// Interface motion: full | reduced | off. `ALT_MOTION` overrides it.
    #[serde(default = "default_motion")]
    pub motion: String,
    #[serde(skip)]
    pub loaded: Loaded,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            access_policy: crate::project::Policy::default(),
            project: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            recent_projects: Vec::new(),
            context_tokens: 8192,
            max_turns: 12,
            mouse: true,
            engine_path: None,
            runtime_path: None,
            runtime: crate::runtime::Settings::default(),
            tool_profile: crate::toolbox::ToolProfile::default(),
            workflow: crate::workflow::Mode::default(),
            active_skill: None,
            instruction_version: None,
            theme: crate::tui::theme::DEFAULT.to_owned(),
            layout: default_layout(),
            skills_disabled: Vec::new(),
            motion: default_motion(),
            loaded: Loaded::default(),
        }
    }
}

impl Preferences {
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join("preferences.toml");
        let mut preferences: Self = if path.exists() {
            toml::from_str(&std::fs::read_to_string(&path)?)?
        } else {
            Self::default()
        };
        let inline_runtime = if path.exists() {
            toml::from_str::<toml::Value>(&std::fs::read_to_string(&path)?)?
                .get("runtime")
                .is_some()
        } else {
            false
        };
        if !inline_runtime && root.join("runtime.toml").exists() {
            preferences.runtime = (|| -> Result<crate::runtime::Settings> {
                let settings: crate::runtime::Settings =
                    toml::from_str(&std::fs::read_to_string(root.join("runtime.toml"))?)?;
                settings.validate()?;
                Ok(settings)
            })()
            .context("Could not load runtime.toml")?;
        }
        if !(2048..=1_048_576).contains(&preferences.context_tokens)
            || !(1..=100).contains(&preferences.max_turns)
        {
            bail!("Settings need 2,048–1,048,576 context tokens and 1–100 steps");
        }
        preferences.runtime.validate()?;
        preferences.loaded.note(&preferences)?;
        Ok(preferences)
    }
    pub fn save(&self, root: &Path) -> Result<()> {
        self.runtime.validate()?;
        let (all, _lock) = combined(root, "preferences.toml", self, &self.loaded)?;
        atomic_write(
            &root.join("preferences.toml"),
            toml::to_string_pretty(&all)?.as_bytes(),
        )?;
        self.loaded.note(self)
    }
    pub fn choose_project(&mut self, path: &Path) -> Result<()> {
        let path = path
            .canonicalize()
            .context("That folder does not exist or cannot be opened")?;
        if !path.is_dir() {
            bail!("Choose a folder, not a file");
        }
        self.recent_projects.retain(|p| p != &path);
        self.recent_projects.insert(0, path.clone());
        self.recent_projects.truncate(12);
        self.project = path;
        Ok(())
    }
}

fn default_theme() -> String {
    crate::tui::theme::DEFAULT.to_owned()
}

fn default_motion() -> String {
    "full".to_owned()
}

fn default_layout() -> String {
    "sidebar".to_owned()
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let parent = path.parent().context("File has no parent directory")?;
    private_dir(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|e| e.error)?;
    std::fs::File::open(parent)?.sync_all()?;
    Ok(())
}

pub fn data_dir() -> PathBuf {
    if let Some(path) = std::env::var_os("ALT_DATA_DIR") {
        return path.into();
    }
    if let Some(path) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(path).join("alt-cli");
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".local/share/alt-cli")
}

pub fn private_dir(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}
