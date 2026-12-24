//! Views for the list of places and the Automations page. A child of `view`.
use super::board::fit;
use super::ops::heading;
use super::*;
use crate::tui::places::{PLACES, WAYS, rows};
use unicode_width::UnicodeWidthStr;

/// A mark beside a page: news, or nothing.
fn news(app: &App, page: Page) -> Option<String> {
    let unread = app.schedules_unread();
    (page == Page::Schedules && unread > 0).then(|| format!(" ●{unread}"))
}
/// The same for a closed place: that one of its pages has news.
fn place_news(app: &App, page: Page) -> Option<String> {
    let any = page.place().pages.iter().any(|p| news(app, *p).is_some());
    any.then(|| " ●".into())
}

/// Places in a row, and under it the pages of the open one.
pub(super) fn tabs(frame: &mut Frame, app: &mut App, area: Rect) {
    let wide = |label: &str| label.width() as u16 + 3;
    let th = theme::cur();
    let open = rows(app.page);
    let focus = app
        .nav_focus
        .then(|| open.get(app.nav_index).copied())
        .flatten();
    let here = app.page.place();
    let front: Vec<_> = PLACES.iter().map(|p| place_news(app, p.pages[0])).collect();
    let inside: Vec<_> = here.pages.iter().map(|p| news(app, *p)).collect();
    let mut tab = |frame: &mut Frame, x: &mut u16, y: u16, page: Page, label: String, on: bool| {
        let rect = Rect::new(*x, y, wide(&label), 1).intersection(area);
        if rect.width < 3 {
            return;
        }
        *x += rect.width;
        let lit = focus == Some(page);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(
                    format!("{} ", if on { th.pointer } else { ' ' }),
                    style(ACCENT2()),
                ),
                Span::styled(label, style(if on || lit { ACCENT() } else { MUTED() })),
            ]))
            .style(Style::default().bg(if lit { SELECT() } else { BG() })),
            rect,
        );
        app.hits.push((rect, Hit::Nav(page)));
    };
    let mut x = area.x;
    for (place, news) in PLACES.iter().zip(front) {
        let page = place.pages[0];
        let on = place.name == here.name;
        let news = news.filter(|_| !on).unwrap_or_default();
        let label = format!("{} {}{news}", page.digit().unwrap_or(' '), place.name);
        tab(frame, &mut x, area.y, page, label, on);
    }
    if here.pages.len() > 1 && area.height > 1 {
        let mut x = area.x;
        for (page, news) in here.pages.iter().zip(inside) {
            let label = format!("{}{}", page.short(), news.unwrap_or_default());
            tab(frame, &mut x, area.y + 1, *page, label, *page == app.page);
        }
    }
}

pub(super) fn side(frame: &mut Frame, app: &mut App, area: Rect) {
    let inner = inset(area, 1, 0);
    frame.render_widget(
        Block::default()
            .borders(Borders::RIGHT)
            .border_style(style(BORDER())),
        area,
    );
    let rows = rows(app.page);
    let th = theme::cur();
    // Room between places, not between a place and its own pages.
    let airy = inner.height as usize >= rows.len() + PLACES.len() + 6;
    let mut y = inner.y;
    for (i, page) in rows.iter().enumerate() {
        let first = page.first();
        if airy && first && i > 0 {
            y += 1;
        }
        if y >= inner.bottom() {
            break;
        }
        let rect = Rect::new(inner.x, y, inner.width.saturating_sub(1), 1);
        y += 1;
        let active = *page == app.page;
        let focused = app.nav_focus && app.nav_index == i;
        let lit = active || focused;
        let inside = first && page.place().name == app.page.place().name;
        let mark = if first && !inside {
            place_news(app, *page)
        } else {
            news(app, *page)
        };
        let color = match (lit, inside) {
            (true, _) => ACCENT(),
            (_, true) => TEXT(),
            _ => MUTED(),
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(
                    if active {
                        format!(" {} ", th.pointer)
                    } else {
                        "   ".into()
                    },
                    style(ACCENT()),
                ),
                Span::styled(
                    if first {
                        page.digit().unwrap_or(' ').to_string()
                    } else {
                        " ".into()
                    },
                    style(if lit { ACCENT2() } else { MUTED() }),
                ),
                Span::styled(
                    format!(" {}", page.name()),
                    style(color).add_modifier(if lit {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
                ),
                Span::styled(mark.unwrap_or_default(), style(WARN())),
            ]))
            .style(Style::default().bg(if lit { SELECT() } else { BG() })),
            rect,
        );
        app.hits.push((rect, Hit::Nav(*page)));
    }
    if inner.bottom() >= y + 6 {
        let start = inner.bottom().saturating_sub(5);
        let rect = Rect::new(inner.x, start, inner.width, 5);
        let mut facts = source_facts(app, inner.width as usize);
        facts.extend([
            line("Ctrl+P  Actions", MUTED()),
            line("F1      Help", MUTED()),
        ]);
        paragraph(frame, rect, facts);
        app.hits.push((
            Rect::new(rect.x, rect.y, rect.width, 3),
            Hit::Manage("usage-open".into(), serde_json::json!({})),
        ));
    }
}

/// Ways to put more than one source, or the clock, to work.
pub(super) fn automations(frame: &mut Frame, app: &mut App, area: Rect) {
    heading(
        frame,
        area,
        "AUTOMATIONS",
        "Put several sources to work, or let work start by itself.",
    );
    let count = WAYS.len() as u16;
    let room = area.height.saturating_sub(1);
    let height = if room >= count * 4 { 4 } else { 3 };
    for (i, (page, words)) in WAYS.iter().enumerate() {
        let y = area.y + 1 + u16::from(room > count * height) + i as u16 * height;
        if y + 2 > area.bottom() {
            break;
        }
        let rect = Rect::new(area.x, y, area.width.min(100), 2);
        let on = i == app.way && !app.nav_focus;
        let note = app.page_note(*page);
        let title = page.name();
        let width = rect.width as usize;
        let (note, color) = match note {
            Some((text, true)) => (text, WARN()),
            Some((text, false)) => (text, MUTED()),
            None => (String::new(), MUTED()),
        };
        let note = fit(&note, width.saturating_sub(title.width() + 8));
        let gap = width.saturating_sub(title.width() + note.width() + 5);
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(vec![
                    Span::styled(
                        format!(" {} ", if on { theme::cur().pointer } else { ' ' }),
                        style(ACCENT()),
                    ),
                    Span::styled(
                        title,
                        style(if on { ACCENT() } else { TEXT() }).add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(" ".repeat(gap)),
                    Span::styled(note, style(color)),
                ]),
                line(
                    format!("   {}", fit(words, width.saturating_sub(4))),
                    MUTED(),
                ),
            ])
            .style(Style::default().bg(if on { SELECT() } else { BG() })),
            rect,
        );
        app.hits.push((rect, Hit::Nav(*page)));
    }
}
