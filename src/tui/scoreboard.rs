//! The Contest page. A child of `view`, so it shares that module's palette.
use super::board::{chips, fit, tabs};
use super::ops::{heading, list, wrapped};
use super::*;
use crate::{
    contest::{Entry, Record, State},
    tui::{
        contest::{CHOICES, Live, choice_action, clock, files},
        markdown,
    },
};
use serde_json::{Value, json};
use unicode_width::UnicodeWidthStr;

const EXAMPLES: [&str; 3] = [
    "Fix the failing test, and say what was wrong.",
    "Add a small feature I describe, with its test.",
    "Make the slowest part of this project faster, and show the numbers.",
];

fn act(name: &str, state: Value) -> Hit {
    Hit::Manage(name.into(), state)
}
fn spinner() -> String {
    let th = theme::cur();
    th.spinner[motion::spin(th.spinner.len())].into()
}

/// The keys that do something now.
pub(super) fn keys(app: &App) -> &'static str {
    let arena = &app.contest;
    match arena.shown() {
        _ if arena.running() && !arena.asks.is_empty() => {
            "A Allow   N No   L Allow the rest   PgDn Read on   Esc Stop all"
        }
        _ if arena.running() => "↑↓ Select   PgUp/PgDn Scroll   X Stop this one   Esc Stop all",
        None => "Enter Start   F2 Sources   ↑↓ Checks, time, access   Alt+Enter New line",
        Some(r) if r.closed => "↑↓ Select   PgDn Scroll   P Copy   Del Remove   Esc Back",
        Some(_) if arena.elsewhere() => "↑↓ Select   Another Alt runs this contest",
        Some(r) if r.kept.as_ref().is_some_and(|k| !k.undone) => {
            "↑↓ Select   Enter Changes   U Undo   G Go on with it   C Close"
        }
        Some(_) => "↑↓ Select   Enter Changes   K Keep   P Copy   C Close   PgDn Scroll",
    }
}

pub(super) fn contest(frame: &mut Frame, app: &mut App, area: Rect) {
    match app.contest.shown().cloned() {
        Some(record) => board(frame, app, area, &record),
        None if app.contest.running() => {
            heading(frame, area, "CONTEST", "Getting ready");
            let what = app.contest.busy.unwrap_or("Starting");
            let row = line(format!("{} {what}…", spinner()), ACCENT());
            let rect = Rect::new(area.x, area.y + 2, area.width, 1);
            frame.render_widget(Paragraph::new(row), rect);
            let stop = vec![("Stop".into(), act("contest-stop-all", json!({})))];
            let last = Rect::new(area.x, area.bottom() - 1, area.width, 1);
            chips(frame, app, last, stop);
        }
        None => setup(frame, app, area),
    }
}

fn setup(frame: &mut Frame, app: &mut App, area: Rect) {
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(match area.height {
            18.. => 5,
            11.. => 4,
            _ => 3,
        }),
        Constraint::Length(CHOICES.len() as u16),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .split(area);
    heading(
        frame,
        rows[0],
        "CONTEST",
        "The same job for several sources, each in its own copy.",
    );
    let names: Vec<String> = app.config.profiles.keys().cloned().collect();
    // Ticked ones first, so what will start is on screen even in a long row.
    let (mut order, rest): (Vec<_>, Vec<_>) = names
        .into_iter()
        .partition(|name| app.contest.picked.contains(name));
    order.extend(rest);
    let picks = order
        .into_iter()
        .map(|name| {
            let on = app.contest.picked.contains(&name);
            (
                format!("{} {}", if on { "☑" } else { "☐" }, fit(&name, 20)),
                on,
                act("contest-toggle", json!({"name":name})),
            )
        })
        .collect();
    tabs(frame, app, rows[1], picks);

    let focus = if app.nav_focus {
        usize::MAX
    } else {
        app.contest.focus
    };
    frame.render_widget(
        block(" What should they all do? · Enter starts ", focus == 0),
        rows[2],
    );
    editor(
        frame,
        inset(rows[2], 1, 1),
        &app.contest_editor,
        true,
        focus == 0 && app.dialog.is_none(),
    );
    app.hits.push((rows[2], act("contest-focus", json!({}))));

    let width = area.width as usize;
    let choices = CHOICES
        .iter()
        .enumerate()
        .map(|(at, name)| {
            let on = focus == at + 1;
            let (value, wanting) = app.contest_choice(at);
            let mut row = Line::from(vec![
                Span::styled(
                    format!(" {} ", if on { theme::cur().pointer } else { ' ' }),
                    style(ACCENT()),
                ),
                Span::styled(
                    format!("{name:<9}"),
                    style(if on { ACCENT() } else { TEXT() }).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    fit(&value, width.saturating_sub(16)),
                    style(if wanting { WARN() } else { TEXT() }),
                ),
                Span::styled(" ›", style(ACCENT())),
            ]);
            if on {
                row = row.style(Style::default().bg(SELECT()));
            }
            (row, Some(act(choice_action(at), json!({}))))
        })
        .collect();
    list(frame, app, rows[3], choices);

    let mut below: Vec<(Line<'static>, Option<Hit>)> = Vec::new();
    if let Some(problem) = &app.contest.problem {
        below.extend(
            wrapped(problem, width, 3, BAD())
                .into_iter()
                .map(|l| (l, None)),
        );
    }
    let about = "Your project stays as it is until you keep a result, and that can be undone. Each source counts against its own plan or key.";
    let room = rows[4].height as usize;
    if room >= 3 {
        below.push((Line::default(), None));
        below.extend(
            wrapped(about, width.min(100), 3, MUTED())
                .into_iter()
                .map(|l| (l, None)),
        );
    }
    let past = &app.contest.past;
    if !past.is_empty() {
        if room > below.len() + 2 {
            below.push((Line::default(), None));
        }
        below.push((line("Earlier contests", ACCENT()), None));
        for (at, record) in past.iter().enumerate() {
            let on = focus == CHOICES.len() + 1 + at;
            let who = match (&record.kept, record.winner()) {
                (Some(k), _) if !k.undone => {
                    format!("kept {}", record.entries[k.entry].source)
                }
                (_, Some((best, _))) => format!("{} did best", record.entries[best].source),
                _ => "nothing kept".into(),
            };
            let when = crate::schedule::soon(record.started as i64);
            let goal = crate::workflow::one_line(&crate::display_text(&record.goal));
            let text = format!(
                " {} {when} · {who} · {goal}",
                if on { theme::cur().pointer } else { ' ' }
            );
            let mut row = line(fit(&text, width), if on { ACCENT() } else { TEXT() });
            if on {
                row = row.style(style(ACCENT()).bg(SELECT()));
            }
            below.push((row, Some(act("contest-past", json!({"index":at})))));
        }
    } else if room >= below.len() + EXAMPLES.len() + 2 && app.contest_editor.text.is_empty() {
        below.push((Line::default(), None));
        below.push((
            line("Examples · click one to start with it", ACCENT()),
            None,
        ));
        for text in EXAMPLES {
            below.push((
                line(fit(&format!("• {text}"), width), TEXT()),
                Some(act("contest-example", json!({"text":text}))),
            ));
        }
    }
    // Everything the keyboard can reach stays on screen.
    let skip = below
        .iter()
        .position(|(row, _)| row.style.bg == Some(SELECT()))
        .map_or(0, |at| (at + 1).saturating_sub(room));
    list(frame, app, rows[4], below.into_iter().skip(skip).collect());
    chips(
        frame,
        app,
        rows[5],
        vec![
            ("Start".into(), act("contest-start", json!({}))),
            ("Choose sources".into(), act("contest-pick", json!({}))),
            ("Add sources".into(), Hit::Nav(Page::Connections)),
        ],
    );
}

/// What an entry is at, in a few words.
fn standing(app: &App, record: &Record, at: usize) -> (String, Color) {
    let entry = &record.entries[at];
    let live = app.contest.live.get(at).filter(|_| app.contest.running());
    if app.contest.asks.iter().any(|a| a.entry == at) {
        return ("asks you".into(), WARN());
    }
    match &entry.state {
        State::Waiting => ("getting its copy".into(), MUTED()),
        State::Connecting => ("connecting".into(), WARN()),
        State::Working => (
            live.map(|l| l.doing.clone())
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| "working".into()),
            TEXT(),
        ),
        State::Checking => ("your checks run".into(), ACCENT()),
        State::Stopped => ("stopped".into(), MUTED()),
        State::Failed(_) => ("dropped out".into(), BAD()),
        State::Done if entry.turn.files.is_empty() => (entry.nothing().into(), WARN()),
        State::Done if entry.checks.is_empty() => ("done, not checked".into(), TEXT()),
        State::Done => {
            let (passed, all) = (entry.passed(), entry.checks.len());
            let good = passed == all && entry.touched.is_empty();
            (
                format!(
                    "passed {passed} of {all}{}",
                    if entry.touched.is_empty() { "" } else { " !" }
                ),
                match () {
                    _ if good => GOOD(),
                    _ if passed == all => WARN(),
                    _ => BAD(),
                },
            )
        }
    }
}

fn money(entry: &Entry) -> String {
    match &entry.cost {
        Some((amount, currency)) if currency == "USD" => format!("${amount:.2}"),
        Some((amount, currency)) => format!("{amount:.2} {currency}"),
        None => "–".into(),
    }
}

fn score(app: &App, record: &Record, at: usize, width: usize) -> Line<'static> {
    let entry = &record.entries[at];
    let on = at == app.contest.selected && !app.nav_focus;
    let kept = record
        .kept
        .as_ref()
        .is_some_and(|k| k.entry == at && !k.undone);
    let best = record.winner().is_some_and(|w| w.0 == at);
    let (text, color) = standing(app, record, at);
    let glyph = match &entry.state {
        _ if kept => ("✓".to_owned(), GOOD()),
        _ if best => ("★".into(), GOOD()),
        State::Waiting => ("○".into(), MUTED()),
        s if !s.over() => (spinner(), color),
        State::Failed(_) => ("✕".into(), BAD()),
        State::Stopped => ("–".into(), MUTED()),
        _ => ("◆".into(), color),
    };
    let live = app.contest.live.get(at).map_or(0, Live::seconds);
    let seconds = if entry.state.over() || !app.contest.running() {
        entry.seconds
    } else {
        entry.seconds.max(live)
    };
    let time = match seconds {
        0 if !entry.state.over() => "–".into(),
        s => clock(s),
    };
    let count = match entry.turn.files.len() {
        0 => "–".into(),
        n => files(n),
    };
    let mut facts = format!("{time:>8} {:>8}", money(entry));
    let mut name = 14;
    // In a small window the panel below names the files.
    if width >= 70 {
        facts.push_str(&format!(" {count:>9}"));
        name = (width / 3).min(26);
    }
    let room = width.saturating_sub(5 + name + facts.width() + 1);
    let pad = |text: &str, room: usize| {
        let text = fit(text, room);
        format!("{text}{}", " ".repeat(room.saturating_sub(text.width())))
    };
    let mut row = Line::from(vec![
        Span::styled(
            format!(" {} ", if on { theme::cur().pointer } else { ' ' }),
            style(ACCENT()),
        ),
        Span::styled(format!("{} ", glyph.0), style(glyph.1)),
        Span::styled(
            pad(&entry.source, name),
            style(if on { ACCENT() } else { TEXT() }).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!(" {}", pad(&text, room)), style(color)),
        Span::styled(facts, style(MUTED())),
    ]);
    if on {
        row = row.style(Style::default().bg(SELECT()));
    }
    row
}

fn folded(lines: Vec<Line<'static>>, width: usize) -> impl Iterator<Item = Line<'static>> {
    lines.into_iter().flat_map(move |line| {
        let look = line.style;
        fold(&line.to_string(), width)
            .into_iter()
            .map(move |row| Line::styled(row, look))
    })
}

/// What a source asks, whole: nothing is cut that the answer would allow.
fn question(params: &Value, outside: bool, width: usize) -> Vec<Line<'static>> {
    let tool = &params["toolCall"];
    let mut rows = Vec::new();
    if outside {
        rows.extend(wrapped(
            "This names your project itself, not the copy. Allow it only if it may change the original.",
            width,
            4,
            BAD(),
        ));
    }
    let title = tool["title"].as_str().unwrap_or("It wants to use a tool");
    rows.extend(folded(vec![line(display_text(title), WARN())], width));
    let content = tool_content(&tool["content"]);
    let details = format!(
        "{}\n{}",
        content.trim_end(),
        tool_request(&tool["rawInput"])
    );
    rows.extend(folded(
        change_lines(details.trim_start_matches('\n')),
        width,
    ));
    rows
}

/// Everything known about one result, the answer last.
fn report(record: &Record, at: usize, width: usize) -> Vec<Line<'static>> {
    let entry = &record.entries[at];
    let mut rows = Vec::new();
    let mut say = |text: String, color: Color| rows.extend(folded(vec![line(text, color)], width));
    if let State::Failed(reason) = &entry.state {
        say(format!("✕ {reason}"), BAD());
    }
    for check in &entry.checks {
        let name = &check.name;
        match (check.passed, check.not_run) {
            (true, _) => say(format!("✓ {name} passed"), GOOD()),
            (_, true) => say(format!("– {name} could not run: {}", check.said), WARN()),
            _ => say(format!("✕ {name} failed: {}", check.said), BAD()),
        }
    }
    if !entry.touched.is_empty() {
        let names = entry.touched.join(", ");
        say(
            format!(
                "! It changed what it was checked by: {names}. Read that before you believe the checks."
            ),
            WARN(),
        );
    }
    if let Some(problem) = &entry.turn.problem {
        say(
            format!("! Alt could not record its changes: {problem}"),
            WARN(),
        );
    }
    let changed = &entry.turn.files;
    for file in changed.iter().take(30) {
        let counts = match file.kind.as_str() {
            "permissions" => "permissions".to_owned(),
            _ => format!("+{} −{}", file.added, file.removed),
        };
        let (glyph, color) = match file.kind.as_str() {
            "new" => ("+", GOOD()),
            "deleted" => ("−", BAD()),
            _ => ("~", ACCENT2()),
        };
        say(format!("{glyph} {} {counts}", file.path), color);
    }
    if changed.len() > 30 {
        say(format!("… and {}", files(changed.len() - 30)), MUTED());
    }
    if !entry.turn.unrestorable.is_empty() {
        let names = entry.turn.unrestorable.join(", ");
        say(
            format!("! Too large or not text, so Alt cannot bring it over: {names}"),
            WARN(),
        );
    }
    if !rows.is_empty() {
        rows.push(Line::default());
    }
    if entry.answer.is_empty() {
        rows.push(line("It gave no answer.", MUTED()));
    } else {
        rows.extend(answer(&entry.answer, width));
    }
    rows
}
fn answer(text: &str, width: usize) -> Vec<Line<'static>> {
    markdown::render(text, width, TEXT(), &theme::cur())
        .into_iter()
        .map(|row| row.line)
        .collect()
}

fn board(frame: &mut Frame, app: &mut App, area: Rect, record: &Record) {
    let width = area.width as usize;
    let mut said: Vec<(String, Color)> = Vec::new();
    let mut note = |text: &str, color: Color| said.push((text.to_owned(), color));
    if app.contest.elsewhere() {
        note(
            "Another Alt runs this contest. You can keep a result here once it is done.",
            WARN(),
        );
    }
    if let Some((best, why)) = record.winner() {
        let name = &record.entries[best].source;
        note(&format!("★ {name}: {}.", why.trim_end_matches('.')), GOOD());
    }
    if let Some(problem) = record.note() {
        note(&problem, BAD());
    }
    if let Some(caution) = record.caution() {
        note(&caution, WARN());
    }
    if record.finished && !record.unread.is_empty() {
        let names = record.unread.join(", ");
        note(
            &format!("The copies were made without what Alt could not read: {names}"),
            WARN(),
        );
    }
    let entries = record.entries.len() as u16;
    let mut notes: Vec<Line<'static>> = said
        .iter()
        .flat_map(|(text, color)| wrapped(text, width, 8, *color))
        .collect();
    if let Some(what) = app.contest.busy {
        notes = wrapped(&format!("{} {what}…", spinner()), width, 1, ACCENT());
        said.clear();
    } else if notes.len() as u16 > area.height.saturating_sub(entries + 2 + 6) {
        // Nothing is cut: in a small window they are read in the panel.
        notes.clear();
    } else {
        said.clear();
    }
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(entries),
        Constraint::Length(notes.len() as u16),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .split(area);
    let goal = crate::workflow::one_line(&display_text(&record.goal));
    let here = app.preferences.project.canonicalize().ok();
    let goal = match record.project.file_name() {
        Some(name) if here.as_ref() != Some(&record.project) => {
            format!("{} · {goal}", name.to_string_lossy())
        }
        _ => goal,
    };
    heading(frame, rows[0], "CONTEST", &goal);
    let order: Vec<usize> = if record.finished {
        record.ranking()
    } else {
        (0..record.entries.len()).collect()
    };
    let scores = order
        .into_iter()
        .map(|at| {
            (
                score(app, record, at, width),
                Some(act("contest-select", json!({"index":at}))),
            )
        })
        .collect();
    list(frame, app, rows[1], scores);
    list(
        frame,
        app,
        rows[2],
        notes.into_iter().map(|l| (l, None)).collect(),
    );
    panel(frame, app, rows[3], record, said);
    let actions = actions(app, record);
    chips(frame, app, rows[4], actions);
}

/// The question that waits, else what the chosen source says or did.
fn panel(
    frame: &mut Frame,
    app: &mut App,
    area: Rect,
    record: &Record,
    notes: Vec<(String, Color)>,
) {
    let ask = app.contest.asks.first().cloned();
    let at = app.contest.selected.min(record.entries.len() - 1);
    let entry = &record.entries[at];
    let running = app.contest.running() && !entry.state.over();
    let (title, color) = match &ask {
        Some(ask) => {
            let more = match app.contest.asks.len() {
                1 => String::new(),
                n => format!("· {} more after it ", n - 1),
            };
            let who = &record.entries[ask.entry].source;
            (format!(" {} asks you {more}", fit(who, 30)), WARN())
        }
        None => (format!(" {} ", fit(&entry.source, 40)), BORDER()),
    };
    frame.render_widget(block(title, ask.is_some()).border_style(style(color)), area);
    let inner = inset(area, 2, 1);
    let width = inner.width as usize;
    if width == 0 || inner.height == 0 {
        return;
    }
    // Text only grows while a source works, so its length says whether it changed.
    let said = app.contest.live.get(at).map_or(0, |l| l.said.len());
    let key = match &ask {
        Some(ask) => format!("{}{}{}", record.id, ask.entry, ask.id),
        None if running => format!("{}{at}{said}", record.id),
        None => format!(
            "{}{at}{:?}{}{}",
            record.id,
            entry.state,
            entry.checks.len(),
            notes.len()
        ),
    };
    let id = identity(&key, inner.width);
    let laid = match &app.contest.laid {
        Some((known, laid)) if *known == id => laid.clone(),
        _ => {
            let rows = match &ask {
                Some(ask) => question(&ask.params, ask.outside, width),
                None if running && said == 0 => {
                    vec![line("Its answer appears here as it is written.", MUTED())]
                }
                None if running => answer(&app.contest.live[at].said, width),
                None => {
                    let mut rows: Vec<_> = notes
                        .iter()
                        .flat_map(|(text, color)| wrapped(text, width, 8, *color))
                        .collect();
                    if !rows.is_empty() {
                        rows.push(Line::default());
                    }
                    rows.extend(report(record, at, width));
                    rows
                }
            };
            std::rc::Rc::new(rows)
        }
    };
    app.contest.laid = Some((id, laid.clone()));
    let view = inner.height as usize;
    let last = laid.len().saturating_sub(view);
    let scroll = (app.contest.scroll as usize).min(last);
    app.contest.scroll = scroll as u16;
    // A running answer shows its end; scrolling up from there reads back.
    let first = if running && ask.is_none() {
        last - scroll
    } else {
        scroll
    };
    let shown: Vec<_> = laid.iter().skip(first).take(view).cloned().collect();
    frame.render_widget(Paragraph::new(shown), inner);
    let label = match () {
        _ if first < last && running && ask.is_none() => " later ↓ PgUp ",
        _ if first < last => " more ↓ PgDn ",
        _ => return,
    };
    let wide = label.width() as u16;
    if area.width > wide + 4 {
        frame.render_widget(
            Paragraph::new(label).style(Style::default().bg(SELECT()).fg(ACCENT())),
            Rect::new(area.right() - wide - 2, area.bottom() - 1, wide, 1),
        );
    }
}

fn actions(app: &App, record: &Record) -> Vec<(String, Hit)> {
    let arena = &app.contest;
    let one = |label: &str, name: &str| (label.to_owned(), act(name, json!({})));
    if let (Some(yes), Some(no)) = (app.contest_asked(true), app.contest_asked(false)) {
        return vec![
            ("Allow once".into(), act("contest-answer", yes)),
            ("No".into(), act("contest-answer", no)),
            one("Allow the rest…", "contest-allow-all"),
            one("Stop all", "contest-stop-all"),
        ];
    }
    let Some(entry) = record.entries.get(arena.selected) else {
        return Vec::new();
    };
    let name = fit(&entry.source, 18);
    if arena.running() {
        let mut found = Vec::new();
        if !entry.state.over() {
            found.push((
                format!("Stop {name}"),
                act("contest-stop", json!({"index":arena.selected})),
            ));
        }
        found.push(one("Stop all", "contest-stop-all"));
        return found;
    }
    if record.closed {
        return vec![
            one("Back", "contest-back"),
            one("Copy the answer", "contest-copy"),
            one("Remove from the list", "contest-forget"),
        ];
    }
    if arena.elsewhere() || arena.busy.is_some() {
        return Vec::new();
    }
    let mut found = Vec::new();
    match &record.kept {
        Some(kept) if !kept.undone => {
            let who = fit(&record.entries[kept.entry].source, 14);
            found.push(one("Undo", "contest-undo"));
            found.push(one(&format!("Go on with {who}"), "contest-continue"));
        }
        kept => {
            if !entry.turn.files.is_empty() {
                found.push((
                    format!("Keep {name}"),
                    act("contest-keep", json!({"index":arena.selected})),
                ));
            }
            if kept.is_some() {
                found.push(one("Redo", "contest-redo"));
            }
        }
    }
    if !entry.turn.files.is_empty() {
        found.push(one("See changes", "contest-changes"));
    }
    found.push(one("Close…", "contest-close"));
    found
}
