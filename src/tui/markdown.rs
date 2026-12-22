//! Markdown for conversations, laid out one entry per terminal row.
//!
//! Doing the wrapping here, instead of in the widget, means every row is known
//! before drawing: scrolling is exact and any row can be a click target. Text is
//! never dropped; unfinished markup in a streaming reply shows as typed.
use super::theme::Theme;
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    pub line: Line<'static>,
    /// Clicking this row copies the text.
    pub copy: Option<std::rc::Rc<str>>,
}
impl Row {
    fn new(line: Line<'static>) -> Self {
        Self { line, copy: None }
    }
}

/// Break styled words into rows of `width`, repeating `indent` on later rows.
fn wrap(
    spans: Vec<(String, Style)>,
    width: usize,
    first: &[Span<'static>],
    rest: &[Span<'static>],
) -> Vec<Row> {
    let measure = |spans: &[Span]| spans.iter().map(|s| s.content.width()).sum::<usize>();
    let width = width.max(8);
    let mut rows = Vec::new();
    let mut current: Vec<Span<'static>> = first.to_vec();
    let mut used = measure(first);
    let mut empty = true;
    let mut flush = |current: &mut Vec<Span<'static>>, used: &mut usize, empty: &mut bool| {
        rows.push(Row::new(Line::from(std::mem::replace(
            current,
            rest.to_vec(),
        ))));
        *used = measure(rest);
        *empty = true;
    };
    for (text, style) in spans {
        for word in text.split_word_bounds() {
            let w = word.width();
            if word.trim().is_empty() {
                if empty || used + w > width {
                    continue;
                }
            } else if used + w > width && !empty {
                flush(&mut current, &mut used, &mut empty);
            }
            if used + w > width {
                // One word longer than a row: a path, URL or CJK run.
                for piece in word.graphemes(true) {
                    let p = piece.width();
                    if used + p > width && !empty {
                        flush(&mut current, &mut used, &mut empty);
                    }
                    push(&mut current, piece, style);
                    used += p;
                    empty = false;
                }
                continue;
            }
            push(&mut current, word, style);
            used += w;
            empty = false;
        }
    }
    flush(&mut current, &mut used, &mut empty);
    rows
}
fn push(spans: &mut Vec<Span<'static>>, text: &str, style: Style) {
    match spans.last_mut() {
        Some(last) if last.style == style => last.content.to_mut().push_str(text),
        _ => spans.push(Span::styled(text.to_owned(), style)),
    }
}

/// Bold, italic, strikethrough, inline code and links.
fn inline(text: &str, base: Style, th: &Theme) -> Vec<(String, Style)> {
    let mut out: Vec<(String, Style)> = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    let mut before = ' ';
    while let Some(c) = rest.chars().next() {
        let closed = |mark: &str| -> Option<(&str, &str)> {
            let inner = rest.strip_prefix(mark)?;
            let end = inner.find(mark)?;
            (end > 0 && !inner.starts_with(' ') && !inner[..end].ends_with(' '))
                .then(|| (&inner[..end], &inner[end + mark.len()..]))
        };
        let found = if c == '`' {
            closed("`").map(|(body, after)| {
                (
                    vec![(body.to_owned(), base.fg(th.accent2).bg(th.select))],
                    after,
                )
            })
        } else if c == '*' && rest.starts_with("**") {
            closed("**")
                .map(|(body, after)| (inline(body, base.add_modifier(Modifier::BOLD), th), after))
        } else if c == '~' && rest.starts_with("~~") {
            closed("~~").map(|(body, after)| {
                (
                    inline(body, base.add_modifier(Modifier::CROSSED_OUT), th),
                    after,
                )
            })
        } else if (c == '*' || c == '_') && !before.is_alphanumeric() {
            closed(if c == '*' { "*" } else { "_" })
                .filter(|(_, after)| !after.starts_with(char::is_alphanumeric))
                .map(|(body, after)| (inline(body, base.add_modifier(Modifier::ITALIC), th), after))
        } else if c == '[' {
            rest[1..].split_once("](").and_then(|(label, tail)| {
                let end = tail.find(')')?;
                (!label.contains('\n') && !label.contains('[')).then(|| {
                    let mut spans = vec![(
                        label.to_owned(),
                        base.fg(th.accent).add_modifier(Modifier::UNDERLINED),
                    )];
                    // Show where a link goes; text alone can mislead.
                    let url = &tail[..end];
                    if url != label && !url.is_empty() {
                        spans.push((format!(" ({url})"), base.fg(th.muted)));
                    }
                    (spans, &tail[end + 1..])
                })
            })
        } else {
            None
        };
        if let Some((spans, after)) = found {
            if !plain.is_empty() {
                out.push((std::mem::take(&mut plain), base));
            }
            out.extend(spans);
            rest = after;
            before = 'x';
        } else {
            plain.push(c);
            before = c;
            rest = &rest[c.len_utf8()..];
        }
    }
    if !plain.is_empty() {
        out.push((plain, base));
    }
    out
}

const KEYWORDS: &[&str] = &[
    "as",
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "def",
    "do",
    "elif",
    "else",
    "enum",
    "except",
    "export",
    "extends",
    "false",
    "finally",
    "fn",
    "for",
    "from",
    "func",
    "function",
    "go",
    "if",
    "impl",
    "import",
    "in",
    "interface",
    "is",
    "let",
    "loop",
    "match",
    "mod",
    "mut",
    "new",
    "nil",
    "None",
    "not",
    "null",
    "or",
    "and",
    "package",
    "pass",
    "pub",
    "raise",
    "return",
    "self",
    "static",
    "struct",
    "super",
    "switch",
    "this",
    "throw",
    "trait",
    "true",
    "True",
    "False",
    "try",
    "type",
    "undefined",
    "use",
    "var",
    "where",
    "while",
    "with",
    "yield",
    "select",
    "insert",
    "update",
    "delete",
    "create",
    "table",
    "then",
    "fi",
    "done",
    "echo",
    "end",
];

/// Light, language-neutral colouring: comments, strings, numbers, keywords.
pub fn highlight(text: &str, lang: &str, th: &Theme) -> Vec<(String, Style)> {
    let base = Style::default().fg(th.text);
    if lang == "diff" || lang == "patch" {
        let color = match text.chars().next() {
            Some('+') => th.good,
            Some('-') => th.bad,
            Some('@') => th.accent2,
            _ => th.text,
        };
        return vec![(text.to_owned(), base.fg(color))];
    }
    if matches!(lang, "" | "text" | "txt" | "output" | "console") {
        return vec![(text.to_owned(), base)];
    }
    let hash = matches!(
        lang,
        "py" | "python"
            | "sh"
            | "bash"
            | "zsh"
            | "shell"
            | "toml"
            | "yaml"
            | "yml"
            | "ruby"
            | "rb"
            | "dockerfile"
            | "make"
            | "perl"
            | "r"
    );
    let dash = matches!(lang, "sql" | "lua" | "haskell" | "hs");
    let mut out = Vec::new();
    let mut chars = text.char_indices().peekable();
    let mut add = |piece: &str, style: Style| {
        if let Some((last, s)) = out.last_mut() as Option<&mut (String, Style)>
            && *s == style
        {
            last.push_str(piece);
        } else {
            out.push((piece.to_owned(), style));
        }
    };
    while let Some((start, c)) = chars.next() {
        let tail = &text[start..];
        if (hash && c == '#')
            || (!hash && tail.starts_with("//"))
            || (dash && tail.starts_with("--"))
        {
            add(tail, base.fg(th.muted).add_modifier(Modifier::ITALIC));
            break;
        }
        if c == '"' || c == '\'' || c == '`' {
            let mut end = text.len();
            let mut escaped = false;
            let mut closed = false;
            let mut probe = chars.clone();
            for (i, n) in probe.by_ref() {
                if escaped {
                    escaped = false;
                } else if n == '\\' {
                    escaped = true;
                } else if n == c {
                    end = i + n.len_utf8();
                    closed = true;
                    break;
                }
            }
            // An apostrophe or a Rust lifetime is not a string.
            if closed || c != '\'' {
                add(&text[start..end], base.fg(th.good));
                chars = probe;
                continue;
            }
        }
        if c.is_alphanumeric() || c == '_' {
            let mut end = start + c.len_utf8();
            while let Some((i, n)) = chars.peek().copied() {
                if !(n.is_alphanumeric() || n == '_') {
                    break;
                }
                end = i + n.len_utf8();
                chars.next();
            }
            let word = &text[start..end];
            let style = if c.is_ascii_digit() {
                base.fg(th.warn)
            } else if KEYWORDS.contains(&word)
                || (lang == "sql" && KEYWORDS.contains(&word.to_lowercase().as_str()))
            {
                base.fg(th.accent2)
            } else if text[end..].starts_with('(') {
                base.fg(th.accent)
            } else {
                base
            };
            add(word, style);
            continue;
        }
        add(&text[start..start + c.len_utf8()], base);
    }
    out
}

fn code_block(lang: &str, body: &[&str], width: usize, th: &Theme, out: &mut Vec<Row>) {
    let edge = Style::default().fg(th.border).bg(th.panel);
    let copy: std::rc::Rc<str> = body.join("\n").into();
    let button = "▪ copy ";
    let label = if lang.is_empty() { "code" } else { lang };
    let label = if label.width() + button.width() + 5 > width {
        ""
    } else {
        label
    };
    let fill = width.saturating_sub(label.width() + button.width() + 4);
    out.push(Row {
        line: Line::from(vec![
            Span::styled("╭ ", edge),
            Span::styled(
                format!("{label} "),
                Style::default().fg(th.muted).add_modifier(Modifier::BOLD),
            ),
            Span::styled("─".repeat(fill), edge),
            Span::styled(format!(" {button}"), Style::default().fg(th.accent)),
        ]),
        copy: Some(copy.clone()),
    });
    let left = [Span::styled("│ ", edge)];
    let next = [Span::styled("│ ↪ ", edge)];
    for text in body {
        let text = text.replace('\t', "    ");
        let spans = highlight(&text, lang, th);
        // Code keeps its spaces: wrap by character, not by word.
        let mut row: Vec<Span<'static>> = left.to_vec();
        let mut used = 2;
        for (piece, style) in spans {
            for g in piece.graphemes(true) {
                let w = g.width();
                if used + w > width.max(8) {
                    out.push(Row {
                        line: Line::from(std::mem::replace(&mut row, next.to_vec())),
                        copy: None,
                    });
                    used = 4;
                }
                push(&mut row, g, style);
                used += w;
            }
        }
        out.push(Row::new(Line::from(row)));
    }
    out.push(Row::new(Line::styled(
        format!("╰{}", "─".repeat(width.saturating_sub(1))),
        edge,
    )));
}

fn cells(line: &str) -> Vec<String> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(|c| c.trim().to_owned())
        .collect()
}
fn separator(line: &str) -> bool {
    line.contains('-')
        && line.contains('|')
        && line
            .chars()
            .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}
fn table(lines: &[&str], width: usize, th: &Theme, out: &mut Vec<Row>) {
    let rows: Vec<Vec<String>> = lines
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != 1)
        .map(|(_, l)| cells(l))
        .collect();
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let plain = |cell: &str| {
        inline(cell, Style::default(), th)
            .iter()
            .map(|(t, _)| t.width())
            .sum::<usize>()
    };
    let mut widths: Vec<usize> = (0..columns)
        .map(|c| {
            rows.iter()
                .filter_map(|r| r.get(c))
                .map(|cell| plain(cell))
                .max()
                .unwrap_or(1)
                .max(1)
        })
        .collect();
    let room = width.saturating_sub(3 * (columns - 1)).max(columns * 4);
    while widths.iter().sum::<usize>() > room {
        let widest = (0..columns).max_by_key(|i| widths[*i]).unwrap_or(0);
        if widths[widest] <= 4 {
            break;
        }
        widths[widest] -= 1;
    }
    for (index, row) in rows.iter().enumerate() {
        let base = if index == 0 {
            Style::default().fg(th.accent).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(th.text)
        };
        let wrapped: Vec<Vec<Row>> = (0..columns)
            .map(|c| {
                let cell = row.get(c).map(String::as_str).unwrap_or_default();
                // `wrap` needs 8 columns; narrower cells wrap by the character.
                wrap_narrow(inline(cell, base, th), widths[c])
            })
            .collect();
        let height = wrapped.iter().map(Vec::len).max().unwrap_or(1);
        for y in 0..height {
            let mut spans = Vec::new();
            for (c, cell) in wrapped.iter().enumerate() {
                if c > 0 {
                    spans.push(Span::styled(" │ ", Style::default().fg(th.border)));
                }
                let line = cell.get(y).map(|r| r.line.clone()).unwrap_or_default();
                let used = line.width();
                spans.extend(line.spans);
                spans.push(Span::raw(" ".repeat(widths[c].saturating_sub(used))));
            }
            out.push(Row::new(Line::from(spans)));
        }
        if index == 0 {
            out.push(Row::new(Line::styled(
                widths
                    .iter()
                    .map(|w| "─".repeat(*w))
                    .collect::<Vec<_>>()
                    .join("─┼─"),
                Style::default().fg(th.border),
            )));
        }
    }
}
fn wrap_narrow(spans: Vec<(String, Style)>, width: usize) -> Vec<Row> {
    if width >= 8 {
        return wrap(spans, width, &[], &[]);
    }
    let mut rows = vec![Row::default()];
    let mut used = 0;
    for (text, style) in spans {
        for g in text.graphemes(true) {
            if used + g.width() > width.max(1) {
                rows.push(Row::default());
                used = 0;
            }
            push(&mut rows.last_mut().expect("row").line.spans, g, style);
            used += g.width();
        }
    }
    rows
}

pub fn render(text: &str, width: usize, base: Color, th: &Theme) -> Vec<Row> {
    let style = Style::default().fg(base);
    let mut out = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if let Some(fence) = ["```", "~~~"].into_iter().find(|f| trimmed.starts_with(f)) {
            let lang = trimmed
                .trim_start_matches(['`', '~'])
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_lowercase();
            let end = (i + 1..lines.len()).find(|n| {
                let l = lines[*n].trim();
                l.starts_with(fence) && l.trim_matches(['`', '~']).is_empty()
            });
            let stop = end.unwrap_or(lines.len());
            code_block(&lang, &lines[i + 1..stop], width, th, &mut out);
            i = stop + 1;
            continue;
        }
        if line.contains('|') && lines.get(i + 1).is_some_and(|l| separator(l)) {
            let end = (i + 2..lines.len())
                .find(|n| !lines[*n].contains('|'))
                .unwrap_or(lines.len());
            table(&lines[i..end], width, th, &mut out);
            i = end;
            continue;
        }
        i += 1;
        if trimmed.is_empty() {
            out.push(Row::default());
            continue;
        }
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            let head = Style::default()
                .fg(if hashes <= 2 { th.accent } else { th.accent2 })
                .add_modifier(Modifier::BOLD);
            out.extend(wrap(
                inline(trimmed[hashes..].trim(), head, th),
                width,
                &[],
                &[],
            ));
            continue;
        }
        if trimmed.len() >= 3
            && ["-", "*", "_"]
                .iter()
                .any(|m| trimmed.replace(' ', "").chars().all(|c| m.contains(c)))
        {
            out.push(Row::new(Line::styled(
                "─".repeat(width),
                Style::default().fg(th.border),
            )));
            continue;
        }
        if let Some(quote) = trimmed.strip_prefix('>') {
            let bar = [Span::styled("▎ ", Style::default().fg(th.accent2))];
            out.extend(wrap(
                inline(quote.trim_start(), Style::default().fg(th.muted), th),
                width,
                &bar,
                &bar,
            ));
            continue;
        }
        let pad = " ".repeat(indent.min(width / 3));
        let bullet = ["- ", "* ", "+ "]
            .iter()
            .find_map(|m| trimmed.strip_prefix(m))
            .map(|body| match body.get(..4) {
                Some("[ ] ") => ("☐ ".to_owned(), &body[4..]),
                Some("[x] " | "[X] ") => ("☑ ".to_owned(), &body[4..]),
                _ => ("• ".to_owned(), body),
            })
            .or_else(|| {
                let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
                let tail = &trimmed[digits..];
                ((1..=3).contains(&digits) && (tail.starts_with(". ") || tail.starts_with(") ")))
                    .then(|| (trimmed[..digits + 2].to_owned(), &tail[2..]))
            });
        if let Some((mark, body)) = bullet {
            let hang = " ".repeat(pad.len() + mark.width());
            out.extend(wrap(
                inline(body, style, th),
                width,
                &[
                    Span::raw(pad),
                    Span::styled(mark, Style::default().fg(th.accent)),
                ],
                &[Span::raw(hang)],
            ));
            continue;
        }
        let pad = [Span::raw(pad)];
        out.extend(wrap(inline(trimmed, style, th), width, &pad, &pad));
    }
    out
}

/// Plain wrapped text with the same row model, for messages the user typed.
pub fn plain(text: &str, width: usize, color: Color) -> Vec<Row> {
    text.lines()
        .flat_map(|l| {
            if l.trim().is_empty() {
                return vec![Row::default()];
            }
            let body = l.trim_start_matches(' ');
            let pad = [Span::raw(" ".repeat((l.len() - body.len()).min(width / 2)))];
            wrap(
                vec![(body.to_owned(), Style::default().fg(color))],
                width,
                &pad,
                &pad,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn show(text: &str, width: usize) -> Vec<String> {
        let th = super::super::theme::by_name("");
        render(text, width, Color::White, th)
            .into_iter()
            .map(|r| r.line.to_string())
            .collect()
    }

    #[test]
    fn markup_becomes_style_and_no_row_is_wider_than_the_page() {
        let text = "# Title\n\nSome **bold** and `code` and a [link](https://x.y) plus snake_case_name 2*3*4.\n\n- one two three four five six seven\n  1. nested\n> quoted\n\n| A | Much longer header |\n|---|---|\n| 1 | some long cell text here |\n\n```rust\nlet x = \"a string\"; // note\n```\nend 漢字漢字漢字漢字漢字漢字漢字漢字漢字漢字";
        for width in [12, 24, 40, 100] {
            for row in show(text, width) {
                assert!(row.width() <= width, "{width}: {row:?}");
            }
        }
        let rows = show(text, 100);
        assert_eq!(rows[0], "Title");
        assert_eq!(
            rows[2],
            "Some bold and code and a link (https://x.y) plus snake_case_name 2*3*4."
        );
        assert!(rows.iter().any(|r| r.contains("• one two")));
        assert!(rows.iter().any(|r| r.starts_with("▎ quoted")));
        assert!(rows.iter().any(|r| r.contains("╭ rust")));
    }

    #[test]
    fn code_is_copyable_exactly_even_while_unfinished() {
        let th = super::super::theme::by_name("");
        let rows = render("```py\n\tif x:\n    return '…'", 20, Color::White, th);
        let copy = rows.iter().find_map(|r| r.copy.clone()).unwrap();
        assert_eq!(&*copy, "\tif x:\n    return '…'");
        assert_eq!(show("a ** b ` c [d", 40), ["a ** b ` c [d"]);
        for odd in [
            "*", "**", "`", "[](", "|", "|\n|-", "```", "- ", "1. ", ">", "#",
        ] {
            show(odd, 10);
        }
    }

    #[test]
    fn highlighting_never_changes_the_text() {
        let th = super::super::theme::by_name("");
        for (lang, text) in [
            ("rust", "fn f<'a>(x: &'a str) -> u8 { b'\\'' } // é"),
            ("python", "print(\"it's\") # done"),
            ("sql", "SELECT 1 -- x"),
            ("diff", "+ added"),
            ("", "plain 'text"),
        ] {
            let joined: String = highlight(text, lang, th).into_iter().map(|p| p.0).collect();
            assert_eq!(joined, text);
        }
    }
}
