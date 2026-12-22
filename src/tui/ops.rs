//! Views for Schedules. A child of `view`, so it shares that module's palette.
use super::board::{chips, fit};
use super::*;
use crate::{
    schedule::{self, Schedule},
    tui::schedules::EXAMPLES,
};
use serde_json::{Value, json};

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
