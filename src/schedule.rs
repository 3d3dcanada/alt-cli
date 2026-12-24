//! Scheduled jobs: ask a source or run a command at set times.
//!
//! Times are the computer's local time. A due job starts as an ordinary
//! terminal job, so its output, limits and Stop work as everywhere else. Two
//! things can start due jobs, an open Alt and the optional background service;
//! a lock and the saved "handled" time keep any slot from running twice.
use crate::jobs;
use anyhow::{Context, Result, bail, ensure};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const FILE: &str = "schedules.json";
const KEEP_RUNS: usize = 30;
/// A slot missed for longer than this is skipped, not caught up.
const CATCH_UP_SECS: i64 = 24 * 3600;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Task {
    /// A message to one saved source.
    Ask { source: String, prompt: String },
    /// A shell command with the user's own permissions.
    Command { command: String },
    /// One of the red team's checks, by its name there.
    Check { check: String },
}
/// What an unattended message may do; nobody is there to approve anything.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    /// Look and report.
    #[default]
    Read,
    /// Also edit files of this project; undo covers them.
    Edit,
    /// Any command and network access, without asking.
    Full,
}
impl Reach {
    pub fn label(self) -> &'static str {
        match self {
            Self::Read => "only reads",
            Self::Edit => "may edit project files",
            Self::Full => "may do anything",
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Run {
    pub id: String,
    pub at: i64,
    /// running, ok, failed, stopped or skipped.
    pub state: String,
    #[serde(default)]
    pub note: String,
    /// The start of an answer or the end of a command's output, for the list.
    #[serde(default)]
    pub said: String,
    #[serde(default)]
    pub job: Option<String>,
    /// The conversation an asked source wrote its answer to.
    #[serde(default)]
    pub session: Option<String>,
    /// The user has not looked at it yet.
    #[serde(default)]
    pub unread: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Schedule {
    pub id: String,
    pub name: String,
    /// Five cron fields in local time.
    pub cron: String,
    pub task: Task,
    pub project: PathBuf,
    #[serde(default)]
    pub reach: Reach,
    pub timeout_secs: u64,
    pub enabled: bool,
    /// Run once when the computer was off at the set time.
    #[serde(default)]
    pub catch_up: bool,
    /// Due, but another scheduled job was running.
    #[serde(default)]
    pub waiting: bool,
    /// Every slot up to here has been run or skipped.
    pub handled: i64,
    #[serde(default)]
    pub runs: Vec<Run>,
}
impl Schedule {
    pub fn new(name: &str, cron: &str, task: Task, project: &Path) -> Result<Self> {
        let made = Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.trim().into(),
            cron: parse_when(cron)?,
            task,
            project: project
                .canonicalize()
                .context("The project folder does not exist")?,
            reach: Reach::Read,
            timeout_secs: 1800,
            enabled: true,
            catch_up: true,
            waiting: false,
            handled: now(),
            runs: vec![],
        };
        made.validate()?;
        Ok(made)
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.name.is_empty() && self.name.len() <= 120,
            "Give the schedule a name of up to 120 bytes"
        );
        ensure!(
            (60..=86_400).contains(&self.timeout_secs),
            "The time limit must be between 1 minute and 24 hours"
        );
        Cron::parse(&self.cron)?;
        match &self.task {
            Task::Ask { source, prompt } => {
                ensure!(!source.is_empty(), "Choose a source");
                ensure!(!prompt.trim().is_empty(), "Write the message to send");
                ensure!(prompt.len() <= 32_000, "The message is over 32 KB");
            }
            Task::Command { command } => {
                ensure!(!command.trim().is_empty(), "Write the command to run");
                ensure!(command.len() <= 32_000, "The command is over 32 KB");
            }
            Task::Check { check } => crate::redteam::known_check(check)?,
        }
        Ok(())
    }
    pub fn next(&self) -> Option<i64> {
        self.enabled
            .then(|| next_after(&Cron::parse(&self.cron).ok()?, self.handled))
            .flatten()
    }
    pub fn running(&self) -> bool {
        self.runs.last().is_some_and(|r| r.state == "running")
    }
    pub fn unread(&self) -> usize {
        self.runs.iter().filter(|r| r.unread).count()
    }
    pub fn what(&self) -> String {
        match &self.task {
            Task::Ask { source, .. } => format!("asks {source} · {}", self.reach.label()),
            Task::Command { .. } => "runs a command · may do anything".into(),
            Task::Check { check } if check.starts_with("tool") => {
                "security check · starts an installed scanner".into()
            }
            Task::Check { check } if check.starts_with("hunt") => {
                "security check · asks a model · only reads".into()
            }
            Task::Check { .. } => "security check · changes nothing".into(),
        }
    }
    pub fn text(&self) -> &str {
        match &self.task {
            Task::Ask { prompt, .. } => prompt,
            Task::Command { command } => command,
            Task::Check { check } => check,
        }
    }
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

// ---- Times -----------------------------------------------------------------

/// The five cron fields as sets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cron {
    minutes: BTreeSet<u32>,
    hours: BTreeSet<u32>,
    days: BTreeSet<u32>,
    months: BTreeSet<u32>,
    weekdays: BTreeSet<u32>,
    /// With both day fields limited, cron runs on days that match either.
    either_day: bool,
}
const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const DAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
const DAY_NAMES: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
fn field(text: &str, low: u32, high: u32, names: &[&str]) -> Result<BTreeSet<u32>> {
    let number = |s: &str| -> Result<u32> {
        let n = match names.iter().position(|n| s.eq_ignore_ascii_case(n)) {
            Some(at) => at as u32 + low,
            None => s
                .parse()
                .with_context(|| format!("“{s}” is not a number in “{text}”"))?,
        };
        ensure!(
            (low..=high).contains(&n),
            "{n} is outside {low}–{high} in “{text}”"
        );
        Ok(n)
    };
    let mut out = BTreeSet::new();
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((range, step)) => (
                range,
                step.parse::<u32>()
                    .ok()
                    .filter(|s| *s > 0)
                    .with_context(|| format!("“{part}” needs a step above 0"))?,
            ),
            None => (part, 1),
        };
        let (from, to) = match range.split_once('-') {
            _ if range == "*" => (low, high),
            Some((a, b)) => (number(a)?, number(b)?),
            None if part.contains('/') => (number(range)?, high),
            None => (number(range)?, number(range)?),
        };
        ensure!(from <= to, "“{part}” runs backwards");
        out.extend((from..=to).step_by(step as usize));
    }
    Ok(out)
}
impl Cron {
    pub fn parse(text: &str) -> Result<Self> {
        let f: Vec<&str> = text.split_whitespace().collect();
        ensure!(
            f.len() == 5,
            "A cron time has five fields: minute hour day month weekday"
        );
        let mut weekdays = field(f[4], 0, 7, &DAYS)?;
        if weekdays.remove(&7) {
            weekdays.insert(0);
        }
        Ok(Self {
            minutes: field(f[0], 0, 59, &[])?,
            hours: field(f[1], 0, 23, &[])?,
            days: field(f[2], 1, 31, &[])?,
            months: field(f[3], 1, 12, &MONTHS)?,
            weekdays,
            either_day: !f[2].starts_with('*') && !f[4].starts_with('*'),
        })
    }
    fn on(&self, day: i64) -> bool {
        let (_, month, date) = civil(day);
        let (d, w) = (
            self.days.contains(&date),
            self.weekdays.contains(&weekday(day)),
        );
        self.months.contains(&month) && if self.either_day { d || w } else { d && w }
    }
}

/// Accepts cron fields and plain words such as "weekdays at 8:30".
pub fn parse_when(text: &str) -> Result<String> {
    let clean = text.trim().to_lowercase();
    if clean.split_whitespace().count() == 5 && Cron::parse(&clean).is_ok() {
        return Ok(clean.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    let words = clean
        .trim_start_matches("every ")
        .trim_start_matches("each ")
        .replace(" at ", " ")
        .replace(" am", "am")
        .replace(" pm", "pm");
    let words: Vec<&str> = words.split_whitespace().collect();
    let example = "Try “every day at 9:00”, “weekdays at 8:30”, “monday at 10:00”, “every 2 hours” or cron fields such as “0 9 * * 1-5”";
    let time = |t: Option<&&str>| -> Result<(u32, u32)> {
        let raw = t.with_context(|| format!("Add a time. {example}"))?;
        let (raw, add) = match (raw.strip_suffix("am"), raw.strip_suffix("pm")) {
            (Some(r), _) => (r, Some(0)),
            (_, Some(r)) => (r, Some(12)),
            _ => (*raw, None),
        };
        let (h, m) = raw.split_once(':').unwrap_or((raw, "0"));
        let (mut h, m): (u32, u32) = (
            h.parse()
                .ok()
                .with_context(|| format!("“{raw}” is not a time. {example}"))?,
            m.parse()
                .ok()
                .with_context(|| format!("“{raw}” is not a time. {example}"))?,
        );
        if let Some(add) = add {
            ensure!((1..=12).contains(&h), "“{raw}” is not a 12-hour time");
            h = h % 12 + add;
        }
        ensure!(h < 24 && m < 60, "“{raw}” is not a time of day");
        Ok((h, m))
    };
    let cron = match words.as_slice() {
        ["hour" | "hourly" | "@hourly"] => "0 * * * *".into(),
        ["minute"] => "* * * * *".into(),
        [n, unit] if n.parse::<u32>().is_ok() => {
            let n: u32 = n.parse()?;
            match unit.trim_end_matches('s') {
                "minute" | "min" if n > 0 && n < 60 && 60 % n == 0 => format!("*/{n} * * * *"),
                "hour" if n > 0 && n < 24 && 24 % n == 0 => format!("0 */{n} * * *"),
                "minute" | "min" => {
                    bail!("Minutes must divide an hour evenly: 5, 10, 15, 20 or 30")
                }
                "hour" => bail!("Hours must divide a day evenly: 2, 3, 4, 6, 8 or 12"),
                _ => bail!("Alt could not read “{text}”. {example}"),
            }
        }
        [day, rest @ ..] => {
            let days = match day.trim_end_matches('s') {
                "day" | "daily" | "@daily" => "*".to_owned(),
                "weekday" => "1-5".into(),
                "weekend" => "0,6".into(),
                day => {
                    let found: Vec<String> = day
                        .split(',')
                        .map(|d| {
                            let d = d.trim_end_matches('s');
                            DAYS.iter()
                                .position(|n| d.len() >= 3 && d.starts_with(n))
                                // "monthly" is no Monday.
                                .filter(|n| DAY_NAMES[*n].to_lowercase().starts_with(d))
                                .map(|n| n.to_string())
                                .with_context(|| format!("Alt could not read “{text}”. {example}"))
                        })
                        .collect::<Result<_>>()?;
                    found.join(",")
                }
            };
            ensure!(rest.len() <= 1, "Alt could not read “{text}”. {example}");
            let (h, m) = time(rest.first())?;
            format!("{m} {h} * * {days}")
        }
        [] => bail!("Say when it should run. {example}"),
    };
    Cron::parse(&cron)?;
    Ok(cron)
}

/// A cron time in words, or the fields themselves when they are unusual.
pub fn describe(cron: &str) -> String {
    let f: Vec<&str> = cron.split_whitespace().collect();
    let [minute, hour, "*", "*", days] = f.as_slice() else {
        return cron.into();
    };
    if let (Some(n), "*", "*") = (minute.strip_prefix("*/"), *hour, *days) {
        return format!("every {n} minutes");
    }
    if let ("0", Some(n), "*") = (*minute, hour.strip_prefix("*/"), *days) {
        return format!("every {n} hours");
    }
    if (*minute, *hour, *days) == ("0", "*", "*") {
        return "every hour".into();
    }
    let (Ok(m), Ok(h)) = (minute.parse::<u32>(), hour.parse::<u32>()) else {
        return cron.into();
    };
    let when = match *days {
        "*" => "every day".to_owned(),
        "1-5" => "weekdays".into(),
        "0,6" => "weekends".into(),
        list => {
            let names: Option<Vec<&str>> = list
                .split(',')
                .map(|d| Some(DAY_NAMES[d.parse::<usize>().ok()? % 7]))
                .collect();
            match names {
                Some(names) => format!("every {}", names.join(", ")),
                None => return cron.into(),
            }
        }
    };
    format!("{when} at {h}:{m:02}")
}

/// Days since 1970-01-01 from a date, and back (proleptic Gregorian).
fn day_number(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((i64::from(m) + 9) % 12) + 2) / 5 + i64::from(d) - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}
fn civil(day: i64) -> (i64, u32, u32) {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (
        yoe + era * 400 + i64::from(m <= 2),
        m,
        (doy - (153 * mp + 2) / 5 + 1) as u32,
    )
}
fn weekday(day: i64) -> u32 {
    (day + 4).rem_euclid(7) as u32
}

/// SQLite already carries the system's time-zone rules, summer time included.
fn clock<T: rusqlite::types::FromSql>(sql: &str, value: impl rusqlite::ToSql) -> Option<T> {
    thread_local! {
        static DB: Option<rusqlite::Connection> = rusqlite::Connection::open_in_memory().ok();
    }
    DB.with(|db| {
        db.as_ref()?
            .prepare_cached(sql)
            .ok()?
            .query_row([value], |r| r.get(0))
            .ok()
    })
}
/// Local wall-clock text of a moment, "2026-12-22 09:00".
pub fn local(at: i64) -> String {
    clock(
        "SELECT strftime('%Y-%m-%d %H:%M', ?1, 'unixepoch', 'localtime')",
        at,
    )
    .unwrap_or_default()
}
fn moment(day: i64, h: u32, m: u32) -> Option<i64> {
    let (y, mo, d) = civil(day);
    clock(
        "SELECT CAST(strftime('%s', ?1, 'utc') AS INTEGER)",
        format!("{y:04}-{mo:02}-{d:02} {h:02}:{m:02}:00"),
    )
}
/// "today 9:00", "tomorrow 9:00", "Fri 9:00" or a date.
pub fn soon(at: i64) -> String {
    let (then, today) = (local(at), local(now()));
    let day = |t: &str| -> Option<i64> {
        Some(day_number(
            t.get(..4)?.parse().ok()?,
            t.get(5..7)?.parse().ok()?,
            t.get(8..10)?.parse().ok()?,
        ))
    };
    let (Some(a), Some(b), Some(time)) = (day(&then), day(&today), then.get(11..)) else {
        return then;
    };
    match a - b {
        0 => format!("today {time}"),
        1 => format!("tomorrow {time}"),
        -1 => format!("yesterday {time}"),
        2..=6 => format!("{} {time}", &DAY_NAMES[weekday(a) as usize][..3]),
        _ => then,
    }
}

/// The first matching local minute after `after`; `None` for a date that never comes.
pub fn next_after(cron: &Cron, after: i64) -> Option<i64> {
    let from = local(after);
    let part = |r: std::ops::Range<usize>| from.get(r)?.parse::<u32>().ok();
    let first = day_number(i64::from(part(0..4)?), part(5..7)?, part(8..10)?);
    let start = (part(11..13)?, part(14..16)?);
    // Eight years hold every 29 February.
    for day in first..first + 366 * 8 {
        if !cron.on(day) {
            continue;
        }
        for &h in &cron.hours {
            for &m in &cron.minutes {
                if day == first && (h, m) < start {
                    continue;
                }
                // The clock may jump over this minute or repeat it.
                if let Some(at) = moment(day, h, m).filter(|at| *at > after) {
                    return Some(at);
                }
            }
        }
    }
    None
}

// ---- Saved schedules -------------------------------------------------------

fn lock(root: &Path) -> Result<std::fs::File> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("schedules.lock"))?;
    file.lock_exclusive()?;
    Ok(file)
}
pub fn load(root: &Path) -> Result<Vec<Schedule>> {
    match std::fs::read(root.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .with_context(|| format!("{} is damaged; Alt left it as it is", FILE)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e.into()),
    }
}
/// Change the saved schedules while no other Alt can.
pub fn update<T>(root: &Path, change: impl FnOnce(&mut Vec<Schedule>) -> Result<T>) -> Result<T> {
    crate::config::private_dir(root)?;
    let _lock = lock(root)?;
    let mut all = load(root)?;
    let before = all.clone();
    let out = change(&mut all)?;
    if all != before {
        crate::config::atomic_write(&root.join(FILE), &serde_json::to_vec_pretty(&all)?)?;
    }
    Ok(out)
}
pub fn find<'a>(all: &'a mut [Schedule], name: &str) -> Result<&'a mut Schedule> {
    let at = all
        .iter()
        .position(|s| s.id == name)
        .or_else(|| all.iter().position(|s| s.name.eq_ignore_ascii_case(name)))
        .with_context(|| format!("No schedule is called “{name}”"))?;
    Ok(&mut all[at])
}
pub fn add(root: &Path, schedule: Schedule) -> Result<Schedule> {
    schedule.validate()?;
    update(root, |all| {
        ensure!(all.len() < 200, "200 schedules are saved; remove one first");
        ensure!(
            !all.iter()
                .any(|s| s.name.eq_ignore_ascii_case(&schedule.name)),
            "A schedule called “{}” already exists",
            schedule.name
        );
        all.push(schedule.clone());
        Ok(schedule)
    })
}

pub fn set_enabled(root: &Path, name: &str, on: bool) -> Result<()> {
    update(root, |all| {
        let schedule = find(all, name)?;
        // Resuming starts from now; nothing missed while paused runs.
        schedule.handled = now();
        schedule.waiting = false;
        schedule.enabled = on;
        Ok(())
    })
}

// ---- Running ---------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub name: String,
    pub text: String,
    pub failed: bool,
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}
/// Close runs whose job ended, whoever started it.
fn settle(root: &Path, all: &mut [Schedule], notices: &mut Vec<Notice>) {
    for schedule in all {
        let Some(run) = schedule.runs.iter_mut().find(|r| r.state == "running") else {
            continue;
        };
        let Some(id) = run.job.clone() else {
            // Alt ended between saving the slot and starting its job.
            if now() - run.at > 60 {
                run.state = "failed".into();
                run.note = "Alt closed before it could start".into();
                run.unread = true;
            }
            continue;
        };
        let (state, note) = match jobs::record(root, &id) {
            Ok(r) if matches!(r.status.as_str(), "running" | "starting") => continue,
            Ok(r) => match r.status.as_str() {
                // A check's last line is its result.
                "completed" if matches!(schedule.task, Task::Check { .. }) => {
                    ("ok", last_line(root, &id).unwrap_or_default())
                }
                "completed" => ("ok", String::new()),
                "stopped" => ("stopped", String::new()),
                "timed out" => ("failed", "reached its time limit".into()),
                _ => (
                    "failed",
                    r.error
                        .or_else(|| last_line(root, &id))
                        .unwrap_or_else(|| "ended with an error".into()),
                ),
            },
            Err(_) => ("failed", "its job record is gone".into()),
        };
        run.state = state.into();
        run.note = crate::project::bounded(&crate::display_text(&note), 300);
        run.unread = state != "stopped" && !run.note.starts_with("0 new,");
        if let Ok(text) = jobs::output(root, &id) {
            let asked = matches!(schedule.task, Task::Ask { .. });
            run.session = text
                .lines()
                .filter(|_| asked)
                .find_map(|l| l.trim().strip_prefix("Session: "))
                .filter(|l| uuid::Uuid::parse_str(l.trim()).is_ok())
                .map(|l| l.trim().to_owned());
            run.said = said(&text, asked);
        }
        notices.push(Notice {
            name: schedule.name.clone(),
            text: match (state, note.is_empty()) {
                ("ok", true) => "finished".into(),
                ("ok", false) => format!("finished: {}", run.note),
                ("stopped", _) => "was stopped".into(),
                (_, true) => "failed".into(),
                _ => format!("failed: {}", run.note),
            },
            failed: state == "failed",
        });
    }
}
/// An answer is what follows the last tool; a command's news is at its end.
fn said(output: &str, asked: bool) -> String {
    let text = crate::display_text(output);
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with("Session: "))
        .collect();
    let kept = if asked {
        let after = lines
            .iter()
            .rposition(|l| l.trim_start().starts_with("[tool "))
            .map_or(0, |n| n + 1);
        &lines[after..]
    } else {
        &lines[lines.len().saturating_sub(8)..]
    };
    crate::project::bounded(&kept.join("\n"), 1200)
}
fn last_line(root: &Path, id: &str) -> Option<String> {
    let text = jobs::output(root, id).ok()?;
    let line = text.lines().rev().map(str::trim).find(|l| !l.is_empty())?;
    Some(line.trim_start_matches("Error: ").to_owned())
}

/// Reserve a run before its job starts, so a crash can never repeat it.
fn reserve(schedule: &mut Schedule) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    schedule.runs.push(Run {
        id: id.clone(),
        at: now(),
        state: "running".into(),
        note: String::new(),
        said: String::new(),
        job: None,
        session: None,
        unread: false,
    });
    let extra = schedule.runs.len().saturating_sub(KEEP_RUNS);
    schedule.runs.drain(..extra);
    id
}
async fn launch(root: &Path, schedule: Schedule, run: String) -> Result<String> {
    let command = match &schedule.task {
        Task::Command { command } => command.clone(),
        // The message stays out of the process list, which other users can read.
        Task::Ask { .. } => format!(
            "exec {} --data-dir {} schedule exec {}",
            quote(&crate::process::own_program()?.to_string_lossy()),
            quote(&root.to_string_lossy()),
            quote(&schedule.id)
        ),
        Task::Check { check } => format!(
            "exec {} --data-dir {} redteam run {}",
            quote(&crate::process::own_program()?.to_string_lossy()),
            quote(&root.to_string_lossy()),
            quote(check)
        ),
    };
    let started = jobs::start(
        root,
        jobs::Spec {
            name: crate::project::bounded(&format!("Schedule: {}", schedule.name), 110),
            command,
            cwd: schedule.project.clone(),
            keep: true,
            // The message has its own limit; this is the backstop.
            timeout_secs: schedule.timeout_secs
                + if matches!(schedule.task, Task::Ask { .. }) {
                    60
                } else {
                    0
                },
            rows: 40,
            cols: 120,
        },
    )
    .await;
    let root = root.to_owned();
    tokio::task::spawn_blocking(move || {
        update(&root, |all| {
            let schedule = find(all, &schedule.id)?;
            let entry = schedule
                .runs
                .iter_mut()
                .find(|r| r.id == run)
                .context("The run is gone")?;
            match started {
                Ok(job) => {
                    entry.job = Some(job.id.clone());
                    Ok(job.id)
                }
                Err(error) => {
                    entry.state = "failed".into();
                    entry.note = format!("{error:#}");
                    entry.unread = true;
                    Err(error)
                }
            }
        })
    })
    .await?
}

/// Start what is due and close what ended. Safe to call from several programs.
pub async fn tick(root: &Path) -> Result<Vec<Notice>> {
    if !root.join(FILE).exists() {
        return Ok(vec![]);
    }
    let data = root.to_owned();
    let (mut notices, due) = tokio::task::spawn_blocking(move || {
        update(&data, |all| {
            let mut notices = Vec::new();
            settle(&data, all, &mut notices);
            let now = now();
            // One at a time: two local models at once can exhaust the computer.
            let mut busy = all.iter().any(Schedule::running);
            let mut due = None;
            let mut order: Vec<usize> = (0..all.len()).collect();
            order.sort_by_key(|i| all[*i].next().unwrap_or(i64::MAX));
            for index in order {
                let schedule = &mut all[index];
                let Some(slot) = schedule.next().filter(|slot| *slot <= now) else {
                    continue;
                };
                if schedule.running() {
                    // Its last run is still going, so this slot has passed.
                    schedule.handled = now;
                    continue;
                }
                let late = now - slot;
                if late > 90 && !schedule.waiting {
                    let missed = if !schedule.catch_up {
                        Some("the computer or Alt was off")
                    } else if late > CATCH_UP_SECS {
                        Some("missed by more than a day")
                    } else {
                        None
                    };
                    if let Some(why) = missed {
                        schedule.handled = now;
                        let run = reserve(schedule);
                        if let Some(run) = schedule.runs.iter_mut().find(|r| r.id == run) {
                            run.state = "skipped".into();
                            run.note = why.into();
                        }
                        continue;
                    }
                }
                if busy {
                    schedule.waiting = true;
                    continue;
                }
                schedule.waiting = false;
                schedule.handled = now;
                let run = reserve(schedule);
                due = Some((schedule.clone(), run));
                busy = true;
            }
            Ok((notices, due))
        })
    })
    .await??;
    if let Some((schedule, run)) = due {
        let name = schedule.name.clone();
        notices.push(match launch(root, schedule, run).await {
            Ok(_) => Notice {
                name,
                text: "started".into(),
                failed: false,
            },
            Err(error) => Notice {
                name,
                text: format!("could not start: {error:#}"),
                failed: true,
            },
        });
    }
    Ok(notices)
}

/// Run one now, whatever its times say.
pub async fn run_now(root: &Path, name: &str) -> Result<String> {
    let (data, name) = (root.to_owned(), name.to_owned());
    let (schedule, run) = tokio::task::spawn_blocking(move || {
        update(&data, |all| {
            settle(&data, all, &mut vec![]);
            let schedule = find(all, &name)?;
            ensure!(!schedule.running(), "“{}” is running now", schedule.name);
            let run = reserve(schedule);
            Ok((schedule.clone(), run))
        })
    })
    .await??;
    launch(root, schedule, run).await
}

// ---- Background service ----------------------------------------------------

/// One service for each data folder, so that a second Alt never turns the first one's off.
fn unit_name(root: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(root.canonicalize()?.as_os_str().as_encoded_bytes());
    Ok(format!(
        "alt-schedules-{}.service",
        &format!("{digest:x}")[..8]
    ))
}
fn unit_path(name: &str) -> Result<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .context("Your home folder is unknown")?;
    Ok(base.join("systemd/user").join(name))
}
/// The identity of the background runner, if one is alive.
pub fn background(root: &Path) -> Option<jobs::Identity> {
    let saved: jobs::Identity =
        serde_json::from_slice(&std::fs::read(root.join("schedules.runner")).ok()?).ok()?;
    saved.alive().then_some(saved)
}
fn escape_unit(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$")
}
/// The systemd user unit. PATH is saved because agents need node, git and others.
pub fn unit(exe: &Path, root: &Path, path: &str) -> String {
    format!(
        "[Unit]\nDescription=Alt scheduled jobs\n\n[Service]\nExecStart=\"{}\" --data-dir \"{}\" schedule watch\nEnvironment=\"PATH={}\"\nRestart=on-failure\nRestartSec=30\n# Jobs are their own programs; restarting the runner must not end them.\nKillMode=process\n\n[Install]\nWantedBy=default.target\n",
        escape_unit(&exe.to_string_lossy()),
        escape_unit(&root.to_string_lossy()),
        // Unlike ExecStart, Environment does not expand `$`.
        escape_unit(path).replace("$$", "$"),
    )
}
/// The line for computers without systemd.
pub fn crontab_line(root: &Path) -> Result<String> {
    Ok(format!(
        "* * * * * PATH={} {} --data-dir {} schedule tick",
        quote(&std::env::var("PATH").unwrap_or_default()).replace('%', "\\%"),
        quote(&crate::process::own_program()?.to_string_lossy()).replace('%', "\\%"),
        quote(&root.to_string_lossy()).replace('%', "\\%")
    ))
}
async fn systemctl(args: &[&str]) -> Result<()> {
    let out = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        tokio::process::Command::new("systemctl")
            .arg("--user")
            .args(args)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("systemctl did not answer")??;
    ensure!(
        out.status.success(),
        "{}",
        crate::display_text(String::from_utf8_lossy(&out.stderr).trim())
    );
    Ok(())
}
/// Keep schedules running with Alt closed, through the user's own service manager.
pub async fn set_background(root: &Path, on: bool) -> Result<String> {
    let name = unit_name(root)?;
    let path = unit_path(&name)?;
    if !on {
        if !path.exists() {
            return Ok("Schedules already run only while Alt is open.".into());
        }
        systemctl(&["disable", "--now", &name]).await?;
        std::fs::remove_file(&path)?;
        let _ = systemctl(&["daemon-reload"]).await;
        return Ok("Schedules now run only while Alt is open.".into());
    }
    let without = |e: anyhow::Error| {
        anyhow::anyhow!(
            "Your service manager is not available ({e:#}). Add this line with `crontab -e` instead:\n{}",
            crontab_line(root).unwrap_or_default()
        )
    };
    systemctl(&["show-environment"]).await.map_err(without)?;
    std::fs::create_dir_all(path.parent().context("No service folder")?)?;
    let text = unit(
        &crate::process::own_program()?,
        &root.canonicalize()?,
        &std::env::var("PATH").unwrap_or_default(),
    );
    crate::config::atomic_write(&path, text.as_bytes())?;
    systemctl(&["daemon-reload"]).await?;
    systemctl(&["enable", &name]).await?;
    systemctl(&["restart", &name]).await?;
    let mut said = "Schedules now run with Alt closed too, while you are logged in. To include logged-out times, run: loginctl enable-linger".to_owned();
    let unseen = shell_only_keys(root);
    if !unseen.is_empty() {
        said.push_str(&format!(
            "\n\nThe service cannot see keys that are only set in your shell. Save {} in Alt: Sources, choose the source, Paste its API key.",
            unseen.join(", ")
        ));
    }
    Ok(said)
}
/// Keys that schedules need and that only this shell has.
fn shell_only_keys(root: &Path) -> Vec<String> {
    let config = crate::config::Config::load(root).unwrap_or_default();
    load(root)
        .unwrap_or_default()
        .iter()
        .filter(|s| s.enabled)
        .filter_map(|s| match &s.task {
            Task::Ask { source, .. } => config.profiles.get(source)?.api_key_env.clone(),
            _ => None,
        })
        .filter(|key| {
            crate::keys::place(root, key) == crate::keys::Place::Environment
                && !crate::keys::saved(root, key)
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}
/// The background runner itself.
pub async fn watch(root: &Path) -> Result<()> {
    crate::config::private_dir(root)?;
    ensure!(
        background(root).is_none(),
        "The background runner is already on"
    );
    let me = jobs::Identity::read(std::process::id()).context("This system has no /proc")?;
    let mark = root.join("schedules.runner");
    crate::config::atomic_write(&mark, &serde_json::to_vec(&me)?)?;
    let shutdown = crate::process::shutdown_signal();
    tokio::pin!(shutdown);
    loop {
        match tick(root).await {
            Ok(notices) => {
                for n in notices {
                    println!("{}: {}", n.name, n.text);
                }
            }
            Err(error) => eprintln!("{error:#}"),
        }
        tokio::select! {
            _ = &mut shutdown => break,
            _ = tokio::time::sleep(std::time::Duration::from_secs(15)) => {}
        }
    }
    let _ = std::fs::remove_file(mark);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_words_and_cron_fields_are_understood() {
        for (text, cron, words) in [
            ("every day at 9:00", "0 9 * * *", "every day at 9:00"),
            ("Weekdays at 8:30", "30 8 * * 1-5", "weekdays at 8:30"),
            ("monday at 10", "0 10 * * 1", "every Monday at 10:00"),
            (
                "every mon,thu at 6pm",
                "0 18 * * 1,4",
                "every Monday, Thursday at 18:00",
            ),
            ("daily 12am", "0 0 * * *", "every day at 0:00"),
            ("Weekdays at 9 PM", "0 21 * * 1-5", "weekdays at 21:00"),
            (
                "tuesdays,thursdays at 7",
                "0 7 * * 2,4",
                "every Tuesday, Thursday at 7:00",
            ),
            ("every 15 minutes", "*/15 * * * *", "every 15 minutes"),
            ("every 2 hours", "0 */2 * * *", "every 2 hours"),
            ("hourly", "0 * * * *", "every hour"),
            ("5 4 1 jan *", "5 4 1 jan *", "5 4 1 jan *"),
        ] {
            assert_eq!(parse_when(text).unwrap(), cron, "{text}");
            assert_eq!(describe(cron), words);
        }
        for bad in [
            "",
            "sometimes",
            "every 7 minutes",
            "day at 25:00",
            "monday",
            "0 9 * *",
            "61 * * * *",
            "* * 5-2 * *",
            "*/0 * * * *",
            "every ü at 9",
            "monthly at 9",
        ] {
            assert!(parse_when(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn dates_convert_both_ways_and_days_combine_like_cron() {
        for day in [-719_000, -1, 0, 59, 11_016, 20_809, 60_000] {
            let (y, m, d) = civil(day);
            assert_eq!(day_number(y, m, d), day);
        }
        assert_eq!((civil(0), weekday(0)), ((1970, 1, 1), 4));
        // 2026-12-22 is a Tuesday.
        let day = day_number(2026, 12, 22);
        assert_eq!(weekday(day), 2);
        assert!(Cron::parse("0 0 22 * *").unwrap().on(day));
        assert!(!Cron::parse("0 0 22 * 5-6").unwrap().on(day + 1));
        // Both limited: either one is enough.
        assert!(Cron::parse("0 0 1 * 2").unwrap().on(day));
        assert!(Cron::parse("0 0 * * 7").unwrap().on(day - 2));
    }

    #[test]
    fn the_next_time_is_after_now_and_impossible_dates_never_come() {
        let start = moment(day_number(2026, 12, 22), 9, 0).unwrap();
        let next = |cron: &str, after| next_after(&Cron::parse(cron).unwrap(), after);
        assert_eq!(local(next("0 9 * * *", start).unwrap()), "2026-12-23 09:00");
        assert_eq!(
            local(next("0 9 * * *", start - 1).unwrap()),
            "2026-12-22 09:00"
        );
        assert_eq!(
            local(next("*/15 * * * *", start).unwrap()),
            "2026-12-22 09:15"
        );
        assert_eq!(
            local(next("0 0 29 2 *", start).unwrap()),
            "2028-02-29 00:00"
        );
        assert_eq!(next("0 0 31 2 *", start), None);
    }

    fn fixture(root: &Path, command: &str) -> Schedule {
        let mut s = Schedule::new(
            "Nightly",
            "every 15 minutes",
            Task::Command {
                command: command.into(),
            },
            root,
        )
        .unwrap();
        s.timeout_secs = 60;
        s
    }

    #[tokio::test]
    async fn late_slots_are_skipped_or_wait_and_never_repeat() {
        let data = tempfile::tempdir().unwrap();
        let mut off = fixture(data.path(), "true");
        off.catch_up = false;
        off.handled = now() - 4000;
        add(data.path(), off).unwrap();
        let mut old = fixture(data.path(), "true");
        old.name = "Old".into();
        old.id = uuid::Uuid::new_v4().to_string();
        old.handled = now() - 3 * 24 * 3600;
        add(data.path(), old).unwrap();
        assert!(
            add(data.path(), fixture(data.path(), "true")).is_err(),
            "names are unique"
        );
        tick(data.path()).await.unwrap();
        tick(data.path()).await.unwrap();
        for s in load(data.path()).unwrap() {
            assert_eq!(s.runs.len(), 1, "{}", s.name);
            assert_eq!(s.runs[0].state, "skipped");
            assert!(s.next().unwrap() > now());
        }
    }

    #[test]
    fn a_run_that_never_got_a_job_is_closed() {
        let data = tempfile::tempdir().unwrap();
        let mut s = fixture(data.path(), "true");
        reserve(&mut s);
        s.runs[0].at -= 120;
        assert!(s.running());
        settle(data.path(), std::slice::from_mut(&mut s), &mut vec![]);
        assert_eq!((s.runs[0].state.as_str(), s.unread()), ("failed", 1));
        for _ in 0..KEEP_RUNS + 5 {
            reserve(&mut s);
        }
        assert_eq!(s.runs.len(), KEEP_RUNS);
    }

    #[test]
    fn the_service_quotes_odd_paths() {
        let text = unit(
            Path::new("/opt/my alt/100%"),
            Path::new("/d/a\"b"),
            "/bin:/x$y",
        );
        assert!(
            text.contains(
                "ExecStart=\"/opt/my alt/100%%\" --data-dir \"/d/a\\\"b\" schedule watch"
            )
        );
        assert!(text.contains("Environment=\"PATH=/bin:/x$y\""));
        assert!(text.contains("KillMode=process"));
    }

    #[test]
    fn a_run_shows_its_answer_or_the_end_of_its_output() {
        let answer = "Session: x\nLet me look.\n[tool a: Read]\n\n[tool a: done]\n## Fine\n\nNothing to fix.\n";
        assert_eq!(said(answer, true), "## Fine\nNothing to fix.");
        let log: String = (0..20).map(|n| format!("line {n}\n")).collect();
        assert!(said(&log, false).starts_with("line 12\n"));
        assert!(said(&log, false).ends_with("line 19"));
    }

    #[test]
    fn a_damaged_file_is_reported_and_kept() {
        let data = tempfile::tempdir().unwrap();
        std::fs::write(data.path().join(FILE), b"{").unwrap();
        assert!(update(data.path(), |_| Ok(())).is_err());
        assert_eq!(std::fs::read(data.path().join(FILE)).unwrap(), b"{");
    }
}
