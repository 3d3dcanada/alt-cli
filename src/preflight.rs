//! Look over everything Alt needs, without sending a message to any model.
use crate::{
    agents::{self, ControlKind, Readiness},
    config::{Config, Preferences, Profile},
    display_text, extensions, keys, models,
    project::Policy,
    redteam, runtime, sandbox, schedule,
};
use anyhow::Result;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mark {
    Good,
    /// Works, or is optional; worth knowing.
    Note,
    Bad,
}
impl Mark {
    pub fn sign(self) -> &'static str {
        match self {
            Self::Good => "✓",
            Self::Note => "•",
            Self::Bad => "✗",
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Line {
    pub mark: Mark,
    pub what: String,
    pub said: String,
    /// The interface's action that deals with it, or nothing.
    #[serde(default)]
    pub fix: String,
    #[serde(default)]
    pub state: Value,
}
impl Line {
    fn new(mark: Mark, what: &str, said: impl AsRef<str>) -> Self {
        Self {
            mark,
            what: what.into(),
            said: display_text(said.as_ref()).trim().to_owned(),
            fix: String::new(),
            state: json!({}),
        }
    }
    fn fix(mut self, action: &str) -> Self {
        self.fix = action.into();
        self
    }
    fn about(mut self, state: Value) -> Self {
        self.state = state;
        self
    }
}

/// How long a source may take.
const SOURCE_TIME: Duration = Duration::from_secs(150);

/// Check every source at once and everything around them. `done` hears how many
/// sources have answered.
pub async fn look(
    root: &Path,
    requested_engine: &Path,
    project: &Path,
    done: impl Fn(usize, usize),
) -> Result<Vec<Line>> {
    let (config, unreadable) = match Config::load(root) {
        Ok(config) => (config, None),
        Err(error) => (Config::default(), Some(format!("{error:#}"))),
    };
    let preferences = Preferences::load(root)?;
    let total = config.profiles.len();
    let mut answered = 0;
    let mut sources = Vec::new();
    // Each check owns what it needs, so that it can run on any thread.
    let waiting: Vec<_> = config
        .profiles
        .iter()
        .enumerate()
        .map(|(at, (name, profile))| {
            let (name, profile) = (name.clone(), profile.clone());
            let (root, preferences) = (root.to_owned(), preferences.clone());
            async move {
                let checked = source(&root, &preferences, &name, &profile);
                let line = tokio::time::timeout(SOURCE_TIME, checked)
                    .await
                    .unwrap_or_else(|_| Line::new(Mark::Bad, &name, "It did not answer in time"));
                let line = if line.fix.is_empty() {
                    line.fix("source-menu")
                } else {
                    line
                };
                (at, line.about(json!({"name":name})))
            }
        })
        .collect();
    let mut checks = futures_util::stream::iter(waiting).buffer_unordered(4);
    done(0, total);
    while let Some(line) = checks.next().await {
        sources.push(line);
        answered += 1;
        done(answered, total);
    }
    drop(checks);
    sources.sort_by_key(|(at, _)| *at);
    let mut lines: Vec<Line> = sources.into_iter().map(|(_, line)| line).collect();
    if let Some(error) = unreadable {
        lines.push(Line::new(Mark::Bad, "Sources", error));
    } else if lines.is_empty() {
        lines.push(
            Line::new(
                Mark::Bad,
                "Sources",
                "None yet. Connect a plan, a key or a local model",
            )
            .fix("source-board"),
        );
    }
    lines.push(engine(root, requested_engine, &preferences, &config).await);
    let isolation = sandbox::probe().await;
    lines.push(Line::new(
        match (isolation.available, preferences.access_policy) {
            (true, _) => Mark::Good,
            (false, Policy::Guided) => Mark::Bad,
            _ => Mark::Note,
        },
        "Isolated checks",
        sandbox::isolation_line(&isolation),
    ));
    lines.extend(project_lines(root, project));
    lines.push(tools(root, preferences.access_policy));
    lines.push(schedules(root));
    lines.push(scanners());
    let hardware = runtime::hardware().await;
    lines.push(Line::new(
        Mark::Note,
        "This computer",
        format!(
            "{} · {:.1} of {:.1} GB memory free · {} threads",
            hardware.gpu,
            hardware.available_ram as f64 / 1e9,
            hardware.ram as f64 / 1e9,
            hardware.threads
        ),
    ));
    Ok(lines)
}

async fn source(root: &Path, preferences: &Preferences, name: &str, profile: &Profile) -> Line {
    if let Some(key) = profile.api_key_env.as_deref()
        && keys::place(root, key) == keys::Place::Missing
    {
        return Line::new(
            Mark::Bad,
            name,
            format!("Its key {key} is neither saved in Alt nor set in your environment"),
        )
        .fix("source-key");
    }
    if let Some(id) = profile.agent_id() {
        return agent(root, name, id, profile).await;
    }
    if let Some(id) = &profile.local_model {
        let found = models::library(root)
            .ok()
            .and_then(|all| all.into_iter().find(|m| m.id == *id));
        return match (found, runtime::find_runtime(root, preferences)) {
            (None, _) => Line::new(
                Mark::Bad,
                name,
                "Its model file is no longer in Alt's library",
            ),
            (Some(model), _) if !model.path.is_file() => Line::new(
                Mark::Bad,
                name,
                format!("Its model file is gone: {}", model.path.display()),
            ),
            (Some(_), None) => Line::new(
                Mark::Bad,
                name,
                "The model is here, but no runtime to start it. Install one on Models",
            ),
            (Some(model), Some(_)) => Line::new(
                Mark::Good,
                name,
                format!(
                    "Model and runtime are here ({:.1} GB). Not started for this check",
                    model.bytes as f64 / 1e9
                ),
            ),
        };
    }
    match models::inventory(profile).await {
        Ok(listed) if listed.iter().any(|m| m.id == profile.model) => Line::new(
            Mark::Good,
            name,
            match profile.api_key_env {
                // Many services show their list to anybody.
                Some(_) => format!(
                    "Its list of models answers and names {}. Your first message shows whether the key works",
                    profile.model
                ),
                None => format!("Answers, and offers {}", profile.model),
            },
        ),
        Ok(listed) => Line::new(
            Mark::Note,
            name,
            format!(
                "Answers, but its list of {} models does not name {}. Choose another model if it fails",
                listed.len(),
                profile.model
            ),
        ),
        Err(error) => Line::new(Mark::Bad, name, format!("{error:#}")),
    }
}

/// Whether npx already has this exact package, so that starting it fetches nothing.
fn downloaded(package: &str) -> bool {
    let Some((name, version)) = package
        .rsplit_once('@')
        .filter(|(name, _)| !name.is_empty())
    else {
        return false;
    };
    let cache = std::env::var_os("npm_config_cache")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".npm")));
    let Some(Ok(all)) = cache.map(|cache| std::fs::read_dir(cache.join("_npx"))) else {
        return false;
    };
    all.flatten().any(|e| {
        let file = e
            .path()
            .join("node_modules")
            .join(name)
            .join("package.json");
        std::fs::read(file)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .is_some_and(|p| p["version"] == version)
    })
}

/// Start the vendor's agent in an empty folder and open a session, which costs
/// nothing, to see whether it runs.
async fn agent(root: &Path, name: &str, id: &str, profile: &Profile) -> Line {
    let ready = agents::find(root, id).map(|agent| agent.readiness(root, None));
    let launch = match ready {
        Ok(Readiness::Ready(launch)) => launch,
        Ok(Readiness::Installable) => {
            return Line::new(
                Mark::Note,
                name,
                "Not on this computer yet. Alt can download it, with its checksum verified",
            );
        }
        Ok(Readiness::Unavailable(why)) => return Line::new(Mark::Bad, name, why),
        Err(error) => return Line::new(Mark::Bad, name, format!("{error:#}")),
    };
    if let agents::Origin::Package(runner) = launch.origin {
        let package = launch.args.iter().find(|a| !a.starts_with('-'));
        if runner != "npx" || !package.is_some_and(|p| downloaded(p)) {
            return Line::new(
                Mark::Note,
                name,
                format!(
                    "{runner} downloads it at its first start{}. This check downloads nothing, so it was not started",
                    package.map_or(String::new(), |p| format!(" ({p})"))
                ),
            );
        }
    }
    let Ok(empty) = tempfile::tempdir() else {
        return Line::new(Mark::Bad, name, "No room for a temporary folder");
    };
    match agents::open(root, empty.path(), profile, Policy::ReviewOnly, None, None).await {
        Ok(mut opened) => {
            opened.engine.shutdown().await;
            let models = opened
                .controls
                .iter()
                .find(|c| c.kind == ControlKind::Model)
                .map_or(0, |c| c.options.len());
            let offers = match models {
                0 => String::new(),
                n => format!(" · {n} models to choose from"),
            };
            Line::new(
                Mark::Good,
                name,
                format!(
                    "Starts and opens a conversation · {}{offers}. Your first message shows whether its sign-in still works",
                    launch.origin.label()
                ),
            )
        }
        Err(error) if error.is::<agents::SignInNeeded>() => Line::new(
            Mark::Note,
            name,
            "Starts, but is not signed in. Send it a message and the vendor's own sign-in opens",
        ),
        Err(error) => Line::new(Mark::Bad, name, agents::plain_error(&format!("{error:#}"))),
    }
}

async fn engine(root: &Path, requested: &Path, preferences: &Preferences, config: &Config) -> Line {
    let what = "Engine for API and local models";
    let needed = config.profiles.values().any(|p| p.agent_id().is_none());
    let Some(path) = runtime::find_engine(root, requested, preferences) else {
        return Line::new(
            if needed { Mark::Bad } else { Mark::Note },
            what,
            if needed {
                "Not installed. Alt can download the tested one"
            } else {
                "Not installed, and not needed: your subscriptions bring their own"
            },
        )
        .fix("engine-install");
    };
    // It writes a log even for this, which belongs with the rest of Alt's files.
    let run = tokio::process::Command::new(&path)
        .arg("--version")
        .env(
            "GOOSE_PATH_ROOT",
            std::path::absolute(root.join("engine-v3")).unwrap_or_default(),
        )
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(Duration::from_secs(10), run).await {
        Ok(Ok(output)) if output.status.success() => {
            let said = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            let tested = said.contains(runtime::ENGINE_VERSION);
            Line::new(
                if tested { Mark::Good } else { Mark::Note },
                what,
                if tested {
                    format!("Goose {said}")
                } else {
                    format!(
                        "It says \"{said}\"; Alt is tested with Goose {}",
                        runtime::ENGINE_VERSION
                    )
                },
            )
        }
        _ => Line::new(Mark::Bad, what, format!("{} does not run", path.display()))
            .fix("engine-install"),
    }
}

fn project_lines(root: &Path, project: &Path) -> Vec<Line> {
    let what = "Project";
    let Ok(path) = project.canonicalize() else {
        return vec![
            Line::new(
                Mark::Bad,
                what,
                format!("{} is not there", project.display()),
            )
            .fix("project-pick"),
        ];
    };
    let mut lines = Vec::new();
    if let Some(warning) = crate::project::broad_root_warning(&path) {
        lines.push(Line::new(Mark::Bad, what, warning).fix("project-pick"));
    } else {
        let checks = crate::project::Project::open_waiting(root, &path).and_then(|p| p.checks());
        lines.push(match checks {
            Ok(checks) if checks.is_empty() => Line::new(
                Mark::Note,
                what,
                format!(
                    "No checks yet, so nothing a model does here is verified by running it · {}",
                    path.display()
                ),
            ),
            Ok(checks) => Line::new(
                Mark::Good,
                what,
                format!("{} check(s) configured · {}", checks.len(), path.display()),
            ),
            Err(error) if format!("{error:#}").contains("Another Alt action") => Line::new(
                Mark::Note,
                what,
                "Alt is working in it right now, so its checks were not looked at. Try again when that is done",
            ),
            Err(error) => Line::new(Mark::Bad, what, format!("{error:#}")),
        });
    }
    if let Err(error) = redteam::gate(root, &path) {
        lines.push(
            Line::new(
                if error.is::<redteam::Untrusted>() {
                    Mark::Note
                } else {
                    Mark::Bad
                },
                "Project settings",
                "Files in this project start programs in a coding agent. Alt asks before the first one runs",
            )
            .fix("red-trust"),
        );
    }
    lines.push(red_team(redteam::load(root, &path)).fix("red-open"));
    lines
}

fn red_team(ledger: Result<redteam::Ledger>) -> Line {
    let what = "Red team";
    let ledger = match ledger {
        Ok(ledger) => ledger,
        Err(error) => return Line::new(Mark::Bad, what, format!("{error:#}")),
    };
    let mut last = std::collections::BTreeMap::new();
    for pass in &ledger.passes {
        last.insert(pass.source.as_str(), pass);
    }
    let unfinished: Vec<_> = last
        .values()
        .filter(|p| !p.complete)
        .map(|p| p.source.as_str())
        .collect();
    let open = ledger.findings.iter().filter(|f| f.state.counts()).count();
    // A model that found nothing shows nothing.
    let checked = last.keys().any(|source| !source.starts_with("model "));
    if last.is_empty() {
        Line::new(Mark::Note, what, "This project was never checked")
    } else if open > 0 {
        Line::new(Mark::Note, what, format!("{open} finding(s) to deal with"))
    } else if !unfinished.is_empty() {
        let list = unfinished.join(", ");
        Line::new(
            Mark::Note,
            what,
            format!("The last run did not finish: {list}"),
        )
    } else if !checked {
        Line::new(
            Mark::Note,
            what,
            "Only a model has looked so far. Sweep the project too",
        )
    } else {
        Line::new(
            Mark::Good,
            what,
            "Nothing left to deal with from the last finished checks",
        )
    }
}

fn tools(root: &Path, access: Policy) -> Line {
    let what = "Tools for every source";
    let all = match extensions::list(root) {
        Ok(all) => all,
        Err(error) => return Line::new(Mark::Bad, what, format!("{error:#}")).fix("extensions"),
    };
    let on: Vec<_> = all.iter().filter(|c| c.enabled).collect();
    let missing: Vec<_> = on
        .iter()
        .flat_map(|c| match &c.transport {
            extensions::Transport::Stdio { env_names, .. } => env_names.clone(),
            extensions::Transport::Http { auth_env, .. } => auth_env.iter().cloned().collect(),
        })
        .filter(|key| keys::place(root, key) == keys::Place::Missing)
        .collect();
    if !missing.is_empty() {
        return Line::new(
            Mark::Bad,
            what,
            format!("The key {} is missing", missing.join(", ")),
        )
        .fix("extensions");
    }
    let names: Vec<_> = on.iter().map(|c| c.name.as_str()).collect();
    match (names.is_empty(), access) {
        (true, _) => Line::new(Mark::Note, what, "None connected; optional"),
        (false, Policy::Trusted) => Line::new(Mark::Good, what, names.join(", ")),
        _ => Line::new(
            Mark::Note,
            what,
            format!("{} · only offered with Full access", names.join(", ")),
        ),
    }
    .fix("extensions")
}

fn schedules(root: &Path) -> Line {
    let what = "Schedules";
    match schedule::load(root) {
        Err(error) => Line::new(Mark::Bad, what, format!("{error:#}")),
        Ok(all) if all.is_empty() => Line::new(Mark::Note, what, "None; optional"),
        Ok(all) => {
            let on = all.iter().filter(|s| s.enabled).count();
            let always = schedule::background(root).is_some();
            let failed: Vec<_> = all
                .iter()
                .filter(|s| s.enabled && s.runs.last().is_some_and(|r| r.state == "failed"))
                .map(|s| s.name.as_str())
                .collect();
            let runs = if always {
                "they also run while Alt is closed"
            } else {
                "they run while Alt is open"
            };
            if failed.is_empty() {
                Line::new(Mark::Good, what, format!("{on} on; {runs}"))
            } else {
                Line::new(
                    Mark::Bad,
                    what,
                    format!("The last run failed: {}", failed.join(", ")),
                )
            }
        }
    }
    .fix("sched-open")
}

fn scanners() -> Line {
    let (here, gone): (Vec<_>, Vec<_>) = redteam::tools::TOOLS
        .iter()
        .partition(|t| t.installed().is_some());
    let names =
        |list: Vec<&redteam::tools::Tool>| list.iter().map(|t| t.id).collect::<Vec<_>>().join(", ");
    let mut said = if here.is_empty() {
        "None installed; Alt's own sweep needs none".to_owned()
    } else {
        names(here)
    };
    if !gone.is_empty() {
        said.push_str(&format!(" · not installed: {}", names(gone)));
    }
    Line::new(Mark::Note, "Security scanners", said)
}

/// One line for all of them, and whether anything needs attention.
pub fn summary(lines: &[Line]) -> (String, bool) {
    let count = |mark| lines.iter().filter(|l| l.mark == mark).count();
    let bad = count(Mark::Bad);
    (
        match bad {
            0 => format!(
                "Nothing to fix · {} fine, {} to know",
                count(Mark::Good),
                count(Mark::Note)
            ),
            n => format!(
                "{n} to fix · {} fine, {} to know",
                count(Mark::Good),
                count(Mark::Note)
            ),
        },
        bad == 0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_empty_desk_says_what_is_missing_and_where_to_fix_it() {
        let data = tempfile::tempdir().unwrap();
        let root = data.path().join("state");
        crate::config::private_dir(&root).unwrap();
        let project = data.path().join("project");
        std::fs::create_dir_all(project.join(".claude")).unwrap();
        let lines = look(&root, Path::new("goose"), &project, |_, _| {})
            .await
            .unwrap();
        let find = |what: &str| lines.iter().find(|l| l.what == what).unwrap();
        assert_eq!(find("Sources").mark, Mark::Bad);
        assert_eq!(find("Sources").fix, "source-board");
        // Nothing needs the engine yet, so its absence is no fault.
        assert_ne!(find("Engine for API and local models").mark, Mark::Bad);
        assert_eq!(find("Schedules").said, "None; optional");
        assert!(!summary(&lines).1);
        let gone = look(&root, Path::new("goose"), &project.join("gone"), |_, _| {})
            .await
            .unwrap();
        let line = gone.iter().find(|l| l.what == "Project").unwrap();
        assert!(line.mark == Mark::Bad && line.fix == "project-pick");
    }

    #[tokio::test]
    async fn sources_are_checked_without_a_message_and_in_their_order() {
        let data = tempfile::tempdir().unwrap();
        let root = data.path().join("state");
        crate::config::private_dir(&root).unwrap();
        let config = r#"default_profile = "b"
[profiles.a]
provider = "openai"
endpoint = "http://127.0.0.1:9/v1"
model = "m"
context_tokens = 8192
max_turns = 5
[profiles.b]
provider = "openai"
endpoint = "https://example.invalid/v1"
model = "m"
api_key_env = "ALT_TEST_NO_SUCH_KEY"
context_tokens = 8192
max_turns = 5
"#;
        std::fs::write(root.join("config.toml"), config).unwrap();
        let lines = look(&root, Path::new("goose"), data.path(), |_, _| {})
            .await
            .unwrap();
        assert_eq!((lines[0].what.as_str(), lines[0].mark), ("a", Mark::Bad));
        assert_eq!(lines[1].fix, "source-key");
        assert!(lines[1].said.contains("ALT_TEST_NO_SUCH_KEY"));
        assert_eq!(lines[1].state["name"], "b");
    }

    #[test]
    fn red_team_is_fine_only_after_a_finished_check_that_is_no_model() {
        use redteam::{Ledger, Pass};
        let pass = |source: &str, complete: bool| Pass {
            source: source.into(),
            complete,
            ..Pass::default()
        };
        let line = |passes: Vec<Pass>| {
            red_team(Ok(Ledger {
                passes,
                ..Ledger::default()
            }))
        };
        for passes in [
            vec![],
            vec![pass("sweep", false)],
            vec![pass("sweep", true), pass("sweep", false)],
            vec![pass("model Codex", true)],
        ] {
            assert_eq!(line(passes).mark, Mark::Note);
        }
        let fine = line(vec![pass("sweep", false), pass("sweep", true)]);
        assert_eq!(fine.mark, Mark::Good, "{}", fine.said);
        let broken = red_team(Err(anyhow::anyhow!("ledger.json is damaged")));
        assert!(broken.mark == Mark::Bad && broken.said.contains("damaged"));
    }

    #[tokio::test]
    async fn a_project_in_use_is_no_problem_to_fix() {
        let data = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let _held = crate::project::Project::open(data.path(), work.path()).unwrap();
        let lines = project_lines(data.path(), work.path());
        let line = lines.iter().find(|l| l.what == "Project").unwrap();
        assert!(line.mark == Mark::Note && line.said.contains("right now"));
    }
}
