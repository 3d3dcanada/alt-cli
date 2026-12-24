//! Views for Schedules and Red team. A child of `view`, so it shares that module's palette.
use super::board::{chips, fit};
use super::*;
use crate::{
    redteam::{Finding, Severity, State},
    schedule::{self, Schedule},
    tui::{
        redteam::{SHELVES, STARTS},
        schedules::EXAMPLES,
    },
};
use serde_json::{Value, json};
use unicode_width::UnicodeWidthStr;

fn act(name: &str, state: Value) -> Hit {
    Hit::Manage(name.into(), state)
}
/// Rows of text where some can be clicked; returns the rows used.
pub(super) fn list(
    frame: &mut Frame,
    app: &mut App,
    area: Rect,
    rows: Vec<(Line<'static>, Option<Hit>)>,
) {
    for (i, (text, hit)) in rows.into_iter().take(area.height as usize).enumerate() {
        let rect = Rect::new(area.x, area.y + i as u16, area.width, 1);
        frame.render_widget(Paragraph::new(text), rect);
        if let Some(hit) = hit {
            app.hits.push((rect, hit));
        }
    }
}
pub(super) fn heading(frame: &mut Frame, area: Rect, name: &str, about: &str) {
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                format!("{name} "),
                style(ACCENT()).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                fit(about, (area.width as usize).saturating_sub(name.len() + 1)),
                style(MUTED()),
            ),
        ])),
        Rect::new(area.x, area.y, area.width, 1),
    );
}
/// Wrapped text as single lines, so rows below it keep their place.
pub(super) fn wrapped(text: &str, width: usize, max: usize, color: Color) -> Vec<Line<'static>> {
    textwrap_lines(text, width.max(8), max)
        .into_iter()
        .map(|l| line(l, color))
        .collect()
}

fn light(s: &Schedule) -> (&'static str, Color) {
    if s.running() {
        let th = theme::cur();
        return (
            th.spinner[crate::tui::motion::spin(th.spinner.len())],
            ACCENT(),
        );
    }
    if !s.enabled {
        return ("◇", MUTED());
    }
    match s.runs.iter().rev().find(|r| r.state != "skipped") {
        Some(r) if r.state == "failed" => ("◆", BAD()),
        _ => ("◆", GOOD()),
    }
}

pub(super) fn schedules(frame: &mut Frame, app: &mut App, area: Rect) {
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(4),
        Constraint::Length(1),
    ])
    .split(area);
    heading(
        frame,
        rows[0],
        "SCHEDULES",
        "Messages and commands that run by themselves.",
    );
    let (text, color) = if app.schedules.background {
        ("◆ They also run with Alt closed · click to change", GOOD())
    } else {
        (
            "◇ They run only while Alt is open · click to keep them running",
            WARN(),
        )
    };
    list(
        frame,
        app,
        rows[1],
        vec![(
            line(fit(text, area.width as usize), color),
            Some(act("sched-background", json!({}))),
        )],
    );
    if app.schedules.all.is_empty() {
        let width = area.width as usize;
        let mut lines = vec![
            (
                line(
                    "Nothing is scheduled yet. Click one to start with it:",
                    TEXT(),
                ),
                None,
            ),
            (Line::default(), None),
        ];
        for (i, (name, when, _, text)) in EXAMPLES.iter().enumerate() {
            let hit = || Some(act("sched-example", json!({"index":i})));
            lines.push((
                Line::from(vec![
                    Span::styled("◇ ", style(BORDER_FOCUSED())),
                    Span::styled(
                        format!("{name} "),
                        style(ACCENT()).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(format!("· {when}"), style(MUTED())),
                ]),
                hit(),
            ));
            lines.push((line(fit(&format!("  {text}"), width), TEXT()), hit()));
            lines.push((Line::default(), None));
        }
        list(frame, app, rows[3], lines);
        chips(
            frame,
            app,
            rows[4],
            vec![("New schedule".into(), act("sched-new", json!({})))],
        );
        return;
    }
    let wide = area.width >= 86;
    let halves = if wide {
        Layout::horizontal([Constraint::Percentage(46), Constraint::Percentage(54)]).split(rows[3])
    } else {
        let list = (app.schedules.all.len() as u16 * 2)
            .min(rows[3].height.saturating_sub(6) / 2 * 2)
            .max(2);
        Layout::vertical([Constraint::Length(list), Constraint::Min(3)]).split(rows[3])
    };
    let left = halves[0];
    let width = left.width.saturating_sub(2) as usize;
    let shown = (left.height as usize / 2).max(1);
    let at = app.schedules.selected;
    let first = (at + 1).saturating_sub(shown);
    let all = app.schedules.all.clone();
    for (row, (i, s)) in all.iter().enumerate().skip(first).take(shown).enumerate() {
        let rect = Rect::new(
            left.x,
            left.y + row as u16 * 2,
            left.width.saturating_sub(1),
            2,
        );
        let (glyph, color) = light(s);
        let when = if s.running() {
            "running now".into()
        } else {
            match s.next() {
                Some(at) if s.waiting => format!("waiting since {}", schedule::soon(at)),
                Some(at) => schedule::soon(at),
                None if s.enabled => "never".into(),
                None => "paused".into(),
            }
        };
        let news = match s.unread() {
            0 => String::new(),
            n => format!(" ● {n} new"),
        };
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(vec![
                    Span::styled(format!("{glyph} "), style(color)),
                    Span::styled(
                        fit(&s.name, width.saturating_sub(news.chars().count())),
                        style(TEXT()).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(news, style(ACCENT2())),
                ]),
                line(
                    fit(
                        &format!("  {when} · {}", schedule::describe(&s.cron)),
                        width + 2,
                    ),
                    MUTED(),
                ),
            ])
            .style(Style::default().bg(if i == at { SELECT() } else { BG() })),
            rect,
        );
        app.hits
            .push((rect, act("sched-select", json!({"index":i}))));
    }
    let Some(s) = all.get(at) else { return };
    let right = halves[1];
    frame.render_widget(
        block(
            format!(" {} ", fit(&s.name, right.width as usize / 2)),
            false,
        ),
        right,
    );
    let inner = inset(right, 2, 1);
    let width = inner.width as usize;
    let mut lines: Vec<(Line<'static>, Option<Hit>)> = Vec::new();
    lines.extend(
        wrapped(s.text(), width, if wide { 5 } else { 1 }, TEXT())
            .into_iter()
            .map(|l| (l, None)),
    );
    lines.push((
        line(
            fit(
                &format!(
                    "{} · in {} · up to {} min",
                    s.what(),
                    s.project.file_name().map_or_else(
                        || s.project.display().to_string(),
                        |n| n.to_string_lossy().into()
                    ),
                    s.timeout_secs / 60
                ),
                width,
            ),
            MUTED(),
        ),
        None,
    ));
    if s.runs.is_empty() {
        lines.push((Line::default(), None));
        lines.push((line("It has not run yet.", MUTED()), None));
    } else {
        lines.push((
            line("Runs · click one to open what it wrote", ACCENT()),
            None,
        ));
    }
    for (i, r) in s.runs.iter().rev().enumerate() {
        let (glyph, color) = match r.state.as_str() {
            "ok" => ("✓", GOOD()),
            "failed" => ("✕", BAD()),
            "running" => ("…", ACCENT()),
            _ => ("–", MUTED()),
        };
        let mut text = format!(" {} · {}", schedule::soon(r.at), r.state);
        let words = if r.note.is_empty() {
            r.said.lines().next().unwrap_or_default()
        } else {
            &r.note
        };
        if !words.is_empty() {
            text.push_str(&format!(": {}", words.trim_start_matches(['#', ' '])));
        }
        lines.push((
            Line::from(vec![
                Span::styled(glyph, style(color)),
                Span::styled(fit(&text, width.saturating_sub(2)), style(TEXT())),
            ]),
            Some(act("sched-result", json!({"run":r.id}))),
        ));
        // Room to spare shows what the newest run wrote.
        if wide && i == 0 && !r.said.is_empty() {
            let room = (inner.height as usize)
                .saturating_sub(lines.len() + (s.runs.len() - 1).min(6))
                .min(14);
            lines.extend(
                r.said
                    .lines()
                    .flat_map(|l| wrapped(l, width.saturating_sub(2), 3, MUTED()))
                    .take(room)
                    .map(|mut l| {
                        l.spans.insert(0, Span::styled("▎ ", style(BORDER())));
                        (l, Some(act("sched-result", json!({"run":r.id}))))
                    }),
            );
        }
    }
    list(frame, app, inner, lines);
    let toggle = if s.enabled { "Pause" } else { "Resume" };
    chips(
        frame,
        app,
        rows[4],
        [
            ("New", "sched-new"),
            ("Run now", "sched-now"),
            (toggle, "sched-toggle"),
            ("Edit", "sched-edit"),
            ("Open last result", "sched-result"),
            ("Remove", "sched-remove"),
        ]
        .into_iter()
        .map(|(label, action)| (label.to_owned(), act(action, json!({}))))
        .collect(),
    );
}

fn severity_color(severity: Severity) -> Color {
    match severity {
        Severity::Critical | Severity::High => BAD(),
        Severity::Medium => WARN(),
        Severity::Low => TEXT(),
        Severity::Info => MUTED(),
    }
}
/// Readable without colour: more marks for worse findings.
fn severity_mark(severity: Severity) -> &'static str {
    match severity {
        Severity::Critical => "◆◆",
        Severity::High => "◆ ",
        Severity::Medium => "◈ ",
        Severity::Low => "◇ ",
        Severity::Info => "· ",
    }
}

pub(super) fn redteam(frame: &mut Frame, app: &mut App, area: Rect) {
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(4),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(area);
    heading(
        frame,
        rows[0],
        "RED TEAM",
        "Find the holes in this project before others do.",
    );
    let width = area.width as usize;
    let checks = [
        ("Sweep", "red-sweep"),
        ("App…", "red-app"),
        ("Scanners…", "red-tools"),
        ("Hunt…", "red-hunt"),
        ("Drill…", "red-drill"),
        ("Report…", "red-report"),
        ("Repeat…", "red-schedule"),
    ]
    .map(|(label, action)| (label.to_owned(), act(action, json!({}))));
    if let Some(problem) = app.redteam.problem.clone() {
        let lines = wrapped(&problem, width, 6, BAD());
        list(
            frame,
            app,
            rows[3],
            lines.into_iter().map(|l| (l, None)).collect(),
        );
        return;
    }
    let Some(last) = app.redteam.ledger.passes.last().cloned() else {
        let mut lines = vec![
            (
                line("Nothing was checked here yet. Click one to start:", TEXT()),
                None,
            ),
            (Line::default(), None),
        ];
        for (name, about, action) in STARTS {
            let hit = || Some(act(action, json!({})));
            lines.push((
                Line::from(vec![
                    Span::styled("◇ ", style(BORDER_FOCUSED())),
                    Span::styled(name, style(ACCENT()).add_modifier(Modifier::BOLD)),
                ]),
                hit(),
            ));
            for text in wrapped(about, width.saturating_sub(2), 2, TEXT()) {
                let mut text = text;
                text.spans.insert(0, Span::raw("  "));
                lines.push((text, hit()));
            }
            if area.height >= 20 {
                lines.push((Line::default(), None));
            }
        }
        list(frame, app, rows[2].union(rows[3]), lines);
        chips(frame, app, rows[5], checks.into());
        return;
    };
    let mut counts = Vec::new();
    for severity in Severity::ALL {
        let n = app.redteam.ledger.count(severity);
        if n > 0 {
            counts.push(Span::styled(
                format!("{n} {}  ", severity.label()),
                style(severity_color(severity)).add_modifier(Modifier::BOLD),
            ));
        }
    }
    if counts.is_empty() {
        counts.push(Span::styled("Nothing to deal with  ", style(GOOD())));
    }
    let used: usize = counts.iter().map(Span::width).sum();
    counts.push(Span::styled(
        fit(
            &format!("checked {} · what?", schedule::soon(last.at)),
            width.saturating_sub(used),
        ),
        style(MUTED()),
    ));
    list(
        frame,
        app,
        rows[1],
        vec![(Line::from(counts), Some(act("red-passes", json!({}))))],
    );
    let shelves = SHELVES
        .iter()
        .enumerate()
        .map(|(i, name)| {
            (
                format!("{name} {}", app.redteam_shelf(i).len()),
                i == app.redteam.shelf,
                act("red-shelf", json!({"shelf":i})),
            )
        })
        .collect();
    super::board::tabs(frame, app, rows[2], shelves);
    chips(frame, app, rows[5], checks.into());

    let all: Vec<Finding> = app
        .redteam_shelf(app.redteam.shelf)
        .into_iter()
        .cloned()
        .collect();
    let at = app.redteam.selected;
    let Some(picked) = all.get(at) else {
        let text = match app.redteam.shelf {
            0 => {
                "Nothing here. These checks find known patterns; an empty list does not show that nothing is wrong."
            }
            1 => "Findings you marked as “Not a problem” wait here.",
            _ => "Fixed findings are kept here. One comes back if a later check finds it again.",
        };
        let lines = wrapped(text, width, 4, MUTED());
        list(
            frame,
            app,
            rows[3],
            lines.into_iter().map(|l| (l, None)).collect(),
        );
        return;
    };
    let wide = area.width >= 86;
    let halves = if wide {
        Layout::horizontal([Constraint::Percentage(48), Constraint::Percentage(52)]).split(rows[3])
    } else {
        let list = (all.len() as u16)
            .min(rows[3].height.saturating_sub(6))
            .max(2);
        Layout::vertical([Constraint::Length(list), Constraint::Min(3)]).split(rows[3])
    };
    let left = halves[0];
    let shown = left.height as usize;
    let first = (at + 1).saturating_sub(shown);
    let room = left.width.saturating_sub(5) as usize;
    let lines = all
        .iter()
        .enumerate()
        .skip(first)
        .take(shown)
        .map(|(i, f)| {
            let name = f
                .found
                .place
                .rsplit('/')
                .find(|p| !p.is_empty())
                .unwrap_or(&f.found.place);
            let place = match f.found.line {
                Some(line) => format!("{name}:{line}"),
                None => name.to_owned(),
            };
            let place = fit(&place, room / 2);
            let title = fit(&f.found.title, room.saturating_sub(place.width() + 1));
            let gap = room.saturating_sub(title.width() + place.width());
            let mut row = Line::from(vec![
                Span::styled(
                    format!("{} ", severity_mark(f.found.severity)),
                    style(severity_color(f.found.severity)),
                ),
                Span::styled(title, style(TEXT())),
                Span::raw(" ".repeat(gap)),
                Span::styled(place, style(MUTED())),
                Span::raw(" "),
            ]);
            if i == at {
                row = row.style(Style::default().bg(SELECT()));
            }
            (
                row,
                Some(act("red-select", json!({"index":i,"click":true}))),
            )
        })
        .collect();
    list(
        frame,
        app,
        Rect::new(left.x, left.y, left.width.saturating_sub(1), left.height),
        lines,
    );
    let right = halves[1];
    frame.render_widget(
        block(
            format!(
                " {} · {} · {} ",
                picked.found.severity.label(),
                picked.found.sure.label(),
                picked.state.label()
            ),
            false,
        ),
        right,
    );
    let inner = inset(right, 2, 1);
    let width = inner.width as usize;
    let open = || Some(act("red-details", json!({})));
    let mut lines: Vec<(Line<'static>, Option<Hit>)> = Vec::new();
    let mut push = |text: &str, max: usize, color: Color, hit: Option<Hit>| {
        if text.is_empty() {
            lines.push((Line::default(), None));
        }
        lines.extend(
            wrapped(text, width, max, color)
                .into_iter()
                .map(|l| (l, hit.clone())),
        );
    };
    push(&picked.found.title, 2, TEXT(), open());
    let file = !picked.found.place.contains("://");
    push(
        &fit(&picked.place(), width),
        1,
        ACCENT(),
        if file {
            Some(act("red-file", json!({})))
        } else {
            open()
        },
    );
    if !picked.found.shown.is_empty() {
        push(
            &picked.found.shown,
            if wide { 4 } else { 1 },
            MUTED(),
            open(),
        );
    }
    if let Some(opinion) = &picked.opinion {
        push(&opinion.text(), 3, WARN(), open());
    }
    // Room to spare separates what was seen from what to do.
    if wide {
        push("", 1, MUTED(), None);
    }
    if wide {
        push(picked.found.why(), 3, MUTED(), open());
        push("", 1, MUTED(), None);
    }
    push(&picked.found.fix, if wide { 6 } else { 3 }, TEXT(), open());
    if wide {
        push("", 1, MUTED(), None);
        push(
            &format!(
                "Found by {}, first {}",
                picked.source,
                schedule::soon(picked.first_seen)
            ),
            2,
            MUTED(),
            open(),
        );
    }
    if wide && !picked.note.is_empty() {
        push(&format!("Your note: {}", picked.note), 3, MUTED(), open());
    }
    list(frame, app, inner, lines);
    let mark = |to: State| act("red-mark", json!({"to":to}));
    let mut items = vec![("Fix it…".to_owned(), act("red-fix", json!({})))];
    match picked.state {
        State::Open | State::Claimed => {
            items.push(("It is real".into(), mark(State::Confirmed)));
            items.push(("Not a problem".into(), act("red-dismiss", json!({}))));
            items.push(("Fixed".into(), mark(State::Fixed)));
        }
        State::Confirmed => {
            items.push(("Not a problem".into(), act("red-dismiss", json!({}))));
            items.push(("Fixed".into(), mark(State::Fixed)));
        }
        State::FalseAlarm | State::Fixed => {
            items = vec![("Put it back on the list".into(), mark(State::Open))];
        }
    }
    items.push(("Details".into(), act("red-details", json!({}))));
    chips(frame, app, rows[4], items);
}
