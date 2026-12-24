//! Just enough reading of JavaScript, TypeScript and Python to follow a value
//! from the browser to where it is used. It knows comments, strings and
//! brackets, not the language; where it is not sure it says nothing.
use regex::Regex;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    sync::LazyLock,
};

/// A source text twice, both as long as the original so places stay the same.
pub struct Code {
    /// Comments are spaces.
    pub text: String,
    /// What is inside quotes is spaces too, so brackets can be counted.
    pub bare: String,
}

fn blank(bytes: &mut [u8], range: Range<usize>) {
    for b in &mut bytes[range] {
        if *b != b'\n' {
            *b = b' ';
        }
    }
}

impl Code {
    pub fn new(source: &str, python: bool) -> Self {
        let bytes = source.as_bytes();
        let (mut text, mut bare) = (bytes.to_vec(), bytes.to_vec());
        let mut at = 0;
        // How deep each open `${` of a template is.
        let mut templates: Vec<usize> = Vec::new();
        let mut depth = 0usize;
        // The last character that was not a space, to tell a pattern from a division.
        let mut last = b'\n';
        while at < bytes.len() {
            let here = bytes[at];
            let next = bytes.get(at + 1).copied().unwrap_or(0);
            let line_end = |from: usize| {
                bytes[from..]
                    .iter()
                    .position(|b| *b == b'\n')
                    .map_or(bytes.len(), |n| from + n)
            };
            match here {
                b'/' if !python && next == b'/' && last != b':' => {
                    let end = line_end(at);
                    blank(&mut text, at..end);
                    blank(&mut bare, at..end);
                    at = end;
                    continue;
                }
                b'#' if python => {
                    let end = line_end(at);
                    blank(&mut text, at..end);
                    blank(&mut bare, at..end);
                    at = end;
                    continue;
                }
                b'/' if !python && next == b'*' => {
                    let end = source[at + 2..]
                        .find("*/")
                        .map_or(bytes.len(), |n| at + 2 + n + 2);
                    blank(&mut text, at..end);
                    blank(&mut bare, at..end);
                    at = end;
                    continue;
                }
                // A pattern can hold quotes and brackets.
                b'/' if !python && next != b'>' && b"(,=:[!&|?{};\n".contains(&last) => {
                    let end = line_end(at);
                    let (mut to, mut set) = (at + 1, false);
                    while to < end {
                        match bytes[to] {
                            b'\\' => to += 1,
                            b'[' => set = true,
                            b']' => set = false,
                            b'/' if !set => break,
                            _ => {}
                        }
                        to += 1;
                    }
                    if to < end {
                        blank(&mut bare, at + 1..to);
                        at = to;
                    }
                }
                b'"' | b'\'' => {
                    let quote = [here; 3];
                    if python && bytes[at..].starts_with(&quote) {
                        let mark = if here == b'"' { "\"\"\"" } else { "'''" };
                        let end = source[at + 3..]
                            .find(mark)
                            .map_or(bytes.len(), |n| at + 3 + n);
                        blank(&mut bare, at..end);
                        at = (end + 3).min(bytes.len());
                        last = here;
                        continue;
                    }
                    let mut to = at + 1;
                    while to < bytes.len() && bytes[to] != here && bytes[to] != b'\n' {
                        to += if bytes[to] == b'\\' { 2 } else { 1 };
                    }
                    let to = to.min(bytes.len());
                    blank(&mut bare, at + 1..to);
                    at = to;
                }
                b'`' if !python => {
                    let to = template(bytes, at + 1);
                    blank(&mut bare, at + 1..to.0);
                    at = to.0;
                    if to.1 {
                        templates.push(depth);
                        depth += 1;
                        at += 1;
                    }
                }
                b'{' | b'(' | b'[' => depth += 1,
                b'}' | b')' | b']' => {
                    depth = depth.saturating_sub(1);
                    if here == b'}' && templates.last() == Some(&depth) {
                        templates.pop();
                        let to = template(bytes, at + 1);
                        blank(&mut bare, at + 1..to.0);
                        at = to.0;
                        if to.1 {
                            templates.push(depth);
                            depth += 1;
                            at += 1;
                        }
                    }
                }
                _ => {}
            }
            if let Some(b) = bytes.get(at)
                && !b.is_ascii_whitespace()
            {
                last = *b;
            }
            at += 1;
        }
        let own = |bytes: Vec<u8>| {
            String::from_utf8(bytes)
                .unwrap_or_else(|odd| String::from_utf8_lossy(odd.as_bytes()).into_owned())
        };
        Self {
            text: own(text),
            bare: own(bare),
        }
    }
    /// Just after the bracket that closes the one at `open`.
    pub fn close(&self, open: usize) -> usize {
        close(&self.bare, open)
    }
    /// The end of the statement that `at` is in: a `;`, a bracket that closes
    /// what is around it, or a line that the next one does not carry on.
    pub fn statement(&self, at: usize) -> usize {
        let bytes = self.bare.as_bytes();
        let mut depth = 0usize;
        let mut to = at;
        while to < bytes.len() {
            match bytes[to] {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' if depth == 0 => return to,
                b')' | b']' | b'}' => depth -= 1,
                b';' if depth == 0 => return to,
                b'\n' if depth == 0 => {
                    let before = self.bare[at..to].trim_end().bytes().last();
                    let after = self.bare[to..].trim_start().bytes().next();
                    let goes_on = before.is_none_or(|b| b"=.,&|?:+(<>".contains(&b))
                        || after.is_some_and(|b| b".?:&|+)".contains(&b));
                    if !goes_on {
                        return to;
                    }
                }
                _ => {}
            }
            to += 1;
        }
        to
    }
    /// The value that begins at `at`: up to a comma or the end around it.
    pub fn value(&self, at: usize) -> usize {
        let bytes = self.bare.as_bytes();
        let mut depth = 0usize;
        for (to, b) in bytes.iter().enumerate().skip(at) {
            match b {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' if depth == 0 => return to,
                b')' | b']' | b'}' => depth -= 1,
                b',' | b';' if depth == 0 => return to,
                _ => {}
            }
        }
        bytes.len()
    }
    /// The part from `range`, as a source of its own.
    pub fn part(&self, range: Range<usize>) -> Self {
        Self {
            text: self.text[range.clone()].to_owned(),
            bare: self.bare[range].to_owned(),
        }
    }
}
/// Where a template's text stops, and whether that is at a `${`.
fn template(bytes: &[u8], from: usize) -> (usize, bool) {
    let mut at = from;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 1,
            b'`' => return (at, false),
            b'$' if bytes.get(at + 1) == Some(&b'{') => return (at + 1, true),
            _ => {}
        }
        at += 1;
    }
    (bytes.len(), false)
}
/// Just after the bracket that closes the one at `open`, in text whose quotes
/// are blank.
pub fn close(bare: &str, open: usize) -> usize {
    let mut depth = 0usize;
    for (at, b) in bare.bytes().enumerate().skip(open) {
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
    }
    bare.len()
}
/// Split at commas outside every bracket.
pub fn commas(bare: &str) -> Vec<Range<usize>> {
    let (mut parts, mut depth, mut from) = (Vec::new(), 0usize, 0);
    for (at, b) in bare.bytes().enumerate() {
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(from..at);
                from = at + 1;
            }
            _ => {}
        }
    }
    if !bare[from..].trim().is_empty() {
        parts.push(from..bare.len());
    }
    parts
}
pub fn line_of(text: &str, at: usize) -> usize {
    text.as_bytes()[..at.min(text.len())]
        .iter()
        .filter(|b| **b == b'\n')
        .count()
        + 1
}

/// What a request brings, however the framework spells it.
static REQUEST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:(?:_?req|request|ctx\.req|ctx\.request|c\.req|event|event\.request|context\.request|args\.request)\.(?:body|query|params|data|json\(\s*\)|valid\(|param\(|formData\(\s*\)|nextUrl\.searchParams|queryStringParameters|pathParameters|cookies)|(?:url|u|requestUrl)\.searchParams\.get\(|(?:searchParams|query|formData|form)\.get\(\s*['\x22]|new URL\(\s*(?:req|request)\.url\s*\)\.searchParams|readBody\(|getQuery\(|getRouterParams?\(|(?:params|props\.params|context\.params|ctx\.params)\b)")
        .expect("constant")
});
/// Calls that hand the value on without looking it up anywhere.
static WRAPPER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:await\b|\(|\+|Number\(|parseInt\(|parseFloat\(|String\(|BigInt\(|Math\.\w+\(|JSON\.parse\(|structuredClone\(|\.\.\.)")
        .expect("constant")
});
/// A schema picks the fields; what is in them still comes from the browser.
static SCHEMA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\w*(?i:schema|validator|input|body|dto)\w*\.(?:parse|safeParse|parseAsync|validate|validateSync|cast)\(|^(?:validate|parse)\w*\(|^z\.")
        .expect("constant")
});
static PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[A-Za-z_$][\w$]*(?:(?:\?\.|\.|!\.)[A-Za-z_$][\w$]*|\[\s*\w+\s*\])*")
        .expect("constant")
});
static DECLARED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:const|let|var)\s+").expect("constant"));
static LOOP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bfor\s*\(\s*(?:const|let|var)\s+(\{[^}]*\}|[\w$]+)\s+of\s+([\w$.?]+)|([\w$.?]+)\s*(?:\.filter\(\w+\)\s*)?\??\.(?:map|forEach|flatMap|filter|some|every)\(\s*(?:async\s*)?\(?\s*(\{[^}]*\}|[\w$]+)|([\w$.?]+)\s*\??\.reduce\(\s*\(?\s*[\w$]+\s*(?::\s*\w+\s*)?,\s*(\{[^}]*\}|[\w$]+)")
        .expect("constant")
});

static CHOICE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"^[\w$.?\[\]()'"]*?\s*(?:(?:={2,3}|!={1,2}|[<>]=?)\s*(?:[^?;,(){}\n]*\?)?|\s\?\s)"#,
    )
    .expect("constant")
});

/// Where a value came from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Origin {
    /// The name the browser gave it, when there is one: `price` in `body.price`.
    pub field: String,
    /// It is everything that was sent, not one field of it.
    pub whole: bool,
    /// A schema or a list chose which fields get through.
    pub picked: bool,
}
/// The names in one handler that hold what the browser sent.
#[derive(Debug, Default)]
pub struct Sent {
    names: BTreeMap<String, Origin>,
    /// Names the handler gives to something of its own.
    own: BTreeSet<String>,
}

fn names_in(pattern: &str) -> Vec<(String, String)> {
    // `{ a, b: c, d = 1, ...rest }` gives a, c (from b), d and rest.
    let inner = pattern
        .trim()
        .trim_start_matches(['{', '['])
        .trim_end_matches(['}', ']']);
    commas(inner)
        .into_iter()
        .filter_map(|r| {
            let part = inner[r].trim();
            let part = part.split('=').next().unwrap_or_default().trim();
            let (field, name) = part.split_once(':').unwrap_or((part, part));
            let name = name.trim().trim_start_matches("...").trim();
            let ok = !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$');
            ok.then(|| {
                (
                    name.to_owned(),
                    field.trim().trim_start_matches("...").trim().to_owned(),
                )
            })
        })
        .collect()
}

impl Sent {
    /// `given` are parameters that come straight from the browser, as those of
    /// a server action do.
    pub fn new(code: &Code, given: &[String]) -> Self {
        let mut sent = Self::default();
        for name in given {
            sent.names.insert(
                name.clone(),
                Origin {
                    whole: true,
                    ..Default::default()
                },
            );
        }
        // Twice, because a name can be used above the line that explains it.
        for _ in 0..2 {
            for m in DECLARED.find_iter(&code.bare) {
                let from = m.end();
                let rest = &code.bare[from..];
                let (pattern, after) = match rest.as_bytes().first() {
                    Some(b'{' | b'[') => {
                        let end = code.close(from);
                        (code.text[from..end].to_owned(), end)
                    }
                    _ => {
                        let end = rest
                            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
                            .unwrap_or(rest.len());
                        (rest[..end].to_owned(), from + end)
                    }
                };
                let end = code.statement(after);
                // `: Type =` stands between a name and its value.
                let Some(equals) = code.bare[after..end].find('=').map(|n| after + n + 1) else {
                    continue;
                };
                if code.bare[equals..end].starts_with(['>', '=']) {
                    continue;
                }
                let Some(origin) = sent.origin(&code.text[equals..end]) else {
                    if !pattern.starts_with(['{', '[']) {
                        sent.own.insert(pattern);
                    }
                    continue;
                };
                if pattern.starts_with(['{', '[']) {
                    let names = names_in(&pattern);
                    for (name, field) in names {
                        let rest = pattern.contains(&format!("...{name}"));
                        // `const { success, data } = schema.safeParse(body)`.
                        let whole = rest || origin.picked && matches!(&*field, "data" | "value");
                        sent.names.insert(
                            name,
                            Origin {
                                field: if whole { String::new() } else { field },
                                whole,
                                picked: origin.picked,
                            },
                        );
                    }
                } else if !pattern.is_empty() {
                    sent.names.insert(pattern, origin);
                }
            }
            for c in LOOP.captures_iter(&code.text) {
                for (list, each) in [(2, 1), (3, 4), (5, 6)] {
                    if let (Some(list), Some(each)) = (c.get(list), c.get(each))
                        && let Some(origin) = sent.origin(list.as_str())
                    {
                        let each = each.as_str();
                        if each.starts_with('{') {
                            for (name, field) in names_in(each) {
                                sent.names.insert(
                                    name,
                                    Origin {
                                        field,
                                        ..Default::default()
                                    },
                                );
                            }
                        } else {
                            sent.names.insert(
                                each.to_owned(),
                                Origin {
                                    whole: true,
                                    picked: origin.picked,
                                    ..Default::default()
                                },
                            );
                        }
                    }
                }
            }
        }
        sent
    }
    /// Where an expression comes from, when it is a value of the browser and
    /// not something looked up with one.
    pub fn origin(&self, expression: &str) -> Option<Origin> {
        let mut text = expression.trim();
        let mut picked = false;
        loop {
            if let Some(m) = WRAPPER.find(text) {
                text = text[m.end()..].trim_start();
            } else if REQUEST.is_match(text) {
                break;
            } else if let Some(m) = SCHEMA.find(text) {
                picked = true;
                text = text[m.end()..].trim_start();
            } else {
                break;
            }
        }
        let first = PATH.find(text).filter(|m| m.start() == 0);
        let root = first.map_or("", |m| {
            m.as_str()
                .split(['.', '?', '!', '['])
                .next()
                .unwrap_or_default()
        });
        if self.own.contains(root) && !self.names.contains_key(root) {
            return None;
        }
        // `kind === 'a' ? A : B` is A or B, and `kind === 'a'` is yes or no.
        if let Some(m) = CHOICE.find(text) {
            return match m.as_str().trim_end().ends_with('?') {
                true => self.origin(&text[m.end()..]),
                false => None,
            };
        }
        if let Some(m) = REQUEST.find(text) {
            // The part after the request itself names the field.
            let rest = text[m.end()..].trim_start_matches([')', ' ']);
            let named = rest.strip_prefix(".get(");
            let rest = named.unwrap_or(rest);
            let quoted = named.is_some()
                || m.as_str().ends_with(['\'', '"'])
                || m.as_str().ends_with("get(")
                || m.as_str().ends_with("param(");
            let field: String = if quoted {
                quoted_name(rest)
            } else {
                last_field(rest)
            };
            return Some(Origin {
                whole: field.is_empty() && !quoted,
                field,
                picked,
            });
        }
        first?;
        let from = self.names.get(root)?;
        let rest = &text[root.len()..];
        // `form.get("price")` where the form is what was sent.
        let field = match rest.strip_prefix(".get(").filter(|_| from.whole) {
            Some(key) => quoted_name(key),
            None => last_field(rest),
        };
        Some(if field.is_empty() {
            Origin {
                picked: picked || from.picked,
                ..from.clone()
            }
        } else {
            Origin {
                field,
                whole: false,
                picked: picked || from.picked,
            }
        })
    }
    /// Every value of the browser that an expression mentions, by its field.
    pub fn mentions(&self, expression: &str) -> Vec<Origin> {
        let mut all = Vec::new();
        let mut at = 0;
        while let Some(m) = PATH.find_at(expression, at) {
            at = m.end().max(m.start() + 1);
            // Part of a longer name, or a field of something else.
            let before = expression[..m.start()].bytes().last();
            if before.is_some_and(|b| b == b'.' || b == b'\'' || b == b'"') {
                continue;
            }
            if let Some(origin) = self.origin(&expression[m.start()..]) {
                // `{ price: x }` names a field here and uses nothing.
                let key = expression[m.end()..].trim_start().starts_with(':')
                    && !expression[..m.start()].trim_end().ends_with('?');
                if !key {
                    all.push(origin);
                }
            }
        }
        all
    }
}
fn quoted_name(text: &str) -> String {
    text.trim_start_matches(['\'', '"', '`'])
        .chars()
        .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
        .collect()
}
/// `price` in `.items[0].price`. The last name of a call, such as `trim` in
/// `.email.trim()`, says nothing about the value.
fn last_field(text: &str) -> String {
    let path: &str = PATH_TAIL.find(text).map_or("", |m| m.as_str());
    let call = text[path.len()..].starts_with('(');
    path.rsplit(['.', '?', '!'])
        .filter(|p| !p.is_empty() && !p.starts_with('['))
        .map(|p| p.split('[').next().unwrap_or(p).to_owned())
        .filter(|p| p != "length")
        .nth(usize::from(call))
        .unwrap_or_default()
}
static PATH_TAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:(?:\?\.|\.|!\.)[A-Za-z_$][\w$]*|\[\s*\w+\s*\])*").expect("constant")
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_and_quotes_are_told_from_code() {
        let source = "a(1); // it's (\nb('(', `x ${c({d: \")\"})} (`, /[\"'(]/g) /* ) */ + 1\nconst u = 'http://x';";
        let code = Code::new(source, false);
        assert_eq!(
            (code.text.len(), code.bare.len()),
            (source.len(), source.len())
        );
        assert!(!code.text.contains("it's") && code.text.contains("http://x"));
        let open = source.find("b(").unwrap() + 1;
        assert!(source[..code.close(open)].ends_with("/g)"));
        assert!(code.bare.contains("c({d: "), "{}", code.bare);
        let py = Code::new("x = '#' # it's\n\"\"\" ( \"\"\"\ny(1)\n", true);
        assert!(py.text.contains("'#'") && !py.text.contains("it's"));
        assert!(py.bare.trim_end().ends_with("y(1)"));
    }

    #[test]
    fn what_the_browser_sent_is_followed_and_what_was_looked_up_is_not() {
        let code = Code::new(
            r#"
            const { items, email: to, plan = "free", ...rest } = await req.json();
            const body = req.body;
            const amount = Number(body.amount) * 100;
            const safe = OrderSchema.parse(body);
            const product = await db.product.findUnique({ where: { id: body.id } });
            const id = req.nextUrl.searchParams.get("id");
            const mail = body.email.trim().toLowerCase();
            const form = await request.formData();
            for (const item of items) { use(item.price); }
            const total = body.lines.reduce((sum, line) => sum + line.price, 0);
            "#,
            false,
        );
        let sent = Sent::new(&code, &[]);
        let field = |text: &str| sent.origin(text).map(|o| o.field);
        assert_eq!(field("item.price"), Some("price".into()));
        assert_eq!(field("to"), Some("email".into()));
        assert_eq!(field("amount"), Some("amount".into()));
        assert_eq!(field("line.price"), Some("price".into()));
        assert_eq!(field("safe.price"), Some("price".into()));
        assert_eq!(field("id"), Some("id".into()));
        assert_eq!(field("mail"), Some("email".into()));
        assert_eq!(field("form.get('to')"), Some("to".into()));
        assert_eq!(field("body.kind === 'a' ? COPY.a : COPY.b"), None);
        assert_eq!(field("body.kind ? body.kind : 'x'"), Some("kind".into()));
        assert_eq!(field("body.kind ?? 'x'"), Some("kind".into()));
        assert_eq!(field("body?.kind"), Some("kind".into()));
        assert_eq!(field("product.price"), None);
        assert_eq!(field("PRICES[body.plan]"), None);
        assert_eq!(field("await lookup(body.id)"), None);
        assert!(sent.origin("rest").unwrap().whole);
        assert!(sent.origin("body").unwrap().whole);
        assert!(!sent.origin("body").unwrap().picked);
        assert!(sent.origin("safe").unwrap().picked);
        assert_eq!(sent.mentions("{ price: product.price, name: to }").len(), 1);
    }
}
