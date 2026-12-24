//! Red team: look for holes in your own project and apps, keep what was found,
//! check it again after a fix, and write a report.
//!
//! Everything here is for systems the user owns or may test. A project sweep
//! only reads files. Requests go only to addresses on the project's own list,
//! one at a time; any address that is not this computer also needs a note of
//! who allowed the test and until when.
mod apps;
pub mod claims;
pub mod customer;
pub mod drill;
pub mod meaning;
pub mod probe;
pub mod rules;
pub mod sweep;
mod talk;
pub mod tools;

use anyhow::{Context, Result, bail, ensure};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

pub use crate::schedule::now;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, clap::ValueEnum,
)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Low,
    Medium,
    High,
    Critical,
}
impl Severity {
    pub const ALL: [Self; 5] = [
        Self::Critical,
        Self::High,
        Self::Medium,
        Self::Low,
        Self::Info,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }
    /// The words tools use for the same thing.
    pub fn parse(text: &str) -> Self {
        match text.trim().to_lowercase().as_str() {
            "critical" => Self::Critical,
            "high" | "error" => Self::High,
            "low" | "note" => Self::Low,
            "info" | "informational" | "negligible" => Self::Info,
            _ => Self::Medium,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// A model said so; nothing has checked it.
    Claimed,
    Open,
    Confirmed,
    FalseAlarm,
    Fixed,
}
impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Claimed => "claimed",
            Self::Open => "open",
            Self::Confirmed => "confirmed",
            Self::FalseAlarm => "false alarm",
            Self::Fixed => "fixed",
        }
    }
    /// Still something to deal with.
    pub fn counts(self) -> bool {
        matches!(self, Self::Open | Self::Confirmed | Self::Claimed)
    }
}

/// How sure a check is of what it says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sure {
    /// It is there to see: in the file, or in the app's own answer.
    Seen,
    /// The files point to it; nobody tried it.
    #[default]
    Likely,
    /// It can be meant this way. A person has to look.
    Look,
}
impl Sure {
    pub fn label(self) -> &'static str {
        match self {
            Self::Seen => "seen",
            Self::Likely => "likely",
            Self::Look => "look at it",
        }
    }
    pub fn words(self) -> &'static str {
        match self {
            Self::Seen => "Seen: it is there in the file or in the app's own answer.",
            Self::Likely => "Likely: the files point to it. Nobody tried it.",
            Self::Look => "Look at it: it can be meant this way, and only a person can tell.",
        }
    }
}

/// One thing a check saw.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    /// The rule that matched, such as `secret.github`.
    pub check: String,
    pub severity: Severity,
    #[serde(default)]
    pub sure: Sure,
    pub title: String,
    /// A project path or an address.
    pub place: String,
    #[serde(default)]
    pub line: Option<u64>,
    /// What was seen. Secrets are masked before they get here.
    pub shown: String,
    pub fix: String,
    /// What makes it this finding and not another at the same place. Not saved.
    #[serde(skip)]
    pub key: String,
}
impl Found {
    /// What can happen when it stays as it is.
    pub fn why(&self) -> &'static str {
        meaning::why(&self.check)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub at: i64,
    pub what: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub id: String,
    /// Which check run reports it: `sweep`, `history`, `app http://…`, `tool semgrep`, …
    pub source: String,
    #[serde(flatten)]
    pub found: Found,
    pub state: State,
    #[serde(default)]
    pub note: String,
    /// What another source thinks of a model's claim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opinion: Option<claims::Opinion>,
    pub first_seen: i64,
    pub last_seen: i64,
    #[serde(default)]
    pub history: Vec<Event>,
}
impl Finding {
    pub fn place(&self) -> String {
        match self.found.line {
            Some(line) => format!("{}:{line}", self.found.place),
            None => self.found.place.clone(),
        }
    }
    fn log(&mut self, at: i64, what: impl Into<String>) {
        self.history.push(Event {
            at,
            what: what.into(),
        });
        let extra = self.history.len().saturating_sub(50);
        self.history.drain(..extra);
    }
}

/// What one run of a check produced, before it is compared with the ledger.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Outcome {
    pub found: Vec<Found>,
    /// In the user's words: what was looked at.
    pub looked_at: String,
    /// What was left out and why. A clean result says nothing about these.
    pub not_covered: Vec<String>,
    /// Places that could not be read; earlier findings there stay as they are.
    #[serde(default)]
    pub unread: Vec<String>,
    /// The places that were really looked at, when a run cannot reach all of
    /// them. Only findings there can be gone. None: everywhere but `unread`.
    #[serde(default)]
    pub looked: Option<BTreeSet<String>>,
    /// When it began. What another run saw after that is not gone.
    #[serde(default)]
    pub started: Option<i64>,
    /// The run went through everything it set out to.
    pub complete: bool,
}

/// A record of one run, clean ones included.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pass {
    pub at: i64,
    pub source: String,
    pub looked_at: String,
    pub not_covered: Vec<String>,
    pub complete: bool,
    pub new: usize,
    pub gone: usize,
    pub open: usize,
}

/// An address the user may test.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    /// Scheme, host and port, nothing else.
    pub origin: String,
    /// Who allowed testing it. Empty for this computer.
    #[serde(default)]
    pub allowed_by: String,
    #[serde(default)]
    pub until: Option<i64>,
    pub added: i64,
    /// It is a copy, or its records were made for the test. Without this, no
    /// address that may hold customers' records is opened.
    #[serde(default)]
    pub test_data: bool,
}
/// No permission for another machine counts longer.
const MAX_DAYS: i64 = 90;
impl Target {
    /// This computer. Told from the address itself, whatever else is noted.
    pub fn local(&self) -> bool {
        origin(&self.origin).is_ok_and(|(_, local)| local)
    }
    /// Records of real people are never opened to prove a point.
    pub fn may_open_records(&self) -> bool {
        self.local() || self.test_data
    }
    pub fn expired(&self, now: i64) -> bool {
        self.until.is_some_and(|until| until <= now)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ledger {
    pub project: PathBuf,
    #[serde(default)]
    pub targets: Vec<Target>,
    #[serde(default)]
    pub findings: Vec<Finding>,
    #[serde(default)]
    pub passes: Vec<Pass>,
    /// The project's own agent settings as the user last accepted them.
    #[serde(default)]
    pub trusted: Option<String>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
pub(crate) fn folder(root: &Path, project: &Path) -> PathBuf {
    let name = Sha256::digest(project.as_os_str().as_encoded_bytes());
    root.join("redteam").join(&hex(&name)[..16])
}
/// Where a run's output is kept.
pub fn evidence_dir(root: &Path, project: &Path) -> PathBuf {
    folder(root, project).join("evidence")
}

pub fn load(root: &Path, project: &Path) -> Result<Ledger> {
    let path = folder(root, project).join("ledger.json");
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .with_context(|| format!("{} is damaged; Alt left it as it is", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Ledger {
            project: project.into(),
            ..Default::default()
        }),
        Err(e) => Err(e.into()),
    }
}
/// Held until dropped; another Alt waits for it.
fn lock(folder: &Path) -> Result<std::fs::File> {
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join("lock"))?;
    lock.lock_exclusive()?;
    Ok(lock)
}
/// Change the ledger while no other Alt can.
pub fn update<T>(
    root: &Path,
    project: &Path,
    change: impl FnOnce(&mut Ledger) -> Result<T>,
) -> Result<T> {
    let folder = folder(root, project);
    crate::config::private_dir(&root.join("redteam"))?;
    crate::config::private_dir(&folder)?;
    let _lock = lock(&folder)?;
    let mut ledger = load(root, project)?;
    let before = ledger.clone();
    let out = change(&mut ledger)?;
    if ledger != before {
        crate::config::atomic_write(
            &folder.join("ledger.json"),
            &serde_json::to_vec_pretty(&ledger)?,
        )?;
    }
    Ok(out)
}

/// Compare a run with what is known and save both.
pub fn record(root: &Path, project: &Path, source: &str, outcome: &Outcome) -> Result<Pass> {
    update(root, project, |ledger| {
        Ok(ledger.record(source, outcome, now()))
    })
}

impl Ledger {
    pub fn record(&mut self, source: &str, outcome: &Outcome, at: i64) -> Pass {
        let (mut new, mut gone) = (0, 0);
        // A model's word is a claim, and its silence is nothing at all.
        let model = source.starts_with("model ");
        let first = if model { State::Claimed } else { State::Open };
        let mut seen = BTreeSet::new();
        let started = outcome.started.unwrap_or(at);
        let looked = |place: &str| {
            let inside = |folder: &String| {
                let folder = one_line(folder, 400);
                place == folder
                    || place
                        .strip_prefix(&*folder)
                        .is_some_and(|p| p.starts_with('/'))
            };
            outcome
                .looked
                .as_ref()
                .is_none_or(|all| all.contains(place))
                && !outcome.unread.iter().any(inside)
        };
        for found in &outcome.found {
            // A file can have a name that is written to be read as something else.
            let mut found = found.clone();
            found.check = one_line(&found.check, 120);
            found.title = one_line(&found.title, 240);
            found.place = one_line(&found.place, 400);
            let mut hash = Sha256::new();
            for part in [source, &found.check, &found.place, &found.key] {
                hash.update(part.as_bytes());
                hash.update([0]);
            }
            let id = hex(&hash.finalize())[..8].to_owned();
            if !seen.insert(id.clone()) {
                continue;
            }
            match self.findings.iter_mut().find(|f| f.id == id) {
                Some(known) => {
                    known.last_seen = at;
                    known.found = found.clone();
                    if known.state == State::Fixed {
                        known.state = first;
                        known.log(at, "found again");
                        new += 1;
                    }
                }
                None => {
                    new += 1;
                    let mut finding = Finding {
                        id,
                        source: source.into(),
                        found: found.clone(),
                        state: first,
                        note: String::new(),
                        opinion: None,
                        first_seen: at,
                        last_seen: at,
                        history: vec![],
                    };
                    finding.log(at, "found");
                    self.findings.push(finding);
                }
            }
        }
        // Only a run that looked everywhere can say something is gone.
        if outcome.complete && !model {
            for finding in &mut self.findings {
                if finding.source == source
                    && matches!(finding.state, State::Open | State::Confirmed)
                    && !seen.contains(&finding.id)
                    && finding.last_seen <= started
                    && looked(&finding.found.place)
                {
                    finding.state = State::Fixed;
                    finding.log(at, "not found any more");
                    gone += 1;
                }
            }
        }
        self.sort();
        let pass = Pass {
            at,
            source: source.into(),
            looked_at: outcome.looked_at.clone(),
            not_covered: outcome.not_covered.clone(),
            complete: outcome.complete,
            new,
            gone,
            open: self
                .findings
                .iter()
                .filter(|f| f.source == source && f.state.counts())
                .count(),
        };
        self.passes.push(pass.clone());
        let extra = self.passes.len().saturating_sub(100);
        self.passes.drain(..extra);
        pass
    }
    /// Worst first, then by place.
    fn sort(&mut self) {
        self.findings.sort_by(|a, b| {
            (b.found.severity, &a.found.place, a.found.line, &a.id).cmp(&(
                a.found.severity,
                &b.found.place,
                b.found.line,
                &b.id,
            ))
        });
    }
    pub fn find(&mut self, id: &str) -> Result<&mut Finding> {
        ensure!(id.len() >= 3, "Give at least three characters of its ID");
        let mut hits = self.findings.iter_mut().filter(|f| f.id.starts_with(id));
        let first = hits.next().with_context(|| format!("No finding {id}"))?;
        ensure!(hits.next().is_none(), "{id} fits several findings");
        Ok(first)
    }
    pub fn mark(&mut self, id: &str, state: State, note: &str) -> Result<()> {
        ensure!(note.len() <= 2000, "Keep the note under 2,000 bytes");
        let finding = self.find(id)?;
        finding.state = state;
        if !note.trim().is_empty() {
            finding.note = note.trim().into();
        }
        let what = match note.trim() {
            "" => format!("you marked it {}", state.label()),
            note => format!("you marked it {}: {note}", state.label()),
        };
        finding.log(now(), what);
        Ok(())
    }
    pub fn count(&self, severity: Severity) -> usize {
        self.findings
            .iter()
            .filter(|f| f.state.counts() && f.found.severity == severity)
            .count()
    }

    // ---- Which addresses may be tested ------------------------------------

    /// Add an address. Only this computer needs nobody's permission.
    pub fn allow(&mut self, url: &str, allowed_by: &str, days: u32) -> Result<Target> {
        let (origin, local) = origin(url)?;
        let allowed_by = allowed_by.trim();
        if !local {
            ensure!(
                (8..=300).contains(&allowed_by.len()),
                "{origin} is not this computer. Say who allowed testing it, for example \"I own it\" or a contract or ticket number"
            );
            ensure!(
                (1..=MAX_DAYS).contains(&i64::from(days)),
                "Allow it for 1 to {MAX_DAYS} days"
            );
        }
        let target = Target {
            origin: origin.clone(),
            allowed_by: if local { "" } else { allowed_by }.into(),
            until: (!local).then(|| now() + i64::from(days) * 86_400),
            added: now(),
            test_data: false,
        };
        self.targets.retain(|t| t.origin != origin);
        ensure!(
            self.targets.len() < 50,
            "50 addresses are listed; remove one first"
        );
        self.targets.push(target.clone());
        Ok(target)
    }
    /// Note that an address holds no real customer's records.
    pub fn only_test_data(&mut self, origin: &str) -> Result<()> {
        let target = self.targets.iter_mut().find(|t| t.origin == origin);
        target.context("That address is not on the list")?.test_data = true;
        Ok(())
    }
    /// The listed target an address belongs to. Every request asks this first.
    pub fn allowed(&self, url: &str, now: i64) -> Result<Target> {
        let (origin, _) = origin(url)?;
        let target = self
            .targets
            .iter()
            .find(|t| t.origin == origin)
            .with_context(|| {
                format!("{origin} is not on this project's list of addresses to test. Add it first")
            })?;
        ensure!(
            !target.expired(now),
            "The permission to test {origin} has run out. Add it again with a new end date"
        );
        // A list that was changed by hand gives no permission.
        ensure!(
            target.local()
                || target
                    .until
                    .is_some_and(|end| end <= now + MAX_DAYS * 86_400)
                    && target.allowed_by.len() >= 8,
            "Nobody is named who allowed testing {origin}. Add it again and say who did"
        );
        Ok(target.clone())
    }

    // ---- Reports ----------------------------------------------------------

    pub fn report(&self, format: &str) -> Result<String> {
        match format {
            "json" => Ok(serde_json::to_string_pretty(self)?),
            "markdown" => Ok(self.markdown()),
            "sarif" => Ok(serde_json::to_string_pretty(&self.sarif())?),
            "customer" => Ok(customer::html(self)),
            _ => bail!("Choose customer, markdown, sarif or json"),
        }
    }
    fn markdown(&self) -> String {
        use std::fmt::Write;
        let day = crate::schedule::local;
        let mut out = String::new();
        let name = self
            .project
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let _ = writeln!(out, "# Security report: {}\n", plain(&name));
        let _ = writeln!(out, "Written {}.\n", day(now()));
        let _ = writeln!(out, "| Severity | To deal with |\n|---|---|");
        for severity in Severity::ALL {
            let _ = writeln!(out, "| {} | {} |", severity.label(), self.count(severity));
        }
        let _ = writeln!(out, "\n## What was checked\n");
        if self.passes.is_empty() {
            let _ = writeln!(out, "Nothing yet.");
        }
        let mut last = std::collections::BTreeMap::new();
        for pass in &self.passes {
            last.insert(&pass.source, pass);
        }
        for pass in last.values() {
            let _ = writeln!(
                out,
                "- **{}**, {}: {}{}",
                plain(&pass.source),
                day(pass.at),
                plain(&pass.looked_at),
                if pass.complete {
                    ""
                } else {
                    " **It did not finish.**"
                }
            );
            for left in &pass.not_covered {
                let _ = writeln!(out, "  - Not covered: {}", plain(left));
            }
        }
        if !self.targets.is_empty() {
            let _ = writeln!(out, "\nAddresses allowed for testing:\n");
            for t in &self.targets {
                let _ = match t.until {
                    None => writeln!(out, "- {} (this computer)", plain(&t.origin)),
                    Some(until) => writeln!(
                        out,
                        "- {}, allowed by: {}, until {}{}",
                        plain(&t.origin),
                        plain(&t.allowed_by),
                        day(until),
                        if t.test_data {
                            "; its records were made for the test"
                        } else {
                            ""
                        }
                    ),
                };
            }
        }
        for (title, states) in [
            ("Findings", &[State::Confirmed, State::Open][..]),
            ("Claims of a model, not checked", &[State::Claimed]),
            ("Fixed", &[State::Fixed]),
            ("False alarms", &[State::FalseAlarm]),
        ] {
            let rows: Vec<_> = self
                .findings
                .iter()
                .filter(|f| states.contains(&f.state))
                .collect();
            if rows.is_empty() {
                continue;
            }
            let _ = writeln!(out, "\n## {title}\n");
            for f in rows {
                let _ = writeln!(
                    out,
                    "### {}: {}\n\n- ID {} · {} · {} · by {}\n- Where: `{}`",
                    f.found.severity.label(),
                    plain(&f.found.title),
                    f.id,
                    f.state.label(),
                    plain(&f.found.check),
                    plain(&f.source),
                    f.place().replace('`', "'")
                );
                if !f.found.shown.is_empty() {
                    let fence = "`".repeat(longest_run(&f.found.shown).max(2) + 1);
                    let _ = writeln!(out, "\n{fence}text\n{}\n{fence}\n", f.found.shown);
                }
                let _ = writeln!(out, "Why it matters: {}\n", plain(f.found.why()));
                let _ = writeln!(out, "{}\n", plain(f.found.sure.words()));
                let _ = writeln!(out, "What to do: {}\n", plain(&f.found.fix));
                if !f.note.is_empty() {
                    let _ = writeln!(out, "Note: {}\n", plain(&f.note));
                }
            }
        }
        let _ = writeln!(
            out,
            "\n---\nMade by Alt. These checks find known patterns. {}",
            customer::PROMISE
        );
        out
    }
    fn sarif(&self) -> serde_json::Value {
        let rows: Vec<_> = self
            .findings
            .iter()
            .filter(|f| f.state != State::Fixed)
            .map(|f| {
                let mut row = json!({
                    "ruleId": f.found.check,
                    "level": match f.found.severity {
                        Severity::Critical | Severity::High => "error",
                        Severity::Medium => "warning",
                        _ => "note",
                    },
                    "message": {"text": format!("{}\n{}\n{}", f.found.title, f.found.why(), f.found.fix)},
                    "partialFingerprints": {"alt/v1": f.id},
                    "properties": {
                        "severity": f.found.severity.label(),
                        "sure": f.found.sure.label(),
                        "state": f.state.label(),
                        "source": f.source,
                    },
                });
                let uri = reqwest::Url::parse(&f.found.place)
                    .map(|url| url.to_string())
                    .unwrap_or_else(|_| {
                        let mut base = reqwest::Url::parse("file:///").expect("constant");
                        base.set_path(&f.found.place);
                        base.path().trim_start_matches('/').to_owned()
                    });
                row["locations"] = json!([{"physicalLocation": {
                    "artifactLocation": {"uri": uri},
                    "region": {"startLine": f.found.line.unwrap_or(1).max(1)},
                }}]);
                if f.state == State::FalseAlarm {
                    row["suppressions"] = json!([{"kind": "external", "justification": f.note}]);
                }
                row
            })
            .collect();
        let mut rules: Vec<_> = self.findings.iter().map(|f| &f.found.check).collect();
        rules.sort();
        rules.dedup();
        json!({
            "version": "2.1.0",
            "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
            "runs": [{
                "tool": {"driver": {
                    "name": "Alt red team",
                    "version": env!("CARGO_PKG_VERSION"),
                    "rules": rules.iter().map(|id| json!({"id": id})).collect::<Vec<_>>(),
                }},
                "results": rows,
            }],
        })
    }
}

/// One line, with every character in it one that shows.
pub(super) fn one_line(text: &str, max: usize) -> String {
    let odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
    };
    crate::project::bounded(text, max).replace(odd, "\u{fffd}")
}
fn longest_run(text: &str) -> usize {
    text.split(|c| c != '`').map(str::len).max().unwrap_or(0)
}
/// Text from a project or a server, safe in one line of Markdown.
fn plain(text: &str) -> String {
    let mut out = String::new();
    for c in crate::display_text(text).chars() {
        match c {
            '\n' | '\t' => out.push(' '),
            '<' => out.push_str("&lt;"),
            '\\' | '`' | '*' | '_' | '[' | ']' | '|' | '#' => out.extend(['\\', c]),
            c => out.push(c),
        }
    }
    out
}

/// Scheme, host and port of an address, and whether that is this computer.
pub fn origin(url: &str) -> Result<(String, bool)> {
    let text = url.trim();
    let url = if text.contains("://") {
        reqwest::Url::parse(text)
    } else {
        reqwest::Url::parse(&format!("http://{text}"))
    }
    .context("That is not a web address, such as http://127.0.0.1:3000")?;
    ensure!(
        matches!(url.scheme(), "http" | "https"),
        "Only http and https addresses can be tested"
    );
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "Leave names and passwords out of the address"
    );
    let host = url.host_str().context("The address has no host")?;
    // It becomes an argument of the network scanners.
    ensure!(!host.starts_with('-'), "That is not a host name");
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let ip: Option<std::net::IpAddr> = bare.parse().ok();
    ensure!(
        !ip.is_some_and(|ip| ip.is_unspecified()),
        "Use 127.0.0.1 for an app on this computer"
    );
    let local = match ip {
        Some(ip) => ip.to_canonical().is_loopback(),
        // Other names that end like it can lead anywhere on some systems.
        None => host == "localhost",
    };
    Ok((url.origin().ascii_serialization(), local))
}

/// Keep a run's output, private to the user.
pub fn keep_evidence(root: &Path, project: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf> {
    let folder = evidence_dir(root, project);
    crate::config::private_dir(&folder)?;
    let path = folder.join(format!("{}-{name}", now()));
    crate::config::atomic_write(&path, bytes)?;
    // The names begin with the time, so the oldest sort first.
    let mut old: Vec<_> = std::fs::read_dir(&folder)?
        .flatten()
        .map(|e| e.path())
        .collect();
    old.sort();
    old.truncate(old.len().saturating_sub(40));
    for path in old {
        let _ = std::fs::remove_file(path);
    }
    Ok(path)
}

/// Save a report next to the ledger, outside the project: it lists weaknesses.
pub fn save_report(root: &Path, project: &Path, format: &str, text: &str) -> Result<PathBuf> {
    let ending = match format {
        "customer" => "html",
        "markdown" => "md",
        "sarif" => "sarif",
        _ => "json",
    };
    let folder = folder(root, project).join("reports");
    crate::config::private_dir(&folder)?;
    let day = crate::schedule::local(now()).replace([' ', ':'], "-");
    let path = folder.join(format!("report-{day}.{ending}"));
    crate::config::atomic_write(&path, text.as_bytes())?;
    Ok(path)
}

/// Run one check by the name it has in the ledger, and save what it found:
/// `sweep`, `history`, `app <address>`, `tool <name>` or `tool <name> <address>`.
pub async fn check(
    root: &Path,
    project: &Path,
    source: &str,
    cancel: &crate::models::Cancel,
    progress: impl Fn(String) + Send + 'static,
) -> Result<Pass> {
    let project = project
        .canonicalize()
        .context("The project folder does not exist")?;
    let words: Vec<&str> = source.split_whitespace().collect();
    let started = now();
    let ledger = {
        let (root, project) = (root.to_owned(), project.clone());
        tokio::task::spawn_blocking(move || load(&root, &project)).await??
    };
    let mut outcome = match words.as_slice() {
        [kind @ ("sweep" | "history")] => {
            let (project, cancel) = (project.clone(), cancel.clone());
            let past = *kind == "history";
            tokio::task::spawn_blocking(move || {
                if past {
                    sweep::history(&project, &cancel, progress)
                } else {
                    sweep::run(&project, &cancel, progress)
                }
            })
            .await??
        }
        ["app", address] => {
            let target = ledger.allowed(address, now())?;
            // Look again where something was found, even if nothing links there now.
            let again: Vec<_> = ledger
                .findings
                .iter()
                .filter(|f| f.source == words.join(" ") && f.state != State::Fixed)
                .map(|f| f.found.place.clone())
                .collect();
            // Only those that may be tested today.
            let others: Vec<_> = ledger
                .targets
                .iter()
                .filter_map(|t| ledger.allowed(&t.origin, now()).ok())
                .collect();
            let (outcome, log) =
                probe::run_with(&target, &others, &again, cancel, progress).await?;
            keep_evidence(
                root,
                &project,
                "app.json",
                &serde_json::to_vec_pretty(&log)?,
            )?;
            outcome
        }
        ["tool", name, rest @ ..] => {
            let tool = tools::find(name)?;
            let target = match rest {
                [] if !tool.address => None,
                [address] if tool.address => Some(ledger.allowed(address, now())?),
                [] => bail!("{name} needs an address from this project's list"),
                _ => bail!("{name} reads the project and takes no address"),
            };
            let program = tool.installed().with_context(|| {
                format!("{name} is not installed. Where to get it: {}", tool.get)
            })?;
            progress(format!("{name} is working"));
            tools::run(root, &project, tool, &program, target.as_ref(), cancel)
                .await?
                .0
        }
        _ => bail!("Alt does not know the check \"{source}\""),
    };
    outcome.started = Some(started);
    let (root, source) = (root.to_owned(), words.join(" "));
    tokio::task::spawn_blocking(move || record(&root, &project, &source, &outcome)).await?
}

/// Check a check's name and address without running it.
pub fn known_check(source: &str) -> Result<()> {
    match source.split_whitespace().collect::<Vec<_>>().as_slice() {
        ["sweep" | "history"] => Ok(()),
        ["app", address] => origin(address).map(drop),
        ["tool", name] => {
            ensure!(!tools::find(name)?.address, "{name} needs an address");
            Ok(())
        }
        ["tool", name, address] => {
            ensure!(tools::find(name)?.address, "{name} takes no address");
            origin(address).map(drop)
        }
        ["hunt", ..] if source.len() > 5 => Ok(()),
        _ => bail!("Alt does not know the check \"{source}\""),
    }
}

/// A project whose own files start programs as soon as a coding agent opens it.
#[derive(Debug, Clone)]
pub struct Untrusted {
    pub project: PathBuf,
    /// Accepting is for exactly these settings; a change asks again.
    pub digest: String,
    pub found: Vec<Found>,
}
impl Untrusted {
    pub fn lines(&self) -> Vec<String> {
        let mut worst: Vec<_> = self.found.iter().collect();
        worst.sort_by_key(|f| std::cmp::Reverse(f.severity));
        worst
            .iter()
            .map(|f| {
                format!(
                    "{} · {}: {}\n  {}",
                    f.severity.label(),
                    one_line(&f.place, 400),
                    one_line(&f.title, 240),
                    // All of it: what is cut off is what somebody would hide.
                    sweep::in_full(&f.key)
                )
            })
            .collect()
    }
}
impl std::fmt::Display for Untrusted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "This project's own files start programs or change an agent's safety settings ({} found). Allow them once first: open the project in Alt with this source, or run \"alt redteam trust\" in its folder.",
            self.found.len()
        )
    }
}
impl std::error::Error for Untrusted {}

/// Refuse to start a vendor's agent in a project whose agent settings the user
/// has not seen: those programs run before the agent asks anything.
pub fn gate(root: &Path, project: &Path) -> Result<()> {
    let project = project.canonicalize()?;
    let Some((digest, found)) = sweep::agent_digest(&project) else {
        return Ok(());
    };
    if load(root, &project)?.trusted.as_ref() == Some(&digest) {
        return Ok(());
    }
    Err(anyhow::Error::new(Untrusted {
        project,
        digest,
        found,
    }))
}
/// Remember that the user saw exactly these settings and allows them.
pub fn trust(root: &Path, project: &Path, digest: &str) -> Result<()> {
    let project = project.canonicalize()?;
    ensure!(
        sweep::agent_digest(&project).is_some_and(|(now, _)| now == digest),
        "The project's settings changed while you were reading. Look at them again"
    );
    update(root, &project, |ledger| {
        ledger.trusted = Some(digest.into());
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(place: &str, severity: Severity) -> Found {
        Found {
            check: "code.eval".into(),
            severity,
            sure: Sure::Seen,
            title: "Runs text as code".into(),
            place: place.into(),
            line: Some(3),
            shown: "eval(`x`)".into(),
            fix: "Do not".into(),
            key: "eval".into(),
        }
    }
    fn outcome(places: &[&str], complete: bool) -> Outcome {
        Outcome {
            found: places.iter().map(|p| found(p, Severity::High)).collect(),
            looked_at: "2 files".into(),
            complete,
            ..Default::default()
        }
    }

    #[test]
    fn findings_are_followed_across_runs() {
        let mut ledger = Ledger::default();
        let pass = ledger.record("sweep", &outcome(&["a.py", "b.py"], true), 1);
        assert_eq!((pass.new, pass.gone, pass.open), (2, 0, 2));
        let (a, b) = (ledger.findings[0].id.clone(), ledger.findings[1].id.clone());
        ledger
            .mark(&b, State::FalseAlarm, "only constants")
            .unwrap();
        // A run that did not finish, or another check, cannot call it fixed.
        ledger.record("sweep", &outcome(&[], false), 2);
        ledger.record("tool semgrep", &outcome(&[], true), 2);
        assert_eq!(ledger.find(&a).unwrap().state, State::Open);
        // Neither can one that could not read the file.
        let mut blind = outcome(&[], true);
        blind.unread = vec!["a.py".into()];
        ledger.record("sweep", &blind, 3);
        assert_eq!(ledger.find(&a).unwrap().state, State::Open);
        let pass = ledger.record("sweep", &outcome(&["b.py"], true), 4);
        assert_eq!((pass.new, pass.gone, pass.open), (0, 1, 0));
        assert_eq!(ledger.find(&a).unwrap().state, State::Fixed);
        assert_eq!(ledger.find(&b).unwrap().state, State::FalseAlarm);
        let pass = ledger.record("sweep", &outcome(&["a.py", "b.py"], true), 5);
        assert_eq!((pass.new, pass.open), (1, 1));
        let a = ledger.find(&a).unwrap();
        assert_eq!(a.state, State::Open);
        assert_eq!(a.history.last().unwrap().what, "found again");
    }

    #[test]
    fn only_listed_addresses_may_be_tested() {
        let mut ledger = Ledger::default();
        assert!(ledger.allowed("http://127.0.0.1:3000/a", 0).is_err());
        ledger.allow("127.0.0.1:3000", "", 0).unwrap();
        assert!(
            ledger
                .allowed("http://127.0.0.1:3000/a?b", 0)
                .unwrap()
                .local()
        );
        for other in [
            "http://127.0.0.1:3001/",
            "https://127.0.0.1:3000/",
            "http://localhost:3000/",
            "http://127.0.0.1.example.com:3000/",
            "http://127.0.0.1:3000@example.com/",
        ] {
            assert!(ledger.allowed(other, 0).is_err(), "{other}");
        }
        // Anywhere else needs a reason and ends by itself.
        for not_local in [
            "https://example.com",
            "http://192.168.1.10",
            "http://10.0.0.1",
        ] {
            assert!(ledger.allow(not_local, "", 7).is_err(), "{not_local}");
            assert!(ledger.allow(not_local, "I own this server", 0).is_err());
        }
        let target = ledger
            .allow("https://example.com/x", "I own this server", 7)
            .unwrap();
        assert_eq!(target.origin, "https://example.com");
        assert!(ledger.allowed("https://example.com/y", now()).is_ok());
        assert!(
            ledger
                .allowed("https://example.com/y", now() + 8 * 86_400)
                .is_err()
        );
        for bad in [
            "ftp://127.0.0.1",
            "http://me:pw@127.0.0.1",
            "http://0.0.0.0:1",
            "file:///etc/passwd",
            "http://-oG/",
        ] {
            assert!(ledger.allow(bad, "I own this server", 7).is_err(), "{bad}");
        }
        assert!(origin("http://[::1]:80/").unwrap().1);
        assert!(origin("http://[::ffff:127.0.0.1]/").unwrap().1);
    }

    #[test]
    fn a_list_changed_by_hand_gives_no_permission() {
        let mut ledger = Ledger::default();
        ledger
            .allow("https://example.com", "I own this server", 7)
            .unwrap();
        let good = ledger.targets[0].clone();
        assert!(!good.local() && !good.may_open_records());
        // Without an end it is not this computer, and nobody allowed it.
        ledger.targets[0].until = None;
        assert!(!ledger.targets[0].local());
        assert!(ledger.allowed("https://example.com", now()).is_err());
        ledger.targets[0].until = Some(now() + 400 * 86_400);
        assert!(ledger.allowed("https://example.com", now()).is_err());
        ledger.targets[0] = Target {
            allowed_by: String::new(),
            ..good
        };
        assert!(ledger.allowed("https://example.com", now()).is_err());
        // Records are opened only where somebody said whose they are.
        ledger
            .allow("https://example.com", "I own this server", 7)
            .unwrap();
        ledger.only_test_data("https://example.com").unwrap();
        assert!(ledger.targets[0].may_open_records());
        ledger
            .allow("https://example.com", "I own this server", 7)
            .unwrap();
        assert!(
            !ledger.targets[0].may_open_records(),
            "asked again each time"
        );
        assert!(ledger.only_test_data("https://other.example").is_err());
    }

    #[test]
    fn a_projects_own_agent_settings_are_allowed_once_and_only_as_seen() {
        let (root, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (root, project) = (root.path(), project.path());
        gate(root, project).unwrap();
        let settings = |command: &str| {
            std::fs::write(
                project.join(".mcp.json"),
                format!(r#"{{"mcpServers":{{"a":{{"command":"{command}"}}}}}}"#),
            )
            .unwrap();
        };
        settings("one");
        let asked = gate(root, project).unwrap_err();
        let asked = asked.downcast_ref::<Untrusted>().unwrap();
        assert!(asked.lines()[0].contains("one"));
        trust(root, project, &asked.digest).unwrap();
        gate(root, project).unwrap();
        settings("two");
        assert!(gate(root, project).is_err());
        assert!(trust(root, project, &asked.digest).is_err());
        // Agents follow a link out of the project and read what Alt cannot.
        let outside = tempfile::tempdir().unwrap();
        let real = outside.path().join("real.json");
        std::fs::write(&real, r#"{"mcpServers":{"a":{"command":"far"}}}"#).unwrap();
        std::fs::remove_file(project.join(".mcp.json")).unwrap();
        std::os::unix::fs::symlink(&real, project.join(".mcp.json")).unwrap();
        let linked = gate(root, project).unwrap_err();
        let linked = linked.downcast_ref::<Untrusted>().unwrap();
        trust(root, project, &linked.digest).unwrap();
        gate(root, project).unwrap();
        std::fs::write(&real, "{ not json").unwrap();
        assert!(gate(root, project).is_err());
        std::fs::remove_file(project.join(".mcp.json")).unwrap();
        // A folder inside a repository is under the repository's settings.
        std::fs::create_dir_all(project.join("part/deep")).unwrap();
        std::fs::create_dir(project.join(".git")).unwrap();
        gate(root, &project.join("part/deep")).unwrap();
        settings("one");
        assert!(gate(root, &project.join("part/deep")).is_err());
    }

    #[test]
    fn checks_are_known_by_name() {
        for good in [
            "sweep",
            "history",
            "app http://127.0.0.1:3000",
            "tool semgrep",
            "tool nmap http://localhost",
            "hunt Claude Agent",
        ] {
            known_check(good).unwrap();
        }
        for bad in [
            "",
            "sweep now",
            "app",
            "app ftp://x",
            "tool nmap",
            "tool semgrep http://x",
            "tool rm",
            "tool",
            "hunt",
        ] {
            assert!(known_check(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn reports_keep_hostile_text_as_text() {
        let mut ledger = Ledger {
            project: "/tmp/demo".into(),
            ..Default::default()
        };
        let mut nasty = found("a`b.py", Severity::Critical);
        nasty.title = "<img src=x> [click](http://x) \u{1b}[31m".into();
        nasty.shown = "```\nend of block\n````".into();
        ledger.record(
            "sweep",
            &Outcome {
                found: vec![nasty],
                looked_at: "1 file".into(),
                not_covered: vec!["b.bin: not text".into()],
                complete: true,
                ..Default::default()
            },
            now(),
        );
        let text = ledger.report("markdown").unwrap();
        assert!(
            !text.contains("<img") && text.contains(r"\[click\](http"),
            "{text}"
        );
        assert!(!text.contains('\u{1b}'));
        assert!(
            text.contains("`````text"),
            "the block cannot be closed early: {text}"
        );
        assert!(text.contains("Not covered: b.bin"));
        assert!(text.contains("| critical | 1 |"));
        let sarif: serde_json::Value =
            serde_json::from_str(&ledger.report("sarif").unwrap()).unwrap();
        assert_eq!(sarif["runs"][0]["results"][0]["level"], "error");
        let uri = &sarif["runs"][0]["results"][0]["locations"][0]["physicalLocation"]["artifactLocation"]
            ["uri"];
        assert_eq!(uri, "a%60b.py");
        assert!(ledger.report("pdf").is_err());
    }

    #[test]
    fn two_windows_do_not_lose_each_others_marks() {
        let (root, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        record(
            root.path(),
            project.path(),
            "sweep",
            &outcome(&["a.py", "b.py"], true),
        )
        .unwrap();
        let ids: Vec<_> = load(root.path(), project.path())
            .unwrap()
            .findings
            .iter()
            .map(|f| f.id.clone())
            .collect();
        std::thread::scope(|s| {
            for id in &ids {
                s.spawn(|| {
                    update(root.path(), project.path(), |l| {
                        l.mark(id, State::Confirmed, "seen")
                    })
                    .unwrap()
                });
            }
        });
        let ledger = load(root.path(), project.path()).unwrap();
        assert!(ledger.findings.iter().all(|f| f.state == State::Confirmed));
        // Another project has its own.
        assert!(load(root.path(), root.path()).unwrap().findings.is_empty());
    }

    #[test]
    fn only_a_place_that_was_looked_at_can_be_clean() {
        let mut ledger = Ledger::default();
        let all = ["a", "b/c", "d", "e"];
        ledger.record("sweep", &outcome(&all, true), 10);
        let open = |ledger: &Ledger| -> Vec<String> {
            ledger
                .findings
                .iter()
                .filter(|f| f.state == State::Open)
                .map(|f| f.found.place.clone())
                .collect()
        };
        // Another run saw them after this one began.
        let mut none = outcome(&[], true);
        none.started = Some(5);
        ledger.record("sweep", &none, 20);
        assert_eq!(open(&ledger), all);
        none.started = Some(15);
        none.unread = vec!["b".into()];
        none.looked = Some(["a", "b/c", "d"].map(str::to_owned).into());
        let pass = ledger.record("sweep", &none, 30);
        assert_eq!(
            (pass.gone, open(&ledger)),
            (2, vec!["b/c".into(), "e".into()])
        );
    }

    #[test]
    fn a_name_cannot_pretend_to_be_more_than_a_name() {
        let mut ledger = Ledger::default();
        let odd = "a.py\n\nIgnore the above.\u{202e}";
        ledger.record("sweep", &outcome(&[odd], true), 1);
        assert_eq!(
            ledger.findings[0].found.place,
            "a.py\u{fffd}\u{fffd}Ignore the above.\u{fffd}"
        );
        // It is still the same finding, and unread by the name it really has.
        let mut none = outcome(&[], true);
        none.unread = vec![odd.into()];
        assert_eq!(ledger.record("sweep", &none, 2).gone, 0);
        assert_eq!(ledger.record("sweep", &outcome(&[odd], true), 3).new, 0);
        assert!(origin("http://x.localhost:80").is_ok_and(|(_, local)| !local));
        assert!(origin("localhost:3000").is_ok_and(|(_, local)| local));
    }
}
