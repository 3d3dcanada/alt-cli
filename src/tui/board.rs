//! Views for the Switchboard, the route bar and the Council. A child of `view`
//! so it shares that module's palette and drawing helpers.
use super::*;
use crate::{
    agents::ControlKind,
    tui::{
        council::MemberState,
        markdown,
        relay::{self, Kind, State},
        sources::{GROUPS, Light, SourceKey},
    },
};
use serde_json::{Value, json};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Cut to a display width, marking the cut.
pub(super) fn fit(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        out.push(c);
        used += w;
    }
    if width > 0 {
        out.push('…');
    }
    out
}

/// The route: where a message goes from this folder, as clickable stations.
/// While a task runs, a pulse travels along the wire.
pub(super) fn route(frame: &mut Frame, app: &mut App, area: Rect) {
    if area.width < 30 {
        return;
    }
    let live = app.connected;
    let profile = app.active_profile();
    let agent = profile
        .as_ref()
        .is_some_and(|p| p.provider == crate::config::Provider::Agent);
    let control = |kind: ControlKind| {
        app.controls
            .iter()
            .find(|c| c.kind == kind)
            .map(|c| c.label().to_owned())
    };
    let folder = app
        .preferences
        .project
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("/")
        .to_owned();
    let mut stations: Vec<(String, Hit, Color, usize)> = vec![
        (folder, Hit::Button("project"), TEXT(), 14),
        (
            app.active_name()
                .unwrap_or_else(|| "choose a source".into()),
            Hit::Manage("source-switch".into(), json!({})),
            ACCENT(),
            24,
        ),
    ];
    if let Some(p) = &profile {
        let model = control(ControlKind::Model).unwrap_or_else(|| {
            if p.model == "default" {
                "its default model".into()
            } else {
                // Hosted ids are long; the last part names the model.
                p.model.rsplit('/').next().unwrap_or(&p.model).to_owned()
            }
        });
        stations.push((
            model,
            Hit::Manage("control-open".into(), json!({"kind":"model"})),
            ACCENT(),
            26,
        ));
        let effort = if agent {
            control(ControlKind::Effort).map(|e| format!("{e} effort"))
        } else {
            use crate::inference::Thinking;
            match p.effective_inference().effective_thinking() {
                Thinking::Default => None,
                choice => Some(format!("think {}", choice.label().to_lowercase())),
            }
        };
        if let Some(effort) = effort {
            stations.push((
                effort,
                Hit::Manage("control-open".into(), json!({"kind":"effort"})),
                MUTED(),
                16,
            ));
        }
    }
    match control(ControlKind::Mode).filter(|_| agent) {
        Some(mode) => stations.push((
            format!("{mode} mode"),
            Hit::Manage("control-open".into(), json!({"kind":"mode"})),
            ACCENT2(),
            18,
        )),
        None => stations.push((
            app.preferences.access_policy.label().into(),
            Hit::Button("access"),
            ACCENT2(),
            18,
        )),
    }
    let wire = if area.width >= 100 { 5usize } else { 3 };
    let room = area.width as usize - wire * (stations.len() - 1) - stations.len() * 2;
    let mut widths: Vec<usize> = stations
        .iter()
        .map(|(text, _, _, max)| text.width().min(*max))
        .collect();
    while widths.iter().sum::<usize>() > room {
        let widest = (0..widths.len()).max_by_key(|i| widths[*i]).unwrap_or(0);
        if widths[widest] <= 4 {
            break;
        }
        widths[widest] -= 1;
    }
    let total: usize = widths.iter().map(|w| w + 2).sum::<usize>() + wire * (stations.len() - 1);
    let pulse = (app.busy && app.motion.level.moves())
        .then(|| (motion::now() / 28.0) as usize % (total + 12));
    let mut x = area.x;
    let last = stations.len() - 1;
    for (i, ((text, hit, color, _), width)) in stations.into_iter().zip(widths).enumerate() {
        let w = (width + 2) as u16;
        if x + w > area.right() {
            break;
        }
        let rect = Rect::new(x, area.y, w, 1);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(
                    if i == 0 {
                        "◇ "
                    } else if live {
                        "◆ "
                    } else {
                        "◇ "
                    },
                    style(if live { GOOD() } else { MUTED() }),
                ),
                Span::styled(fit(&text, width), style(color)),
            ])),
            rect,
        );
        app.hits.push((rect, hit));
        x += w;
        if i < last && x + wire as u16 <= area.right() {
            let buf = frame.buffer_mut();
            let gap = u16::from(wire == 5);
            for n in gap..wire as u16 - gap {
                let at = (x + n - area.x) as usize;
                let glow = pulse.map_or(0.0, |p| {
                    (1.0 - (p as f64 - at as f64).abs() / 6.0).clamp(0.0, 1.0)
                });
                buf[(x + n, area.y)]
                    .set_char('━')
                    .set_fg(motion::blend(BORDER(), ACCENT(), glow));
            }
            x += wire as u16;
        }
    }
}

fn light(light: Light) -> (&'static str, Color) {
    match light {
        Light::Live => ("◉", GOOD()),
        Light::Ready => ("●", ACCENT()),
        Light::Needs => ("◐", WARN()),
        Light::Off => ("○", MUTED()),
    }
}

/// A row of clickable tabs; returns nothing, fills hits.
pub(super) fn tabs(frame: &mut Frame, app: &mut App, area: Rect, items: Vec<(String, bool, Hit)>) {
    let mut x = area.x;
    for (label, active, hit) in items {
        let width = label.width() as u16 + 2;
        if x + width > area.right() {
            break;
        }
        let rect = Rect::new(x, area.y, width, 1);
        frame.render_widget(
            Paragraph::new(format!(" {label} ")).style(if active {
                Style::default()
                    .bg(SELECT())
                    .fg(ACCENT())
                    .add_modifier(Modifier::BOLD)
            } else {
                style(MUTED())
            }),
            rect,
        );
        app.hits.push((rect, hit));
        x += width + 1;
    }
}

/// One boxed tile: a title, two lines, one action.
#[allow(clippy::too_many_arguments)]
fn tile(
    frame: &mut Frame,
    app: &mut App,
    rect: Rect,
    glyph: (&str, Color),
    title: &str,
    lines: [(&str, Color); 2],
    hit: Hit,
) {
    let room = rect.width.saturating_sub(4) as usize;
    frame.render_widget(
        Paragraph::new(
            lines
                .iter()
                .map(|(text, color)| Line::styled(fit(text, room), style(*color)))
                .collect::<Vec<_>>(),
        )
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(style(BORDER()))
                .padding(ratatui::widgets::Padding::horizontal(1))
                .title(Line::from(vec![
                    Span::styled(format!(" {} ", glyph.0), style(glyph.1)),
                    Span::styled(
                        format!("{} ", fit(title, room.saturating_sub(3))),
                        style(TEXT()).add_modifier(Modifier::BOLD),
                    ),
                ]))
                .style(Style::default().bg(PANEL())),
        ),
        rect,
    );
    app.hits.push((rect, hit));
}

pub(super) fn home(frame: &mut Frame, app: &mut App, area: Rect) {
    let tall = area.height >= 24;
    let recent: Vec<_> = app
        .sessions
        .iter()
        // An unused conversation has nothing to pick up.
        .filter(|s| !s.archived && s.title != "New conversation")
        .take(if area.height >= 34 { 6 } else { 3 })
        .map(|s| {
            let model = if s.model == "default" {
                "agent"
            } else {
                &s.model
            };
            (s.id.clone(), s.title.clone(), model.to_owned())
        })
        .collect();
    let show_recent = tall && !recent.is_empty();
    let rows = Layout::vertical([
        Constraint::Length(if tall { 3 } else { 0 }),
        Constraint::Length(3),
        Constraint::Length(4),
        Constraint::Length(6),
        Constraint::Length(if show_recent {
            recent.len() as u16 + 2
        } else {
            0
        }),
        Constraint::Min(1),
    ])
    .spacing(u16::from(area.height >= 30))
    .split(area);
    if tall {
        let folder = app
            .preferences
            .project
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("this folder")
            .to_owned();
        for (y, art) in ["▄▀█ █   ▀█▀", "█▀█ █▄▄  █ "].iter().enumerate()
        {
            let rect = Rect::new(rows[0].x + 1, rows[0].y + y as u16, 11, 1);
            frame.render_widget(Paragraph::new(*art).style(style(ACCENT())), rect);
            fx::gradient(frame.buffer_mut(), rect, ACCENT(), ACCENT2());
        }
        paragraph(
            frame,
            Rect::new(
                rows[0].x + 15,
                rows[0].y,
                rows[0].width.saturating_sub(15),
                2,
            ),
            vec![
                Line::styled(
                    format!("What shall we do in {folder}?"),
                    style(TEXT()).add_modifier(Modifier::BOLD),
                ),
                line(
                    "Plain language works. Every change is shown before it is made.",
                    MUTED(),
                ),
            ],
        );
    }
    let destination = app
        .current_profile()
        .map(|(name, _)| format!(" Type to start · goes to {} ", fit(name, 28)))
        .unwrap_or_else(|| " Type to start · you choose the source next ".into());
    frame.render_widget(block(destination, !app.nav_focus), rows[1]);
    let draft = app.composer.text.lines().next().unwrap_or_default();
    let prompt = if draft.is_empty() {
        Line::from(vec![
            Span::styled("▍", style(ACCENT())),
            Span::styled(
                "Explain this project, fix an error, build something…",
                style(MUTED()),
            ),
        ])
    } else {
        Line::styled(
            fit(draft, rows[1].width.saturating_sub(4) as usize),
            style(TEXT()),
        )
    };
    frame.render_widget(Paragraph::new(prompt), inset(rows[1], 2, 1));
    app.hits.push((rows[1], Hit::Nav(Page::Chat)));

    // Sources: your own, or the three ways to get one.
    let strip = rows[2];
    let columns = (strip.width / 26).clamp(1, 4);
    let width = strip.width / columns;
    let slot = |n: u16| Rect::new(strip.x + n * width, strip.y, width.saturating_sub(1), 4);
    let group = |g: u64| Hit::Manage("source-group".into(), json!({"group":g}));
    if app.config.profiles.is_empty() {
        for (n, (glyph, title, what, how, hit)) in [
            (
                "◆",
                "I pay for a plan",
                "Claude, ChatGPT, Antigravity…",
                "sign in once, no key",
                group(1),
            ),
            (
                "⚿",
                "I have an API key",
                "NVIDIA, Claude, OpenRouter…",
                "paste it, pick a model",
                group(2),
            ),
            (
                "⌂",
                "Run it here",
                "Ollama, LM Studio, a file",
                "private and offline",
                group(3),
            ),
        ]
        .into_iter()
        .enumerate()
        .take(columns as usize)
        {
            tile(
                frame,
                app,
                slot(n as u16),
                (glyph, ACCENT2()),
                title,
                [(what, TEXT()), (how, MUTED())],
                hit,
            );
        }
    } else {
        // The chosen source first, then the rest by name.
        let mut names: Vec<String> = app.config.profiles.keys().cloned().collect();
        names.sort_by_key(|n| (*n != app.config.default_profile, n.clone()));
        let shown = names.len().min(columns as usize - 1);
        for (n, name) in names.iter().take(shown).enumerate() {
            let profile = &app.config.profiles[name];
            let chosen = *name == app.config.default_profile;
            let model = if profile.model == "default" {
                "its default model".to_owned()
            } else {
                profile.model.clone()
            };
            let kind = crate::tui::sources::kind(profile);
            tile(
                frame,
                app,
                slot(n as u16),
                if chosen {
                    ("◉", GOOD())
                } else {
                    ("●", ACCENT())
                },
                name,
                [(&model, TEXT()), (kind, MUTED())],
                Hit::Manage("source-start".into(), json!({"name":name})),
            );
        }
        let extra = names.len() - shown;
        let more = if extra > 0 {
            format!("{extra} more, or add one")
        } else {
            "a plan, a key or local".into()
        };
        tile(
            frame,
            app,
            slot(shown as u16),
            ("+", ACCENT2()),
            "Switchboard",
            [("every source you can use", TEXT()), (&more, MUTED())],
            Hit::Nav(Page::Connections),
        );
    }

    let engine = app.engine_ready();
    let labels = [
        if app.config.profiles.is_empty() {
            "Connect your first model"
        } else {
            "Start a new conversation"
        },
        "Try a practice project",
        "Choose a project folder",
        "Prepare project checks",
        "Open the Switchboard",
        "Start with a guided task",
        if engine {
            "Agent engine is installed"
        } else {
            "Install the agent engine"
        },
        "Keep a project brief",
    ];
    frame.render_widget(block(" Start here ", !app.nav_focus), rows[3]);
    let grid = inset(rows[3], 1, 1);
    let half = grid.width / 2;
    let th = theme::cur();
    for (i, label) in labels.iter().enumerate() {
        let rect = Rect::new(
            grid.x + (i as u16 / 4) * half,
            grid.y + i as u16 % 4,
            half,
            1,
        );
        let on = i == app.home_selected && !app.nav_focus;
        frame.render_widget(
            Paragraph::new(format!(
                " {} {}",
                if on { th.pointer } else { ' ' },
                fit(label, half.saturating_sub(4) as usize)
            ))
            .style(if on {
                Style::default()
                    .bg(SELECT())
                    .fg(ACCENT())
                    .add_modifier(Modifier::BOLD)
            } else {
                style(TEXT())
            }),
            rect,
        );
        app.hits.push((rect, Hit::Home(i)));
    }
    if show_recent {
        frame.render_widget(block(" Pick up where you left off ", false), rows[4]);
        let inner = inset(rows[4], 1, 1);
        for (y, (id, title, model)) in recent.into_iter().enumerate() {
            let rect = Rect::new(inner.x, inner.y + y as u16, inner.width, 1);
            let room = inner.width as usize;
            let model = fit(&model, room / 4);
            let title = fit(&title, room.saturating_sub(model.width() + 5));
            let gap = room.saturating_sub(title.width() + model.width() + 4);
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::styled(" ↩ ", style(ACCENT())),
                    Span::styled(title, style(TEXT())),
                    Span::raw(" ".repeat(gap)),
                    Span::styled(model, style(MUTED())),
                ])),
                rect,
            );
            app.hits
                .push((rect, Hit::Manage("home-resume".into(), json!({"id":id}))));
        }
    }
    // One status line, only as loud as it needs to be.
    let agent = app
        .current_profile()
        .is_some_and(|(_, p)| p.provider == crate::config::Provider::Agent);
    let (text, color) = if app.project_missing {
        (
            format!(
                "Project folder missing: {} · choose a folder above",
                app.preferences.project.display()
            ),
            BAD(),
        )
    } else if !engine && !agent {
        (
            "API keys and local models need the agent engine; install it above. Subscriptions do not.".into(),
            WARN(),
        )
    } else if !agent && !app.isolation_status().1 {
        (app.isolation_status().0.to_owned(), WARN())
    } else {
        (
            "Your assistant can be wrong. Tool results show what actually happened.".into(),
            MUTED(),
        )
    };
    paragraph(frame, rows[5], line(text, color));
}

pub(super) fn sources(frame: &mut Frame, app: &mut App, area: Rect) {
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(4),
        Constraint::Length(1),
    ])
    .split(area);
    let searching = app.source_search || !app.source_query.text.is_empty();
    let heading = if searching {
        Line::from(vec![
            Span::styled("Search ", style(MUTED())),
            Span::styled(app.source_query.text.clone(), style(TEXT())),
            Span::styled(if app.source_search { "▍" } else { "" }, style(ACCENT())),
        ])
    } else {
        Line::from(vec![
            Span::styled("SWITCHBOARD ", style(ACCENT()).add_modifier(Modifier::BOLD)),
            Span::styled(
                "Use a subscription, an API key or your own computer",
                style(MUTED()),
            ),
        ])
    };
    frame.render_widget(Paragraph::new(heading), rows[0]);
    let counts: Vec<usize> = (0..GROUPS.len())
        .map(|g| {
            app.sources
                .iter()
                .filter(|s| s.key != SourceKey::Add)
                .filter(|s| s.group == g || (g == 4 && s.group > 0))
                .count()
        })
        .collect();
    let narrow = area.width < 82;
    let items = GROUPS
        .iter()
        .enumerate()
        .map(|(g, name)| {
            let name = match (narrow, g) {
                (true, 3) => "Local",
                (true, 4) => "All",
                _ => name,
            };
            (
                format!("{name} {}", counts[g]),
                g == app.source_group,
                Hit::SourceGroup(g),
            )
        })
        .collect();
    tabs(frame, app, rows[1], items);

    let grid = rows[2];
    let columns = (grid.width / 36).clamp(1, 4);
    app.source_columns = columns as usize;
    let shown: Vec<_> = app.shown_sources().into_iter().cloned().collect();
    if shown.is_empty() {
        let text = if searching {
            "Nothing matches. Press Esc to clear the search."
        } else {
            "Nothing connected yet.\n\nOpen Subscriptions to use a plan you already pay for, API keys to paste a key, or This computer for a local model."
        };
        frame.render_widget(
            Paragraph::new(text)
                .wrap(Wrap { trim: false })
                .style(style(TEXT())),
            inset(grid, 1, 1),
        );
    }
    let tile_height = 4u16;
    let per_page = (grid.height / tile_height).max(1) as usize;
    let row = app.source_selected / columns as usize;
    app.source_scroll = app
        .source_scroll
        .clamp((row + 1).saturating_sub(per_page), row);
    let first = app.source_scroll * columns as usize;
    let width = grid.width / columns;
    for (n, source) in shown
        .iter()
        .enumerate()
        .skip(first)
        .take(per_page * columns as usize)
    {
        let at = (n - first) as u16;
        let rect = Rect::new(
            grid.x + (at % columns) * width,
            grid.y + (at / columns) * tile_height,
            width.saturating_sub(1),
            tile_height,
        );
        let selected = n == app.source_selected && !app.nav_focus;
        let (glyph, color) = light(source.light);
        let room = rect.width.saturating_sub(4) as usize;
        let edge = if source.light == Light::Live {
            GOOD()
        } else if selected {
            BORDER_FOCUSED()
        } else {
            BORDER()
        };
        let mark = match &source.key {
            SourceKey::Agent(_) => "plan",
            SourceKey::Preset(_) if source.group == 2 => "key",
            SourceKey::Preset(_) => "local",
            SourceKey::Connection(_) | SourceKey::Add => "",
        };
        let mut frame_block = Block::default()
            .borders(Borders::ALL)
            .border_type(if selected {
                BorderType::Thick
            } else {
                BorderType::Rounded
            })
            .border_style(style(edge))
            .title(Line::from(vec![
                Span::styled(format!(" {glyph} "), style(color)),
                Span::styled(
                    format!(
                        "{} ",
                        fit(&source.name, room.saturating_sub(mark.len() + 4))
                    ),
                    style(if source.light == Light::Off {
                        MUTED()
                    } else {
                        TEXT()
                    })
                    .add_modifier(Modifier::BOLD),
                ),
            ]))
            .style(Style::default().bg(if selected { SELECT() } else { PANEL() }));
        if !mark.is_empty() {
            frame_block = frame_block.title(
                Line::styled(format!(" {mark} "), style(MUTED()))
                    .alignment(ratatui::layout::Alignment::Right),
            );
        }
        frame.render_widget(
            Paragraph::new(vec![
                Line::styled(fit(&source.detail, room), style(TEXT())),
                Line::styled(fit(&source.state, room), style(color)),
            ])
            .block(frame_block.padding(ratatui::widgets::Padding::horizontal(1))),
            rect,
        );
        app.hits.push((rect, Hit::Source(n)));
    }
    let more = shown
        .len()
        .saturating_sub(first + per_page * columns as usize);
    let mut actions: Vec<(String, Hit)> = vec![
        ("Search /".into(), Hit::Button("source-find")),
        (
            "Add a command".into(),
            Hit::Manage("source-add-command".into(), json!({})),
        ),
        (
            "Update agent list".into(),
            Hit::Manage("source-update-list".into(), json!({})),
        ),
    ];
    if app.source_group == 0 && !app.config.profiles.is_empty() {
        actions.insert(0, ("Council".into(), Hit::Button("council")));
        actions.insert(1, ("Relay".into(), Hit::Button("relay")));
    }
    chips(frame, app, rows[3], actions);
    if more > 0 || app.source_scroll > 0 {
        let text = format!("{} of {}  ↕", app.source_selected + 1, shown.len());
        frame.render_widget(
            Paragraph::new(text)
                .alignment(ratatui::layout::Alignment::Right)
                .style(style(MUTED())),
            Rect::new(rows[3].right().saturating_sub(14), rows[3].y, 14, 1),
        );
    }
}

/// Small labelled buttons that carry their own action.
pub(super) fn chips(frame: &mut Frame, app: &mut App, area: Rect, items: Vec<(String, Hit)>) {
    let mut x = area.x;
    for (label, hit) in items {
        let width = label.width() as u16 + 2;
        if x + width > area.right() {
            break;
        }
        let rect = Rect::new(x, area.y, width, 1);
        frame.render_widget(
            Paragraph::new(format!(" {label} ")).style(Style::default().bg(SELECT()).fg(ACCENT())),
            rect,
        );
        app.hits.push((rect, hit));
        x += width + 1;
    }
}

pub(super) fn council(frame: &mut Frame, app: &mut App, area: Rect) {
    let started = !app.council.members.is_empty();
    let rows = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(3),
        Constraint::Min(4),
        Constraint::Length(1),
    ])
    .split(area);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("COUNCIL ", style(ACCENT()).add_modifier(Modifier::BOLD)),
            Span::styled(
                "One question, several sources, side by side. Members only read.",
                style(MUTED()),
            ),
        ])),
        Rect::new(rows[0].x, rows[0].y, rows[0].width, 1),
    );
    let names: Vec<String> = app.config.profiles.keys().cloned().collect();
    // Ticked ones first, so what will be asked is on screen even in a long row.
    let (mut order, rest): (Vec<_>, Vec<_>) = names
        .into_iter()
        .partition(|name| app.council.picked.contains(name));
    order.extend(rest);
    let choose = (
        "Members…".to_owned(),
        false,
        Hit::Manage("council-pick".into(), json!({})),
    );
    let picks = std::iter::once(choose)
        .chain(order.into_iter().map(|name| {
            let on = app.council.picked.contains(&name);
            (
                format!("{} {}", if on { "☑" } else { "☐" }, fit(&name, 20)),
                on,
                Hit::Manage("council-toggle".into(), json!({"name":name})),
            )
        }))
        .collect();
    tabs(
        frame,
        app,
        Rect::new(rows[0].x, rows[0].y + 1, rows[0].width, 1),
        picks,
    );
    frame.render_widget(
        block(" Ask the council · Enter sends ", !app.nav_focus),
        rows[1],
    );
    editor(
        frame,
        inset(rows[1], 1, 1),
        &app.council_editor,
        false,
        !app.nav_focus && app.dialog.is_none(),
    );
    if !started {
        frame.render_widget(
            Paragraph::new("Tick two to four sources above (or press F2), type a question and press Enter.\n\nEveryone gets the same question about this project. Compare the answers, then continue with the one you trust, or let one member merge them.\n\nEach source counts against its own plan or key.")
                .wrap(Wrap { trim: false })
                .style(style(TEXT())),
            inset(rows[2], 1, 1),
        );
    } else {
        let count = app.council.members.len();
        let fits = (rows[2].width / 30).clamp(1, count as u16) as usize;
        let first = app.council.focus.saturating_sub(fits - 1).min(count - fits);
        let width = rows[2].width / fits as u16;
        for slot in 0..fits {
            let index = first + slot;
            let rect = Rect::new(
                rows[2].x + slot as u16 * width,
                rows[2].y,
                width.saturating_sub(u16::from(slot + 1 < fits)),
                rows[2].height,
            );
            let focused = index == app.council.focus;
            let member = &app.council.members[index];
            let th = theme::cur();
            let seconds = member
                .took
                .unwrap_or_else(|| member.started.elapsed())
                .as_secs();
            let (glyph, color, note) = match &member.state {
                MemberState::Connecting => (
                    th.spinner[motion::spin(th.spinner.len())].to_owned(),
                    WARN(),
                    "connecting".to_owned(),
                ),
                MemberState::Answering => (
                    th.spinner[motion::spin(th.spinner.len())].to_owned(),
                    ACCENT(),
                    format!("{seconds}s"),
                ),
                MemberState::Done => ("◉".into(), GOOD(), format!("{seconds}s")),
                MemberState::Failed(_) => ("○".into(), BAD(), "no answer".into()),
            };
            let title = Line::from(vec![
                Span::styled(format!(" {glyph} "), style(color)),
                Span::styled(
                    fit(&member.name, rect.width.saturating_sub(18) as usize),
                    style(TEXT()).add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!(" · {note} "), style(MUTED())),
            ]);
            let inner = inset(rect, 2, 1);
            let failed = match &member.state {
                MemberState::Failed(reason) => Some(reason.as_str()),
                _ => None,
            };
            // An answer only grows, so its length says whether it changed.
            let id = super::identity(&format!("{}{failed:?}", member.answer.len()), inner.width);
            let laid = match &member.laid {
                Some((known, laid)) if *known == id => laid.clone(),
                _ => {
                    let mut laid = markdown::render(
                        &member.answer,
                        inner.width as usize,
                        TEXT(),
                        &theme::cur(),
                    );
                    if let Some(reason) = failed {
                        laid.extend(markdown::plain(reason, inner.width as usize, BAD()));
                    }
                    std::rc::Rc::new(laid)
                }
            };
            let view = inner.height.saturating_sub(1) as usize;
            let bottom = laid.len().saturating_sub(view);
            let scroll = member.scroll.min(bottom);
            let done = member.state == MemberState::Done;
            frame.render_widget(block(title, focused), rect);
            app.council.members[index].scroll = scroll;
            app.council.members[index].laid = Some((id, laid.clone()));
            app.hits.push((
                rect,
                Hit::Manage("council-focus".into(), json!({"index":index})),
            ));
            for (y, row) in laid.iter().skip(scroll).take(view).enumerate() {
                let line = Rect::new(inner.x, inner.y + y as u16, inner.width, 1);
                frame.render_widget(Paragraph::new(row.line.clone()), line);
                if let Some(copy) = &row.copy {
                    app.hits
                        .push((line, Hit::Manage("copy".into(), json!({"text":&**copy}))));
                }
            }
            if done {
                let actions = ["council-continue", "council-copy"].map(|a| {
                    let (action, state) = App::member_action(a, index);
                    (
                        if a == "council-copy" {
                            "Copy"
                        } else {
                            "Continue with this"
                        }
                        .to_owned(),
                        Hit::Manage(action, state),
                    )
                });
                chips(
                    frame,
                    app,
                    Rect::new(inner.x, inner.bottom().saturating_sub(1), inner.width, 1),
                    actions.into(),
                );
            }
        }
    }
    let done = app
        .council
        .members
        .iter()
        .filter(|m| m.state == MemberState::Done)
        .count();
    let mut actions = vec![if app.council.running() {
        (
            "Stop".to_owned(),
            Hit::Manage("council-stop".into(), json!({})),
        )
    } else {
        (
            "Ask".to_owned(),
            Hit::Manage("council-ask".into(), json!({})),
        )
    }];
    if done >= 2 && !app.council.running() {
        let name = app
            .council
            .members
            .get(app.council.focus)
            .map(|m| m.name.clone())
            .unwrap_or_default();
        actions.push((
            format!("Let {} merge them", fit(&name, 24)),
            Hit::Manage("council-merge".into(), json!({})),
        ));
    }
    actions.push(("Add sources".into(), Hit::Nav(Page::Connections)));
    chips(frame, app, rows[3], actions);
}

/// `/command` and `@file` suggestions, floating just above the composer.
pub(super) fn suggestions(frame: &mut Frame, app: &mut App, composer: Rect) {
    let found = app.suggestions();
    if found.is_empty() || app.dialog.is_some() {
        return;
    }
    let height = (found.len() as u16 + 2).min(composer.y.saturating_sub(frame.area().y));
    if height < 3 {
        return;
    }
    let width = composer.width.min(76);
    let rect = Rect::new(composer.x, composer.y - height, width, height);
    frame.render_widget(Clear, rect);
    frame.render_widget(block(" Tab picks · click works too ", true), rect);
    let inner = inset(rect, 1, 1);
    let picked = app.suggestion.min(found.len() - 1);
    for (i, item) in found.iter().take(inner.height as usize).enumerate() {
        let line = Rect::new(inner.x, inner.y + i as u16, inner.width, 1);
        let name = fit(&item.insert, inner.width as usize / 2);
        let gap = 24usize.saturating_sub(name.width()).max(1);
        let hint = fit(
            &item.hint,
            (inner.width as usize).saturating_sub(name.width() + gap + 1),
        );
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(format!(" {name}"), style(ACCENT())),
                Span::raw(" ".repeat(gap)),
                Span::styled(hint, style(MUTED())),
            ]))
            .style(Style::default().bg(if i == picked { SELECT() } else { PANEL() })),
            line,
        );
        app.hits
            .push((line, Hit::Manage("suggest-pick".into(), json!({"index":i}))));
    }
}

/// The conversation, one laid-out row per terminal row.
/// Where a running relay is: every step on one line.
fn track(frame: &mut Frame, app: &mut App, area: Rect) {
    let Some(run) = &app.relay.run else { return };
    let th = theme::cur();
    let hands: Vec<usize> = (0..3).filter(|i| run.steps[*i].is_some()).collect();
    let room = (area.width as usize / hands.len().max(1)).saturating_sub(12);
    let mut spans = Vec::new();
    for (n, &i) in hands.iter().enumerate() {
        let done = i < run.at || run.state == State::Finished;
        let (glyph, color) = if done {
            ("✓", GOOD())
        } else if i > run.at {
            ("○", MUTED())
        } else if matches!(run.state, State::Paused(_)) {
            ("‖", WARN())
        } else {
            (th.spinner[motion::spin(th.spinner.len())], ACCENT())
        };
        if n > 0 {
            spans.push(Span::styled(" ━ ", style(BORDER())));
        }
        spans.push(Span::styled(format!("{glyph} "), style(color)));
        spans.push(Span::styled(
            format!("{} ", run.kind.steps()[i].to_uppercase()),
            style(color).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(
            fit(run.steps[i].as_deref().unwrap_or_default(), room.max(4)),
            style(if i == run.at { TEXT() } else { MUTED() }),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
    app.hits.push((area, Hit::Button("relay")));
}

/// What the user can do when a relay stops or finishes.
fn relay_card(
    app: &App,
    run: &relay::Run,
    width: usize,
    rows: &mut Vec<(Line<'static>, Option<Hit>)>,
) {
    let mut say = |text: String, color: Color, hit: Option<(&str, Value)>| {
        rows.push((
            line(fit(&text, width), color),
            hit.map(|(a, s)| Hit::Manage(a.into(), s)),
        ));
    };
    match &run.state {
        State::Paused(reason) => {
            say(String::new(), TEXT(), None);
            let step = run.kind.steps()[run.at];
            let name = run.kind.name();
            say(
                format!("‖ {name} paused at {step} with {}: {reason}", run.who()),
                WARN(),
                None,
            );
            if run.steps[run.at].is_some() {
                say(
                    format!("▷ run {step} again"),
                    ACCENT(),
                    Some(("relay-resume", json!({}))),
                );
            }
            say(
                if run.steps[run.at].is_some() {
                    format!("⇄ give {step} to another source")
                } else {
                    format!("⇄ choose who takes {step}")
                },
                ACCENT(),
                Some(("relay-pick", json!({"step":run.at}))),
            );
            say(
                format!("✕ end the {}", name.to_lowercase()),
                BORDER_FOCUSED(),
                Some(("relay-end", json!({}))),
            );
        }
        State::Finished if run.kind == Kind::Hunt => {
            say(String::new(), TEXT(), None);
            say(
                "✓ Hunt finished; these are opinions, not checks".into(),
                GOOD(),
                None,
            );
            for part in run.said.split(" · ") {
                say(format!("  {part}"), TEXT(), None);
            }
            say(
                "◇ read the claims on Red team".into(),
                ACCENT(),
                Some(("red-open", json!({}))),
            );
            if run.fixed() {
                say(
                    "↻ sweep the project again".into(),
                    ACCENT(),
                    Some(("red-sweep", json!({}))),
                );
            } else if run.left() > 0 {
                say(
                    match &run.steps[2] {
                        Some(who) => format!("↻ {who} fixes what is left ({})", run.left()),
                        None => format!("↻ choose who fixes what is left ({})", run.left()),
                    },
                    ACCENT(),
                    Some(("relay-fix", json!({}))),
                );
            }
            say(
                "✕ close the hunt and keep talking".into(),
                BORDER_FOCUSED(),
                Some(("relay-end", json!({}))),
            );
        }
        State::Finished => {
            say(String::new(), TEXT(), None);
            let said = app
                .messages
                .iter()
                .rev()
                .find(|m| m.role == "Assistant")
                .filter(|_| run.steps[2].is_some())
                .and_then(|m| relay::verdict(&m.text));
            say(
                match said {
                    Some(said) => format!(
                        "✓ Relay finished · {} says {said} (an opinion, not a check)",
                        run.who()
                    ),
                    None => "✓ Relay finished".into(),
                },
                GOOD(),
                None,
            );
            if run.steps[2].is_some() {
                say(
                    format!(
                        "↻ {} fixes what the review found, then review again",
                        run.steps[1].as_deref().unwrap_or("The builder")
                    ),
                    ACCENT(),
                    Some(("relay-fix", json!({}))),
                );
            }
            say(
                "✕ close the relay and keep talking".into(),
                BORDER_FOCUSED(),
                Some(("relay-end", json!({}))),
            );
        }
        _ => {}
    }
}

pub(super) fn relay(frame: &mut Frame, app: &mut App, area: Rect) {
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(4),
        Constraint::Length(5),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .split(area);
    let kind = app.relay.kind;
    frame.render_widget(
        Paragraph::new(Line::styled(
            "RELAY",
            style(ACCENT()).add_modifier(Modifier::BOLD),
        )),
        rows[0],
    );
    let choose = |hunt: bool| Hit::Manage("relay-kind".into(), json!({"hunt":hunt}));
    let head = Rect::new(rows[0].x + 6, rows[0].y, rows[0].width.saturating_sub(6), 1);
    tabs(
        frame,
        app,
        head,
        vec![
            ("Build something".into(), kind == Kind::Build, choose(false)),
            ("Hunt for holes".into(), kind == Kind::Hunt, choose(true)),
        ],
    );
    if app.relay.focus == 4 && !app.nav_focus {
        let at = head.x + if kind == Kind::Build { 0 } else { 18 };
        let buf = frame.buffer_mut();
        for x in at..(at + 17 - u16::from(kind == Kind::Hunt)).min(head.right()) {
            buf[(x, head.y)].set_style(Style::default().add_modifier(Modifier::UNDERLINED));
        }
    }
    let about = "Click a step to choose who takes it.";
    if head.width > 36 + about.width() as u16 {
        let rest = Rect::new(head.x + 36, head.y, head.width - 36, 1);
        frame.render_widget(Paragraph::new(line(about, MUTED())), rest);
    }
    let picks = app.relay_picks();
    let cells = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(3),
        Constraint::Fill(1),
        Constraint::Length(3),
        Constraint::Fill(1),
    ])
    .split(rows[1]);
    for (step, pick) in picks.iter().enumerate() {
        let on = app.relay.focus == step && !app.nav_focus;
        let note = match (step, pick) {
            (_, None) => "skipped",
            (step, _) if step == kind.writes() => "may change files",
            _ => "only reads",
        };
        let rect = cells[step * 2];
        let who = pick.clone().unwrap_or_else(|| {
            if app.config.profiles.is_empty() {
                "add a source"
            } else {
                "nobody"
            }
            .into()
        });
        tile(
            frame,
            app,
            rect,
            (
                if pick.is_some() { "◆" } else { "◇" },
                if pick.is_some() { ACCENT() } else { MUTED() },
            ),
            kind.steps()[step],
            [
                (&who, if pick.is_some() { TEXT() } else { MUTED() }),
                (note, MUTED()),
            ],
            Hit::Manage("relay-pick".into(), json!({"step":step})),
        );
        if on {
            let buf = frame.buffer_mut();
            for x in rect.left()..rect.right() {
                buf[(x, rect.top())].set_fg(BORDER_FOCUSED());
                buf[(x, rect.bottom() - 1)].set_fg(BORDER_FOCUSED());
            }
        }
        if step < 2 {
            frame.render_widget(
                Paragraph::new("\n━━▸").style(style(BORDER_FOCUSED())),
                cells[step * 2 + 1],
            );
        }
    }
    let typing = app.relay.focus == 3 && !app.nav_focus;
    frame.render_widget(
        block(
            match kind {
                Kind::Build => " What do you want done? · Enter starts ",
                Kind::Hunt => " Where should it look first? May stay empty · Enter starts ",
            },
            typing,
        ),
        rows[2],
    );
    editor(
        frame,
        inset(rows[2], 1, 1),
        &app.relay_editor,
        true,
        typing && app.dialog.is_none(),
    );
    app.hits
        .push((rows[2], Hit::Manage("relay-focus".into(), json!({}))));
    let mut help = String::from(match kind {
        Kind::Build => {
            "Each step starts fresh with the transcript so far. Planning and reviewing only read; building asks the way your project's access mode says. Undo covers what the builder changed. Every step counts against its source's own plan or key."
        }
        Kind::Hunt => {
            "One source looks for security mistakes, a second tries to prove each one wrong. Both only read. What they say is a claim until you or a check confirms it, and lands on Red team. Fixing is off until you choose who does it. Every step counts against its source's own plan or key."
        }
    });
    if kind == Kind::Build && app.conversation_open() {
        help.insert_str(0, "The open conversation goes along. ");
    }
    frame.render_widget(
        Paragraph::new(help)
            .wrap(Wrap { trim: false })
            .style(style(MUTED())),
        inset(rows[3], 1, 0),
    );
    let room = Rect::new(
        rows[3].x + 1,
        rows[3].y + 5,
        rows[3].width.saturating_sub(2),
        rows[3].height.saturating_sub(5),
    );
    if room.height >= 5 && app.relay_editor.text.is_empty() {
        let mut lines = vec![line("Examples · click one to start with it", ACCENT())];
        let examples = match kind {
            Kind::Build => [
                "Find a bug in this project, fix it and add a check for it.",
                "Add a small feature I describe, with its test.",
                "Make the slowest part of this project faster, and show the numbers.",
                "Rewrite the README so a newcomer can start in five minutes.",
            ],
            Kind::Hunt => [
                "What can someone do who is not signed in?",
                "Files, paths and names that come from outside.",
                "What happens with text a user or a web page wrote?",
                "Who may read or change someone else's data?",
            ],
        };
        for (n, text) in examples.into_iter().enumerate() {
            lines.push(line(fit(&format!("• {text}"), room.width as usize), TEXT()));
            app.hits.push((
                Rect::new(room.x, room.y + 1 + n as u16, room.width, 1),
                Hit::Manage("relay-example".into(), json!({"text":text})),
            ));
        }
        frame.render_widget(Paragraph::new(lines), room);
    }
    let mut actions = vec![(
        "Start".to_owned(),
        Hit::Manage("relay-start".into(), json!({})),
    )];
    if let Some(run) = &app.relay.run {
        let which = if run.state == State::Finished {
            "last"
        } else {
            "running"
        };
        actions.push((format!("Show the {which} one"), Hit::Nav(Page::Chat)));
        actions.push(("End it".into(), Hit::Manage("relay-end".into(), json!({}))));
    }
    actions.push(("Council".into(), Hit::Button("council")));
    actions.push(("Add sources".into(), Hit::Nav(Page::Connections)));
    chips(frame, app, rows[4], actions);
}

/// What a turn changed: a heading, one row per file, then undo or redo.
fn turn_card(
    turn: &crate::turns::Turn,
    width: usize,
    rows: &mut Vec<(Line<'static>, Option<Hit>)>,
) {
    rows.push((Line::default(), None));
    if let Some(problem) = &turn.problem {
        rows.push((
            line(
                fit(&format!("± No undo for this turn: {problem}"), width),
                WARN(),
            ),
            None,
        ));
        return;
    }
    let (added, removed) = turn.totals();
    let act = |name: &str| Hit::Manage(name.into(), json!({"turn":turn.id}));
    let count = turn.files.len();
    if count > 0 {
        rows.push((
            Line::from(vec![
                Span::styled("± ", style(ACCENT2())),
                Span::styled(
                    format!("{count} file{} ", if count == 1 { "" } else { "s" }),
                    style(TEXT()).add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!("+{added} "), style(GOOD())),
                Span::styled(format!("−{removed}"), style(BAD())),
                Span::styled(
                    if turn.undone {
                        " · undone"
                    } else {
                        " · review all"
                    },
                    style(MUTED()),
                ),
            ]),
            Some(act("turn-review")),
        ));
    }
    if turn.against_review && !turn.undone {
        rows.push((
            line(
                fit(
                    "! These files changed although access is Review only.",
                    width,
                ),
                BAD(),
            ),
            None,
        ));
    }
    for file in turn.files.iter().take(8) {
        let (glyph, color) = match file.kind.as_str() {
            "new" => ("+", GOOD()),
            "deleted" => ("−", BAD()),
            _ => ("~", WARN()),
        };
        let counts = match file.kind.as_str() {
            "permissions" => "permissions".into(),
            _ => format!("+{} −{}", file.added, file.removed),
        };
        let path = fit(&file.path, width.saturating_sub(counts.width() + 6));
        rows.push((
            Line::from(vec![
                Span::styled(format!("  {glyph} "), style(color)),
                Span::styled(
                    path,
                    if turn.undone {
                        style(MUTED()).add_modifier(Modifier::CROSSED_OUT)
                    } else {
                        style(TEXT())
                    },
                ),
                Span::styled(format!("  {counts}"), style(MUTED())),
            ]),
            Some(Hit::Manage(
                "turn-file".into(),
                json!({"turn":turn.id,"path":file.path}),
            )),
        ));
    }
    if count > 8 {
        rows.push((
            line(format!("    and {} more", count - 8), MUTED()),
            Some(act("turn-review")),
        ));
    }
    if !turn.unrestorable.is_empty() {
        rows.push((
            line(
                fit(
                    &format!(
                        "  Also changed, but Alt cannot undo it: {}",
                        turn.unrestorable.join(", ")
                    ),
                    width,
                ),
                WARN(),
            ),
            None,
        ));
    }
    if count > 0 && !turn.undone {
        rows.push((
            line("▷ run this project's checks", BORDER_FOCUSED()),
            Some(Hit::Button("task-check")),
        ));
    }
    if count > 0 {
        rows.push(if turn.undone {
            (
                line("↷ redo these changes", BORDER_FOCUSED()),
                Some(act("turn-redo")),
            )
        } else {
            (
                line("↶ undo this turn", BORDER_FOCUSED()),
                Some(act("turn-undo")),
            )
        });
    }
}

pub(super) fn conversation(frame: &mut Frame, app: &mut App, area: Rect) {
    let focused = !app.tools_focus && !app.nav_focus;
    let title = app
        .session
        .as_ref()
        .map(|s| format!(" Conversation · {} ", fit(&s.profile_name, 30)))
        .unwrap_or_else(|| " Conversation ".into());
    frame.render_widget(block(title, focused), area);
    let mut inner = Rect::new(
        area.x + 2,
        area.y + 1,
        area.width.saturating_sub(4),
        area.height.saturating_sub(2),
    );
    if inner.width < 8 || inner.height == 0 {
        return;
    }
    if app.relay.run.is_some() && inner.height > 4 {
        track(frame, app, Rect::new(inner.x, inner.y, inner.width, 1));
        inner.y += 1;
        inner.height -= 1;
    }
    let width = inner.width as usize;
    let th = theme::cur();
    type Laid = (Line<'static>, Option<Hit>);
    let mut rows: Vec<Laid> = Vec::new();
    if app.messages.is_empty() {
        for (text, color) in [
            ("What would you like to make or figure out?", TEXT()),
            ("", TEXT()),
            ("Examples · click one to start with it", ACCENT()),
        ] {
            rows.push((line(text, color), None));
        }
        for text in [
            "Explain how this project works.",
            "Add a settings screen with a dark theme.",
            "Help me understand and fix this error.",
            "Run the checks and explain any failures.",
        ] {
            rows.push((
                line(format!("• {text}"), MUTED()),
                Some(Hit::Manage("compose".into(), json!({"text":text}))),
            ));
        }
        rows.push((line("", TEXT()), None));
        rows.push((
            line(
                if app.config.profiles.is_empty() {
                    "No source yet. Click here to open the Switchboard."
                } else {
                    "Your first message connects the selected source."
                },
                MUTED(),
            ),
            app.config
                .profiles
                .is_empty()
                .then_some(Hit::Nav(Page::Connections)),
        ));
    }
    let newest = app.messages.len().saturating_sub(1);
    let reveal = app
        .messages
        .back()
        .filter(|m| m.role == "Assistant")
        .map(|m| {
            let len = m.text.chars().count();
            (len, app.motion.reveal(newest, len, app.busy))
        });
    let latest_answer = app.messages.iter().rposition(|m| m.role == "Assistant");
    for (index, message) in app.messages.iter().enumerate() {
        let badge = match message.role {
            "You" => ACCENT2(),
            "Notice" => WARN(),
            "Thinking" => MUTED(),
            "Verification" => GOOD(),
            _ => ACCENT(),
        };
        if message.role == "Changes" {
            if let Some(turn) = app.turns.get(&message.text) {
                turn_card(turn, width, &mut rows);
            }
            continue;
        }
        // Asides take one line until opened, so the answer stays in view.
        if matches!(message.role, "Thinking" | "Verification") {
            let open = app.expanded.contains(&index);
            let mark = if open { "▾" } else { "▸" };
            let label = if message.role == "Thinking" {
                let words = message.text.split_whitespace().count();
                Line::styled(
                    format!("{mark} thinking · {words} words"),
                    style(MUTED()).add_modifier(Modifier::ITALIC),
                )
            } else {
                let first = message.text.split(". ").next().unwrap_or_default();
                Line::styled(fit(&format!("{mark} {first}"), width), style(GOOD()))
            };
            rows.push((
                label,
                Some(Hit::Manage("expand".into(), json!({"index":index}))),
            ));
            if open {
                rows.extend(
                    app.layout_cache
                        .get(&message.text, width, false, MUTED(), &th)
                        .iter()
                        .map(|r| (r.line.clone(), None)),
                );
            }
            continue;
        }
        rows.push((Line::default(), None));
        let name = match message.role {
            "Assistant" if !message.author.is_empty() => message.author.to_uppercase(),
            role => role.to_uppercase(),
        };
        rows.push((
            Line::from(vec![
                Span::styled(format!("{} ", th.led_on), style(badge)),
                Span::styled(
                    format!("{} ", fit(&name, width.saturating_sub(4))),
                    style(badge).add_modifier(Modifier::BOLD),
                ),
            ]),
            None,
        ));
        let partial = reveal
            .filter(|(len, shown)| index == newest && shown < len)
            .map(|(_, shown)| message.text.chars().take(shown).collect::<String>());
        let markdown = message.role == "Assistant";
        let fresh;
        let laid: &[markdown::Row] = match &partial {
            // A growing reply changes every frame; caching it would only churn.
            Some(text) => {
                fresh = markdown::render(text, width, TEXT(), &th);
                &fresh
            }
            None => app
                .layout_cache
                .get(&message.text, width, markdown, TEXT(), &th),
        };
        rows.extend(laid.iter().map(|r| {
            (
                r.line.clone(),
                r.copy
                    .as_ref()
                    .map(|c| Hit::Manage("copy".into(), json!({"text":&**c}))),
            )
        }));
        if partial.is_some() || (index == newest && app.busy && markdown) {
            // A soft cursor rides the end of a reply that is still arriving.
            match rows.last_mut() {
                Some((last, _)) if last.width() < width => {
                    last.spans.push(Span::styled("▍", style(ACCENT())))
                }
                _ => rows.push((line("▍", ACCENT()), None)),
            }
        } else if message.role == "You" || Some(index) == latest_answer {
            // One quiet action per row keeps every one a full-width target.
            let state = json!({"index":index});
            let (label, action) = if message.role == "You" {
                ("↺ edit and resend", "message-reuse")
            } else {
                ("▪ copy answer", "message-copy")
            };
            rows.push((
                Line::styled(label, style(BORDER_FOCUSED()).add_modifier(Modifier::DIM)),
                Some(Hit::Manage(action.into(), state)),
            ));
        }
    }
    if !app.plan.is_empty() {
        let open = app.busy || app.expanded.contains(&usize::MAX);
        let done = app.plan.iter().filter(|(s, _)| s == "completed").count();
        rows.push((
            Line::styled(
                format!(
                    "{} plan · {done} of {} done",
                    if open { "▾" } else { "▸" },
                    app.plan.len()
                ),
                style(ACCENT2()),
            ),
            Some(Hit::Manage("expand".into(), json!({"index":usize::MAX}))),
        ));
        for (status, step) in app.plan.iter().filter(|_| open) {
            let (glyph, color) = match status.as_str() {
                "completed" => ("☑", GOOD()),
                "in_progress" => ("◐", WARN()),
                _ => ("☐", MUTED()),
            };
            for (n, row) in markdown::plain(step, width.saturating_sub(2), TEXT())
                .into_iter()
                .enumerate()
            {
                let mut spans = vec![Span::styled(
                    if n == 0 {
                        format!("{glyph} ")
                    } else {
                        "  ".into()
                    },
                    style(color),
                )];
                spans.extend(row.line.spans);
                rows.push((Line::from(spans), None));
            }
        }
    }
    if let Some(run) = &app.relay.run {
        relay_card(app, run, width, &mut rows);
    }
    if let Some(waiting) = &app.pending_prompt
        && !app.relay_working()
    {
        let back = || Some(Hit::Manage("unqueue".into(), json!({})));
        let first = waiting.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
        rows.push((line("", TEXT()), None));
        rows.push((
            line(fit(&format!("◷ next in line · {first}"), width), ACCENT2()),
            back(),
        ));
        rows.push((
            line("  click to take it back, or keep typing", MUTED()),
            back(),
        ));
    }
    if let Some(stopped) = app.limit.as_ref().filter(|_| !app.busy) {
        let when = stopped
            .limit
            .resets
            .as_ref()
            .map_or(String::new(), |r| format!(" · resets {r}"));
        let open = || Some(Hit::Manage("limit-open".into(), json!({})));
        rows.push((Line::default(), None));
        rows.push((
            Line::styled(
                fit(
                    &format!("◔ {} · {}{when}", stopped.source, stopped.limit.label()),
                    width,
                ),
                style(WARN()).add_modifier(Modifier::BOLD),
            ),
            open(),
        ));
        rows.push((
            line(
                fit(
                    "→ continue with another source; your message is kept",
                    width,
                ),
                ACCENT(),
            ),
            open(),
        ));
    }
    if app.busy {
        rows.push((Line::default(), None));
        let agent = app
            .session
            .as_ref()
            .is_some_and(|s| s.profile.provider == crate::config::Provider::Agent);
        let activity = if !app.permissions.is_empty() {
            "Waiting for your tool approval".into()
        } else if agent {
            app.tools
                .iter()
                .rev()
                .find(|t| t.status == "in_progress" || t.status == "pending")
                .map_or_else(|| "Thinking".to_owned(), |t| t.title.clone())
        } else {
            app.inference_status
                .as_ref()
                .map(|s| s.stage.label())
                .unwrap_or("Preparing saved task and source context")
                .to_owned()
        };
        rows.push((
            Line::styled(
                fit(
                    &format!(
                        "{} Working · {}s · {activity}",
                        th.spinner[motion::spin(th.spinner.len())],
                        app.turn_started.map(|s| s.elapsed().as_secs()).unwrap_or(0),
                    ),
                    width,
                ),
                style(WARN()),
            ),
            None,
        ));
    }
    if let Some(s) = &app.inference_status {
        let limit = |n: Option<u32>| n.map_or("no limit".to_owned(), |v| v.to_string());
        for text in [
            format!(
                "Calls left: {} · generated tokens left: {}",
                limit(s.remaining_requests),
                limit(s.remaining_generated_tokens)
            ),
            format!(
                "Prompt: {} / {} · output reserve: {}",
                s.input_tokens
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "unknown".into()),
                s.input_allowance,
                app.session
                    .as_ref()
                    .map(|session| session
                        .profile
                        .context_tokens
                        .saturating_sub(s.input_allowance))
                    .unwrap_or(s.output_allowance)
            ),
        ] {
            rows.push((line(fit(&text, width), MUTED()), None));
        }
    }
    let view = inner.height as usize;
    let bottom = rows.len().saturating_sub(view);
    app.chat_scroll = app.chat_scroll.min(bottom.min(u16::MAX as usize) as u16);
    let top = bottom - app.chat_scroll as usize;
    let total = rows.len();
    for (y, (text, hit)) in rows.into_iter().skip(top).take(view).enumerate() {
        let rect = Rect::new(inner.x, inner.y + y as u16, inner.width, 1);
        frame.render_widget(Paragraph::new(text), rect);
        if let Some(hit) = hit {
            app.hits.push((rect, hit));
        }
    }
    if bottom > 0 {
        let track = area.height.saturating_sub(2) as usize;
        let size = (view * track / total).clamp(1, track);
        let at = (top * (track - size)).checked_div(bottom).unwrap_or(0);
        let buf = frame.buffer_mut();
        for y in at..at + size {
            buf[(area.right() - 1, area.y + 1 + y as u16)]
                .set_char('┃')
                .set_fg(ACCENT());
        }
        app.hits.push((
            Rect::new(area.right() - 1, area.y + 1, 1, track as u16),
            Hit::Manage(
                "chat-scrollbar".into(),
                json!({"top":area.y+1,"track":track,"bottom":bottom}),
            ),
        ));
        if app.chat_scroll > 0 {
            let label = " ↓ newest ";
            let rect = Rect::new(
                area.right().saturating_sub(13),
                area.bottom() - 1,
                label.chars().count() as u16,
                1,
            );
            frame.render_widget(
                Paragraph::new(label).style(Style::default().bg(SELECT()).fg(ACCENT())),
                rect,
            );
            app.hits
                .push((rect, Hit::Manage("chat-bottom".into(), json!({}))));
        }
    }
}

/// Laid-out finished messages, so a long conversation does not re-wrap 60 times
/// a second. Entries unused for a while are dropped.
#[derive(Default)]
pub struct LayoutCache {
    rows: std::collections::HashMap<u64, (u64, Vec<markdown::Row>)>,
    turn: u64,
}
impl LayoutCache {
    pub fn get(
        &mut self,
        text: &str,
        width: usize,
        markdown: bool,
        color: Color,
        th: &theme::Theme,
    ) -> &[markdown::Row] {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::hash::DefaultHasher::new();
        (text, width, markdown, th.name).hash(&mut hasher);
        format!("{color:?}").hash(&mut hasher);
        let key = hasher.finish();
        self.turn += 1;
        let turn = self.turn;
        if self.rows.len() > 600 {
            self.rows.retain(|_, (used, _)| *used + 300 > turn);
        }
        let entry = self.rows.entry(key).or_insert_with(|| {
            (
                turn,
                if markdown {
                    markdown::render(text, width, color, th)
                } else {
                    markdown::plain(text, width, color)
                },
            )
        });
        entry.0 = turn;
        &entry.1
    }
}
