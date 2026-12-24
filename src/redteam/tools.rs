//! Well-known security programs the user has installed. Alt starts them with
//! fixed, careful settings, keeps their untouched output and reads the result
//! into the same list as its own checks. It installs none of them.
use super::{
    Found, Outcome, Severity,
    Severity::*,
    Sure, Target,
    rules::{Kind, Masked},
};
use crate::models::Cancel;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

const LIMIT: Duration = Duration::from_secs(15 * 60);
const MAX_OUTPUT: u64 = 64 * 1024 * 1024;

pub struct Tool {
    pub id: &'static str,
    pub what: &'static str,
    /// It talks to an address from the list; the others read the project.
    pub address: bool,
    /// A file the project must have.
    pub needs: &'static str,
    pub get: &'static str,
}
#[rustfmt::skip]
pub const TOOLS: [Tool; 8] = [
    Tool { id: "semgrep", what: "Mistakes in code, with a large public rule set", address: false, needs: "", get: "pipx install semgrep" },
    Tool { id: "gitleaks", what: "Secrets in files and in every earlier version", address: false, needs: ".git", get: "https://github.com/gitleaks/gitleaks" },
    Tool { id: "osv-scanner", what: "Known holes in the libraries you use, any language", address: false, needs: "", get: "https://google.github.io/osv-scanner" },
    Tool { id: "trivy", what: "Known holes in libraries, containers and settings", address: false, needs: "", get: "https://trivy.dev" },
    Tool { id: "npm", what: "Known holes in this project's npm packages", address: false, needs: "package-lock.json", get: "https://nodejs.org" },
    Tool { id: "cargo-audit", what: "Known holes in this project's Rust crates", address: false, needs: "Cargo.lock", get: "cargo install cargo-audit" },
    Tool { id: "nuclei", what: "Known holes in a running web app", address: true, needs: "", get: "https://github.com/projectdiscovery/nuclei" },
    Tool { id: "nmap", what: "Which services a machine offers to the network", address: true, needs: "", get: "Your system's packages: nmap" },
];

pub fn find(id: &str) -> Result<&'static Tool> {
    TOOLS
        .iter()
        .find(|t| t.id == id)
        .with_context(|| format!("Alt does not know the tool {id}"))
}
impl Tool {
    pub fn installed(&self) -> Option<PathBuf> {
        crate::agents::on_path(self.id)
    }
    /// Files with which a project tells the tool what to leave out.
    fn exceptions(&self) -> &'static [&'static str] {
        match self.id {
            "semgrep" => &[".semgrepignore"],
            "gitleaks" => &[".gitleaks.toml", ".gitleaksignore"],
            "osv-scanner" => &["osv-scanner.toml"],
            "trivy" => &[".trivyignore", ".trivyignore.yaml", "trivy-secret.yaml"],
            _ => &[],
        }
    }
    /// These follow settings in the folder they run in, which can switch them
    /// off or send them to another server. They get only these files instead,
    /// in a folder of their own.
    fn copies(&self) -> &'static [&'static str] {
        match self.id {
            "npm" => &["package.json", "package-lock.json"],
            "cargo-audit" => &["Cargo.lock"],
            _ => &[],
        }
    }
    /// The exact arguments. Nothing from the project becomes part of them.
    pub fn arguments(&self, target: Option<&Target>, output: &Path) -> Result<Vec<String>> {
        let out = output.to_string_lossy();
        let line: Vec<&str> = match self.id {
            // --metrics off: nothing about the project is sent.
            "semgrep" => vec![
                "scan",
                "--json",
                "--quiet",
                "--metrics",
                "off",
                "--disable-version-check",
                "--config",
                "p/security-audit",
                "--config",
                "p/secrets",
                ".",
            ],
            "gitleaks" => vec![
                "detect",
                "--no-banner",
                "--redact",
                "--exit-code",
                "0",
                "--report-format",
                "json",
                "--report-path",
                &out,
                "--source",
                ".",
            ],
            "osv-scanner" => vec!["scan", "source", "--format", "json", "--recursive", "."],
            "trivy" => vec![
                "fs",
                // Not the project's own trivy.yaml, which can change anything.
                "--config",
                "/dev/null",
                "--quiet",
                "--format",
                "json",
                "--scanners",
                "vuln,misconfig,secret",
                // Otherwise it does not say what it looked at.
                "--list-all-pkgs",
                ".",
            ],
            "npm" => vec!["audit", "--json", "--package-lock-only"],
            "cargo-audit" => vec!["audit", "--json"],
            "nuclei" => {
                let target = target.context("Choose an address first")?;
                return Ok([
                    "-u",
                    &target.origin,
                    "-jsonl",
                    "-silent",
                    "-no-color",
                    "-disable-update-check",
                    // No outside callback server, few requests, nothing that can break the app.
                    "-no-interactsh",
                    // It stays at the listed address and only speaks http with it.
                    "-disable-redirects",
                    "-type",
                    "http",
                    // What it reads there may be private.
                    "-omit-raw",
                    "-rate-limit",
                    "10",
                    "-concurrency",
                    "5",
                    "-retries",
                    "0",
                    "-exclude-tags",
                    "dos,intrusive,fuzz,fuzzing,brute-force,bruteforce,default-login,rce",
                ]
                .map(str::to_owned)
                .into());
            }
            "nmap" => {
                let target = target.context("Choose an address first")?;
                let url = reqwest::Url::parse(&target.origin)?;
                let host = url.host_str().context("The address has no host")?;
                let bare = host.trim_matches(['[', ']']);
                // Every port takes seconds here; elsewhere it would be a nuisance.
                let ports: &[&str] = if target.local() {
                    &["-p-"]
                } else {
                    &["--top-ports", "200"]
                };
                let mut line = vec!["-sT", "-sV", "--version-light", "-T3"];
                line.extend(ports);
                line.extend(["--host-timeout", "5m", "-oX", "-"]);
                if bare.contains(':') {
                    line.push("-6");
                }
                line.push(bare);
                return Ok(line.into_iter().map(str::to_owned).collect());
            }
            other => bail!("Alt does not know the tool {other}"),
        };
        Ok(line.into_iter().map(str::to_owned).collect())
    }
}

/// Start an installed tool and read what it found.
pub async fn run(
    root: &Path,
    project: &Path,
    tool: &'static Tool,
    program: &Path,
    target: Option<&Target>,
    cancel: &Cancel,
) -> Result<(Outcome, PathBuf)> {
    ensure!(
        tool.needs.is_empty() || project.join(tool.needs).exists(),
        "{} needs {} in this project",
        tool.id,
        tool.needs
    );
    if let Some(target) = target.filter(|_| tool.id == "nuclei") {
        // It says nothing when there is nobody to ask.
        super::probe::answers(target).await?;
    }
    let apart = tempfile::tempdir()?;
    for name in tool.copies() {
        let path = project.join(name);
        // A link could lead to a private file, which would then be sent.
        ensure!(
            path.symlink_metadata().is_ok_and(|m| m.is_file()),
            "{} needs {name} in this project",
            tool.id
        );
        std::fs::copy(&path, apart.path().join(name))?;
    }
    // The output goes to a private file first and is read from there.
    let ending = if tool.id == "nmap" { "xml" } else { "json" };
    let output = super::keep_evidence(root, project, &format!("{}.{ending}", tool.id), b"")?;
    let own_file = tool.id == "gitleaks";
    let errors = tempfile::tempfile()?;
    let mut command = tokio::process::Command::new(program);
    command
        .args(tool.arguments(target, &output)?)
        .current_dir(if tool.copies().is_empty() {
            project
        } else {
            apart.path()
        })
        .stdin(Stdio::null())
        .stdout(if own_file {
            Stdio::null()
        } else {
            std::fs::OpenOptions::new()
                .write(true)
                .open(&output)?
                .into()
        })
        .stderr(errors.try_clone()?);
    // A project's settings can make a scanner send variables away, for example
    // through .npmrc; it only gets what it needs to work.
    command
        .env_clear()
        .envs(std::env::vars_os().filter(|(name, _)| {
            let name = name.to_string_lossy().to_uppercase();
            matches!(
                &*name,
                "PATH"
                    | "HOME"
                    | "USER"
                    | "LANG"
                    | "TMPDIR"
                    | "TERM"
                    | "SSL_CERT_FILE"
                    | "SSL_CERT_DIR"
                    | "NODE_EXTRA_CA_CERTS"
                    | "REQUESTS_CA_BUNDLE"
                    | "CURL_CA_BUNDLE"
            ) || name.starts_with("LC_")
                || name.starts_with("XDG_")
                || name.ends_with("_PROXY")
        }));
    crate::process::configure(&mut command);
    let mut child = command
        .spawn()
        .with_context(|| format!("{} could not start", tool.id))?;
    let group = child.id();
    let stop = || {
        if let Some(id) = group {
            crate::process::kill_group(id);
        }
    };
    // Half an answer proves nothing, and nobody has cut the secrets out of it.
    let give_up = || {
        stop();
        let _ = std::fs::remove_file(&output);
    };
    let started = Instant::now();
    let status = loop {
        tokio::select! {
            status = child.wait() => break status?,
            _ = crate::models::cancelled(cancel) => {
                give_up();
                bail!("Stopped");
            }
            _ = tokio::time::sleep(Duration::from_millis(500)) => {
                let size = output.metadata().map(|m| m.len()).unwrap_or(0);
                if started.elapsed() > LIMIT || size > MAX_OUTPUT {
                    give_up();
                    bail!("{} was stopped: {}", tool.id, if size > MAX_OUTPUT {
                        "its output was too large"
                    } else {
                        "it took longer than 15 minutes"
                    });
                }
            }
        }
    };
    // Anything it left running goes too.
    stop();
    let text = std::fs::read(&output)?;
    let text = String::from_utf8_lossy(&text);
    let parsed = parse(tool.id, &text, project, target);
    // Some repeat the lines they matched, which can hold a password.
    if let Some(kept) = without_contents(tool.id, &text) {
        crate::config::atomic_write(&output, kept.as_bytes())?;
    }
    // These end with 1 when they found something; elsewhere it is a failure.
    let finds = matches!(tool.id, "osv-scanner" | "npm" | "cargo-audit");
    match parsed {
        Ok(mut outcome) if status.success() || finds && status.code() == Some(1) => {
            if let Some(target) = target.filter(|_| tool.id == "nuclei") {
                super::probe::answers(target)
                    .await
                    .context("The app stopped answering during the check")?;
            }
            let unseen = match tool.id {
                "npm" => ".npmrc",
                _ => ".cargo/audit.toml",
            };
            if !tool.copies().is_empty() && project.join(unseen).exists() {
                outcome.not_covered.push(format!(
                    "this project's own {unseen}, which {} did not get to see",
                    tool.id
                ));
            }
            for name in tool.exceptions() {
                if project.join(name).exists() {
                    outcome
                        .not_covered
                        .push(format!("what this project's own {name} leaves out"));
                }
            }
            Ok((outcome, output))
        }
        result => {
            use std::io::{Read, Seek};
            let mut said = String::new();
            let mut errors = errors;
            errors.rewind()?;
            let _ = errors.take(4000).read_to_string(&mut said);
            let said = crate::display_text(said.trim());
            let reason = result.err().map(|e| format!("{e:#}")).unwrap_or_default();
            bail!(
                "{} did not finish properly ({status}), so nothing can be said about the project.\n{reason}\n{said}",
                tool.id
            )
        }
    }
}

/// The same output without the project's lines or the app's answers. None when
/// there is nothing to leave out.
fn without_contents(tool: &str, text: &str) -> Option<String> {
    let cut = |v: &mut Value, names: &[&str]| {
        if let Some(map) = v.as_object_mut() {
            map.retain(|key, _| !names.contains(&key.as_str()));
        }
    };
    match tool {
        "semgrep" => {
            // Something it wrote in another form could hold anything.
            let Ok(mut v) = serde_json::from_str::<Value>(text) else {
                return Some(String::new());
            };
            for r in v["results"].as_array_mut().into_iter().flatten() {
                cut(
                    &mut r["extra"],
                    &["lines", "metavars", "dataflow_trace", "rendered_fix", "fix"],
                );
            }
            serde_json::to_string_pretty(&v).ok()
        }
        "nuclei" => Some(
            text.lines()
                .filter_map(|line| {
                    let mut v: Value = serde_json::from_str(line).ok()?;
                    cut(
                        &mut v,
                        &[
                            "request",
                            "response",
                            "extracted-results",
                            "curl-command",
                            "meta",
                        ],
                    );
                    Some(format!("{v}\n"))
                })
                .collect(),
        ),
        _ => None,
    }
}

fn clip(text: &str, max: usize) -> String {
    let line = crate::display_text(text).replace('\n', " ");
    crate::project::bounded(super::rules::mask(line.trim()).as_str(), max)
}
fn list<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value[key].as_array().into_iter().flatten()
}
const UPDATE: &str = "Update it, run your tests, and read the advisory if no newer version exists.";

/// One finding for a library, however many holes it has: one update fixes them.
fn library(
    name: &str,
    version: &str,
    place: &str,
    mut holes: Vec<(Severity, &str, &str)>,
    fix: &str,
) -> Option<Found> {
    holes.sort_by_key(|h| std::cmp::Reverse(h.0));
    let (severity, ..) = *holes.first()?;
    let shown: Vec<_> = holes
        .iter()
        .take(4)
        .map(|(_, id, about)| format!("{id} {about}").trim().to_owned())
        .collect();
    let more = match holes.len().saturating_sub(4) {
        0 => String::new(),
        n => format!("; and {n} more"),
    };
    Some(Found {
        check: format!("library.{}", clip(name, 80)),
        severity,
        sure: Sure::Likely,
        title: clip(
            &match holes.len() {
                1 => format!("{name} {version} has a known hole"),
                n => format!("{name} {version} has {n} known holes"),
            },
            200,
        ),
        place: place.into(),
        line: None,
        shown: format!("{}{more}", clip(&shown.join("; "), 400)),
        fix: clip(fix, 400),
        key: format!("{name}@{version}"),
    })
}

/// Read one tool's output. Paths are kept relative to the project. Anything unexpected is an error, never a clean result.
pub fn parse(tool: &str, text: &str, project: &Path, target: Option<&Target>) -> Result<Outcome> {
    let local = |path: &str| {
        let path = Path::new(path)
            .strip_prefix(project)
            .map_or_else(|_| path.into(), Path::to_string_lossy);
        clip(path.trim_start_matches("./"), 400)
    };
    let mut out = Outcome {
        complete: true,
        ..Default::default()
    };
    if tool == "nmap" {
        nmap(text, target, &mut out)?;
        return Ok(out);
    }
    let read = |text: &str| -> Result<Value> {
        serde_json::from_str(text).context("Its output is not the JSON Alt expects")
    };
    let mut listed = Vec::new();
    let mut add = |check: String,
                   severity: Severity,
                   title: String,
                   place: String,
                   line: Option<u64>,
                   shown: String,
                   fix: String,
                   key: String| {
        listed.push(Found {
            check,
            severity,
            sure: Sure::Likely,
            title: clip(&title, 200),
            place,
            line,
            shown,
            fix: clip(&fix, 400),
            key,
        });
    };
    let looked;
    match tool {
        "semgrep" => {
            let v = read(text)?;
            let files = v["paths"]["scanned"]
                .as_array()
                .context("It did not say which files it read")?
                .len();
            ensure!(files > 0, "It read no files");
            looked = format!("{files} files");
            for r in v["results"]
                .as_array()
                .context("It sent no list of results")?
            {
                let extra = &r["extra"];
                let rule = r["check_id"].as_str().context("A result has no rule")?;
                let place = local(r["path"].as_str().context("A result has no file")?);
                let line = r["start"]["line"].as_u64();
                // Rules about secrets point at one; its line is not repeated.
                let secret = rule.contains("secret") || rule.contains("detected-");
                // Without an account it withholds the code; the file has it.
                let code = line
                    .and_then(|n| {
                        let bytes = super::sweep::read(project, &place).ok()?;
                        let text = String::from_utf8_lossy(&bytes);
                        Some(
                            text.lines()
                                .nth(n.checked_sub(1)? as usize)?
                                .trim()
                                .to_owned(),
                        )
                    })
                    .unwrap_or_default();
                add(
                    format!("semgrep.{}", rule.rsplit('.').next().unwrap_or(rule)),
                    Severity::parse(extra["severity"].as_str().unwrap_or_default()),
                    extra["message"]
                        .as_str()
                        .unwrap_or(rule)
                        .split(". ")
                        .next()
                        .unwrap_or_default()
                        .into(),
                    place.clone(),
                    line,
                    if secret {
                        String::new()
                    } else {
                        Masked::new(&code, Kind::of(&place)).near(0, 300)
                    },
                    extra["fix"].as_str().map_or_else(
                        || extra["message"].as_str().unwrap_or_default().into(),
                        |f| match secret {
                            true => "Replace it where it was issued, and take it out of the file."
                                .into(),
                            false => format!("Replace it with: {f}"),
                        },
                    ),
                    if code.is_empty() {
                        format!("{rule} {}", line.unwrap_or(0))
                    } else {
                        format!("{rule} {code}")
                    },
                );
            }
            for path in list(&v, "errors").filter_map(|e| e["path"].as_str()) {
                out.unread.push(local(path));
            }
            let errors = list(&v, "errors").count();
            if errors > 0 {
                out.not_covered
                    .push(format!("{errors} place(s) semgrep could not read"));
            }
        }
        "gitleaks" => {
            // An empty report file means it stopped before writing one.
            for r in read(text)?
                .as_array()
                .context("It sent no list of results")?
            {
                let rule = r["RuleID"].as_str().context("A result has no rule")?;
                let commit = r["Commit"].as_str().unwrap_or_default();
                add(
                    format!("gitleaks.{rule}"),
                    High,
                    r["Description"].as_str().unwrap_or(rule).split(", ").next().unwrap_or_default().into(),
                    local(r["File"].as_str().unwrap_or_default()),
                    r["StartLine"].as_u64(),
                    format!("version {}", clip(commit, 10)),
                    "Replace it where it was issued. Deleting the line is not enough: every copy of the project keeps the old version.".into(),
                    r["Fingerprint"].as_str().unwrap_or(commit).into(),
                );
            }
            looked = "every version git has".into();
        }
        "osv-scanner" => {
            let v = read(text)?;
            let mut files = 0;
            for r in v["results"]
                .as_array()
                .context("It sent no list of results")?
            {
                files += 1;
                let place = local(r["source"]["path"].as_str().unwrap_or_default());
                for p in list(r, "packages") {
                    let mut holes = Vec::new();
                    for hole in list(p, "vulnerabilities") {
                        let id = hole["id"].as_str().context("A result has no ID")?;
                        let score = list(p, "groups")
                            .find(|g| list(g, "ids").any(|i| i == id))
                            .and_then(|g| g["max_severity"].as_str()?.parse::<f64>().ok());
                        let severity = match (hole["database_specific"]["severity"].as_str(), score)
                        {
                            (Some(word), _) => Severity::parse(word),
                            (None, Some(s)) if s >= 9.0 => Critical,
                            (None, Some(s)) if s >= 7.0 => High,
                            (None, Some(s)) if s < 4.0 => Low,
                            _ => Medium,
                        };
                        holes.push((severity, id, hole["summary"].as_str().unwrap_or_default()));
                    }
                    let word = |key: &str| p["package"][key].as_str().unwrap_or_default();
                    out.found.extend(library(
                        word("name"),
                        word("version"),
                        &place,
                        holes,
                        UPDATE,
                    ));
                }
            }
            looked = format!("{files} list(s) of libraries with known holes in them");
        }
        "trivy" => {
            let v = read(text)?;
            ensure!(
                v["SchemaVersion"].is_u64(),
                "Its output has an unknown form"
            );
            let mut read = Vec::new();
            for r in list(&v, "Results") {
                let place = local(r["Target"].as_str().unwrap_or_default());
                read.push(place.clone());
                let mut packages = BTreeMap::<_, (Vec<_>, &str)>::new();
                for hole in list(r, "Vulnerabilities") {
                    let id = hole["VulnerabilityID"]
                        .as_str()
                        .context("A result has no ID")?;
                    let word = |key: &str| hole[key].as_str().unwrap_or_default();
                    let known = packages
                        .entry((word("PkgName"), word("InstalledVersion")))
                        .or_default();
                    known
                        .0
                        .push((Severity::parse(word("Severity")), id, word("Title")));
                    known.1 = known.1.max(word("FixedVersion"));
                }
                for ((name, version), (holes, fixed)) in packages {
                    let fix = if fixed.is_empty() {
                        UPDATE.to_owned()
                    } else {
                        format!("Update to {fixed} or newer, then run your tests.")
                    };
                    out.found
                        .extend(library(name, version, &place, holes, &fix));
                }
                for (key, kind) in [("Misconfigurations", "setting"), ("Secrets", "secret")] {
                    for hole in list(r, key) {
                        let id = hole["ID"]
                            .as_str()
                            .or(hole["RuleID"].as_str())
                            .context("A result has no ID")?;
                        let line = hole["CauseMetadata"]["StartLine"]
                            .as_u64()
                            .or(hole["StartLine"].as_u64())
                            .filter(|l| *l > 0);
                        add(
                            format!("trivy.{id}"),
                            Severity::parse(hole["Severity"].as_str().unwrap_or_default()),
                            hole["Title"].as_str().unwrap_or(kind).into(),
                            place.clone(),
                            line,
                            clip(hole["Message"].as_str().unwrap_or_default(), 300),
                            hole["Resolution"]
                                .as_str()
                                .unwrap_or(
                                    "Replace it where it was issued, and take it out of the file.",
                                )
                                .into(),
                            // Not the line: it moves with every edit above it.
                            format!(
                                "{} {} {}",
                                hole["CauseMetadata"]["Resource"]
                                    .as_str()
                                    .unwrap_or_default(),
                                hole["Message"].as_str().unwrap_or_default(),
                                hole["Match"].as_str().unwrap_or_default()
                            ),
                        );
                    }
                }
            }
            read.sort();
            read.dedup();
            ensure!(
                !read.is_empty(),
                "It found no list of libraries and no settings it knows, so it checked nothing"
            );
            looked = format!(
                "{} file(s): {}{}",
                read.len(),
                read.iter().take(5).cloned().collect::<Vec<_>>().join(", "),
                if read.len() > 5 { " …" } else { "" }
            );
        }
        "npm" => {
            let v = read(text)?;
            ensure!(
                v.get("error").is_none(),
                "It reported: {}",
                clip(&v["error"].to_string(), 300)
            );
            let total = v["metadata"]["dependencies"]["total"]
                .as_u64()
                .filter(|n| *n > 0)
                .context("It checked no packages")?;
            looked = format!("{total} packages");
            for (name, hole) in v["vulnerabilities"]
                .as_object()
                .context("It sent no list of results")?
            {
                // Entries that only depend on another listed package name it as text.
                let reasons: Vec<_> = list(hole, "via")
                    .filter_map(|w| w["title"].as_str())
                    .collect();
                if reasons.is_empty() {
                    continue;
                }
                add(
                    format!("library.npm.{name}"),
                    Severity::parse(hole["severity"].as_str().unwrap_or_default()),
                    format!("{name} has a known hole"),
                    "package-lock.json".into(),
                    None,
                    clip(&reasons.join("; "), 300),
                    if hole["fixAvailable"] == false {
                        "No fixed version yet. Read the advisory and think about another package."
                            .into()
                    } else {
                        "Run \"npm audit fix\", then your tests.".into()
                    },
                    String::new(),
                );
            }
        }
        "cargo-audit" => {
            let v = read(text)?;
            let total = v["lockfile"]["dependency-count"]
                .as_u64()
                .context("It did not say how many crates it checked")?;
            looked = format!("{total} crates");
            for hole in v["vulnerabilities"]["list"]
                .as_array()
                .context("It sent no list of results")?
            {
                let advisory = &hole["advisory"];
                let id = advisory["id"].as_str().context("A result has no ID")?;
                let (name, version) = (
                    hole["package"]["name"].as_str().unwrap_or_default(),
                    hole["package"]["version"].as_str().unwrap_or_default(),
                );
                let fixed: Vec<_> = list(&hole["versions"], "patched")
                    .filter_map(Value::as_str)
                    .collect();
                add(
                    format!("library.{id}"),
                    High,
                    format!("{name} {version} has a known hole"),
                    "Cargo.lock".into(),
                    None,
                    clip(
                        &format!("{id}: {}", advisory["title"].as_str().unwrap_or_default()),
                        300,
                    ),
                    if fixed.is_empty() {
                        UPDATE.into()
                    } else {
                        format!("Update to {}.", fixed.join(" or "))
                    },
                    format!("{name}@{version}"),
                );
            }
        }
        "nuclei" => {
            let target = target.context("Choose an address first")?;
            for line in text.lines().filter(|l| !l.trim().is_empty()) {
                let v = read(line)?;
                let id = v["template-id"].as_str().context("A result has no ID")?;
                let info = &v["info"];
                let place = v["matched-at"]
                    .as_str()
                    .or(v["host"].as_str())
                    .unwrap_or(&target.origin);
                add(
                    format!("nuclei.{id}"),
                    Severity::parse(info["severity"].as_str().unwrap_or_default()),
                    info["name"].as_str().unwrap_or(id).into(),
                    local(place.split('?').next().unwrap_or(place)),
                    None,
                    clip(info["description"].as_str().unwrap_or_default(), 300),
                    info["remediation"]
                        .as_str()
                        .unwrap_or(
                            "Read about this finding and update or reconfigure the software.",
                        )
                        .into(),
                    v["matcher-name"].as_str().unwrap_or_default().into(),
                );
            }
            looked = target.origin.clone();
            out.not_covered
                .push("checks that could disturb the app".into());
        }
        other => bail!("Alt does not know the tool {other}"),
    }
    out.found.extend(listed);
    out.looked_at = looked;
    Ok(out)
}

/// Services that have no business being open to a network.
fn exposed(port: u16) -> Option<(Severity, &'static str)> {
    Some(match port {
        2375 => (Critical, "Docker, which gives control of the whole machine"),
        23 | 512..=514 => (High, "an old unencrypted login"),
        445 | 139 | 2049 => (Medium, "shared folders"),
        3389 | 5900..=5903 => (Medium, "remote control of the screen"),
        1433 | 1521 | 3306 | 5432 | 5984 | 6379 | 9200 | 11211 | 27017 => (High, "a database"),
        _ => return None,
    })
}
fn nmap(text: &str, target: Option<&Target>, out: &mut Outcome) -> Result<()> {
    let target = target.context("Choose an address first")?;
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let document = roxmltree::Document::parse_with_options(text, options)
        .context("Its output is not the XML Alt expects")?;
    let all = |name: &'static str| document.descendants().filter(move |n| n.has_tag_name(name));
    ensure!(
        all("finished").any(|n| n.attribute("exit") == Some("success")),
        "It stopped before the end"
    );
    ensure!(
        all("host").any(|h| h
            .children()
            .any(|n| n.has_tag_name("status") && n.attribute("state") == Some("up"))),
        "The machine did not answer"
    );
    ensure!(
        !all("host").any(|h| h.attribute("timedout") == Some("true")),
        "The machine answered too slowly"
    );
    let url = reqwest::Url::parse(&target.origin)?;
    let host = url.host_str().unwrap_or_default();
    let mut open = 0;
    for port in all("port") {
        let child = |name: &str| port.children().find(|n| n.has_tag_name(name));
        if child("state").and_then(|s| s.attribute("state")) != Some("open") {
            continue;
        }
        open += 1;
        let number: u16 = port
            .attribute("portid")
            .and_then(|p| p.parse().ok())
            .context("A port has no number")?;
        let service = child("service");
        let word = |name: &str| service.and_then(|s| s.attribute(name)).unwrap_or_default();
        let seen = clip(
            &format!("{} {} {}", word("name"), word("product"), word("version")),
            160,
        );
        let (severity, title) = match exposed(number).filter(|_| !target.local()) {
            Some((severity, what)) => (severity, format!("Port {number} offers {what}")),
            None => (Info, format!("Port {number} is open")),
        };
        out.found.push(Found {
            check: "network.open-port".into(),
            severity,
            sure: Sure::Seen,
            title,
            place: clip(host, 200),
            line: None,
            shown: seen,
            fix: "If nobody outside needs it, bind it to 127.0.0.1 or close it in the firewall."
                .into(),
            key: number.to_string(),
        });
    }
    let (ports, left) = if target.local() {
        ("every port", "UDP")
    } else {
        ("the 200 most common ports", "rarer ports, and UDP")
    };
    out.looked_at = format!("{ports} of {host}, {open} open");
    out.not_covered.push(left.into());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(tool: &str, text: &str) -> Result<Outcome> {
        let target = Target {
            origin: "https://app.example.com".into(),
            allowed_by: "mine".into(),
            until: Some(i64::MAX),
            added: 0,
            test_data: false,
        };
        parse(tool, text, Path::new("/work/demo"), Some(&target))
    }
    fn one(tool: &str, text: &str) -> Found {
        let mut out = read(tool, text).unwrap();
        assert_eq!(out.found.len(), 1, "{tool}");
        out.found.remove(0)
    }

    // Shortened from what the real programs wrote about a sample project.
    #[test]
    fn real_output_is_read() {
        let f = one(
            "gitleaks",
            r#"[{"RuleID":"github-pat","Description":"Uncovered a GitHub Personal Access Token, potentially leading to x.","StartLine":1,"Match":"REDACTED","Secret":"REDACTED","File":"conf.py","Commit":"d648862d9291cc67","Fingerprint":"d6:conf.py:github-pat:1"}]"#,
        );
        assert_eq!((&*f.place, f.line, f.severity), ("conf.py", Some(1), High));
        let f = one(
            "osv-scanner",
            r#"{"results":[{"source":{"path":"/work/demo/web/package-lock.json","type":"lockfile"},"packages":[{"package":{"name":"lodash","version":"4.17.15","ecosystem":"npm"},"groups":[{"ids":["GHSA-35jh"],"max_severity":"7.2"}],"vulnerabilities":[{"id":"GHSA-35jh","summary":"Command Injection in lodash"}]}]}]}"#,
        );
        assert_eq!((&*f.place, f.severity), ("web/package-lock.json", High));
        assert_eq!(f.title, "lodash 4.17.15 has a known hole");
        let f = one(
            "npm",
            r#"{"auditReportVersion":2,"vulnerabilities":{"lodash":{"name":"lodash","severity":"high","via":[{"title":"Command Injection in lodash"}],"fixAvailable":true},"uses-it":{"name":"uses-it","severity":"high","via":["lodash"]}},"metadata":{"dependencies":{"total":3}}}"#,
        );
        assert_eq!((&*f.check, f.severity), ("library.npm.lodash", High));
        let f = one(
            "semgrep",
            r#"{"results":[{"check_id":"python.lang.security.audit.eval-detected.eval-detected","path":"app.py","start":{"line":6},"extra":{"message":"Detected the use of eval(). Avoid it.","severity":"WARNING","lines":"requires login","fingerprint":"requires login"}}],"errors":[],"paths":{"scanned":["app.py"]}}"#,
        );
        assert_eq!(
            (&*f.check, f.severity, f.line),
            ("semgrep.eval-detected", Medium, Some(6))
        );
        assert_eq!((&*f.title, &*f.shown), ("Detected the use of eval()", ""));
        let f = one(
            "trivy",
            r#"{"SchemaVersion":2,"Results":[{"Target":"Dockerfile","Misconfigurations":[{"ID":"DS002","Title":"Image user should not be 'root'","Message":"Specify a USER","Resolution":"Add a USER","Severity":"HIGH","CauseMetadata":{}}]}]}"#,
        );
        assert_eq!((&*f.check, f.line), ("trivy.DS002", None));
        let f = one(
            "cargo-audit",
            r#"{"lockfile":{"dependency-count":9},"vulnerabilities":{"found":true,"count":1,"list":[{"advisory":{"id":"RUSTSEC-2020-0071","title":"Potential segfault"},"versions":{"patched":[">=0.2.23"]},"package":{"name":"time","version":"0.1.45"}}]}}"#,
        );
        assert_eq!(f.fix, "Update to >=0.2.23.");
        let f = one(
            "nuclei",
            "{\"template-id\":\"exposed-panel\",\"info\":{\"name\":\"Panel\",\"severity\":\"info\"},\"matched-at\":\"https://app.example.com/a?token=abc\"}\n",
        );
        assert_eq!((&*f.place, f.severity), ("https://app.example.com/a", Info));
        let xml = |state, port, exit| {
            format!(
                "<?xml version=\"1.0\"?>\n<!DOCTYPE nmaprun>\n<nmaprun><host><status state=\"{state}\"/><ports><port protocol=\"tcp\" portid=\"22\"><state state=\"closed\"/></port><port protocol=\"tcp\" portid=\"{port}\"><state state=\"open\"/><service name=\"x\" product=\"Y\" version=\"1\"/></port></ports></host><runstats><finished exit=\"{exit}\"/></runstats></nmaprun>"
            )
        };
        let f = one("nmap", &xml("up", 6379, "success"));
        assert_eq!(
            (&*f.title, f.severity, &*f.shown),
            ("Port 6379 offers a database", High, "x Y 1")
        );
        assert_eq!(one("nmap", &xml("up", 443, "success")).severity, Info);
        assert!(read("nmap", &xml("down", 443, "success")).is_err());
        assert!(read("nmap", &xml("up", 443, "error")).is_err());
    }

    #[test]
    fn output_that_proves_nothing_is_an_error_and_not_a_clean_result() {
        for (tool, text) in [
            (
                "semgrep",
                r#"{"results":[],"errors":[],"paths":{"scanned":[]}}"#,
            ),
            ("semgrep", "{}"),
            ("gitleaks", ""),
            ("gitleaks", "{}"),
            ("osv-scanner", "{}"),
            ("trivy", "{}"),
            ("trivy", r#"{"SchemaVersion":2}"#),
            ("trivy", r#"{"SchemaVersion":2,"Results":[]}"#),
            ("npm", r#"{"error":{"code":"ENOLOCK"}}"#),
            (
                "npm",
                r#"{"vulnerabilities":{},"metadata":{"dependencies":{"total":0}}}"#,
            ),
            ("cargo-audit", "{}"),
            ("nuclei", "not json"),
            ("nmap", "<nmaprun/>"),
        ] {
            assert!(read(tool, text).is_err(), "{tool} {text}");
        }
        assert!(read("gitleaks", "[]").unwrap().found.is_empty());
        assert!(read("nuclei", "").unwrap().found.is_empty());
    }

    #[test]
    fn only_the_listed_address_reaches_a_network_tool() {
        let target = Target {
            origin: "http://[::1]:8080".into(),
            allowed_by: "mine".into(),
            until: None,
            added: 0,
            test_data: false,
        };
        let line = |id: &str, target| find(id).unwrap().arguments(target, Path::new("/out"));
        assert!(line("nmap", None).is_err() && line("nuclei", None).is_err());
        let nmap = line("nmap", Some(&target)).unwrap();
        assert_eq!(&nmap[nmap.len() - 2..], ["-6", "::1"]);
        let nuclei = line("nuclei", Some(&target)).unwrap().join(" ");
        assert!(nuclei.contains("-exclude-tags dos,") && nuclei.contains("-no-interactsh"));
        assert!(nuclei.contains("-disable-redirects -type http -omit-raw"));
        for tool in TOOLS.iter().filter(|t| !t.address) {
            assert!(!line(tool.id, None).unwrap().is_empty());
        }
    }

    #[test]
    fn a_dismissed_setting_stays_dismissed_when_its_line_moves() {
        let at = |line: u32| {
            one(
                "trivy",
                &format!(
                    r#"{{"SchemaVersion":2,"Results":[{{"Target":"main.tf","Misconfigurations":[{{"ID":"A1","Title":"T","Message":"M","Severity":"HIGH","CauseMetadata":{{"Resource":"bucket.a","StartLine":{line}}}}}]}}]}}"#
                ),
            )
        };
        assert_eq!(at(3).key, at(9).key);
        assert_eq!(at(9).line, Some(9));
    }

    #[test]
    fn neither_the_list_nor_the_kept_output_holds_what_was_found() {
        let dir = tempfile::tempdir().unwrap();
        let word = ["hunter", "2bats", "9wings"].concat();
        std::fs::write(
            dir.path().join("a.py"),
            format!("x = 1\nsend(\"{word}\")\n"),
        )
        .unwrap();
        let text = format!(
            r#"{{"results":[{{"check_id":"generic.secrets.security.detected-thing","path":"a.py","start":{{"line":2}},"extra":{{"message":"A thing.","severity":"ERROR","lines":"send(\"{word}\")","metavars":{{"$X":{{"abstract_content":"{word}"}}}},"fix":"{word}"}}}}],"errors":[{{"path":"b.py","message":"x"}}],"paths":{{"scanned":["a.py"]}}}}"#
        );
        let out = parse("semgrep", &text, dir.path(), None).unwrap();
        assert_eq!((out.found.len(), &*out.found[0].shown), (1, ""));
        assert!(!serde_json::to_string(&out).unwrap().contains(&word));
        assert_eq!(out.unread, ["b.py"]);
        let kept = without_contents("semgrep", &text).unwrap();
        assert!(
            !kept.contains(&word) && kept.contains("detected-thing"),
            "{kept}"
        );
        assert_eq!(without_contents("semgrep", &word), Some(String::new()));
        let line = format!(
            r#"{{"template-id":"env","response":"A={word}","extracted-results":["{word}"]}}"#
        );
        assert_eq!(
            without_contents("nuclei", &line).unwrap(),
            "{\"template-id\":\"env\"}\n"
        );
    }
}
