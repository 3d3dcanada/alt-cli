//! Reads database files in the order they run and keeps the state they leave
//! behind, so a hole that a later file closes is not reported.
use regex::Regex;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Place {
    pub file: String,
    pub line: usize,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verb {
    Select,
    Insert,
    Update,
    Delete,
}
/// Who a rule lets in, from nobody in particular to every visitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Who {
    /// Only whom the rule names.
    Some,
    SignedIn,
    Everyone,
}
#[derive(Debug, Clone)]
pub struct Policy {
    pub name: String,
    pub verbs: Vec<Verb>,
    pub roles: Vec<String>,
    pub using: Option<String>,
    pub check: Option<String>,
    pub limits: bool,
    pub place: Place,
}
/// Which columns a role may touch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Columns {
    All,
    Only(BTreeSet<String>),
}
impl Columns {
    pub fn has(&self, column: &str) -> bool {
        match self {
            Self::All => true,
            Self::Only(some) => some.contains(column),
        }
    }
    fn none(&self) -> bool {
        matches!(self, Self::Only(some) if some.is_empty())
    }
}
#[derive(Debug, Clone)]
pub struct Table {
    pub schema: String,
    pub name: String,
    pub place: Place,
    pub columns: Vec<String>,
    /// Columns that name a person.
    pub people: Vec<String>,
    pub rules: bool,
    /// Where the rules were switched off again.
    pub off: Option<Place>,
    pub policies: Vec<Policy>,
    /// For anon and authenticated, by verb.
    grants: BTreeMap<(&'static str, Verb), Columns>,
    /// Functions that run before a row is added or changed.
    pub guards: Vec<(String, Verb)>,
}
impl Table {
    pub fn may(&self, role: &'static str, verb: Verb) -> &Columns {
        self.grants.get(&(role, verb)).unwrap_or(&Columns::All)
    }
    /// The page could reach it at all, rules aside.
    pub fn reachable(&self) -> bool {
        self.schema == "public"
            && ["anon", "authenticated"].iter().any(|role| {
                [Verb::Select, Verb::Insert, Verb::Update, Verb::Delete]
                    .iter()
                    .any(|verb| !self.may(role, *verb).none())
            })
    }
}
#[derive(Debug, Clone)]
pub struct Function {
    pub schema: String,
    pub name: String,
    /// Names and types.
    pub args: Vec<(String, String)>,
    pub returns: String,
    /// It runs with its maker's rights, past every row rule.
    pub definer: bool,
    pub body: String,
    /// Visitors may not call it.
    pub closed: bool,
    pub place: Place,
}
#[derive(Debug, Clone)]
pub struct View {
    pub schema: String,
    pub name: String,
    pub body: String,
    /// It keeps the rules of the person who asks.
    pub asker: bool,
    pub closed: bool,
    pub place: Place,
}
#[derive(Debug, Clone)]
pub struct Bucket {
    pub name: String,
    pub public: bool,
    pub place: Place,
}
#[derive(Debug, Clone, Default)]
pub struct Database {
    pub tables: BTreeMap<String, Table>,
    pub functions: BTreeMap<String, Function>,
    pub views: BTreeMap<String, View>,
    pub buckets: BTreeMap<String, Bucket>,
    /// Every new table gets its rules by itself.
    always: bool,
    /// Rights new tables and functions do not get.
    withheld: BTreeSet<(&'static str, Verb)>,
    functions_withheld: bool,
    /// The files speak of Supabase's own users and roles.
    pub supabase: bool,
}

const NAME: &str = r#"(?:(?:"([^"]+)"|([A-Za-z_][\w$]*))\s*\.\s*)?(?:"([^"]+)"|([A-Za-z_][\w$]*))"#;
fn regex(text: &str) -> Regex {
    // `NAME` stands for a table or function, with or without its schema.
    Regex::new(&format!("(?is){}", text.replace("NAME", NAME))).expect("constant")
}
macro_rules! patterns {
    ($($name:ident = $text:expr;)*) => { $(static $name: LazyLock<Regex> = LazyLock::new(|| regex($text));)* };
}
patterns! {
    CREATE_TABLE = r"^create\s+(?:unlogged\s+)?table\s+(if\s+not\s+exists\s+)?NAME\s*";
    DROP = r"^drop\s+(table|view|materialized\s+view|function|procedure)\s+(?:if\s+exists\s+)?(.*)$";
    ALTER_TABLE = r"^alter\s+table\s+(?:if\s+exists\s+)?(?:only\s+)?NAME\s+(.*)$";
    ROW_RULES = r"\b(enable|disable)\s+row\s+level\s+security";
    ADD_COLUMN = r#"^add\s+(?:column\s+)?(?:if\s+not\s+exists\s+)?"?([\w$]+)"?\s+(.*)$"#;
    DROP_COLUMN = r#"^drop\s+(?:column\s+)?(?:if\s+exists\s+)?"?([\w$]+)"?"#;
    RENAME_COLUMN = r#"^rename\s+(?:column\s+)?"?([\w$]+)"?\s+to\s+"?([\w$]+)"?"#;
    RENAME_TABLE = r#"^rename\s+to\s+"?([\w$]+)"?"#;
    SET_SCHEMA = r#"^set\s+schema\s+"?([\w$]+)"?"#;
    POLICY = r#"^(create|alter|drop)\s+policy\s+(?:if\s+exists\s+)?(?:"((?:[^"]|"")+)"|([\w$]+))\s+on\s+NAME(.*)$"#;
    POLICY_AS = r"\bas\s+(permissive|restrictive)\b";
    POLICY_FOR = r"\bfor\s+(all|select|insert|update|delete)\b";
    POLICY_TO = r#"\bto\s+((?:"[^"]*"|[\w$]+)(?:\s*,\s*(?:"[^"]*"|[\w$]+))*)"#;
    USING = r"\busing\s*\(";
    CHECK = r"\bwith\s+check\s*\(";
    FUNCTION = r"^create\s+(?:or\s+replace\s+)?(?:function|procedure)\s+NAME\s*\(";
    ALTER_FUNCTION = r"^alter\s+(?:function|procedure)\s+NAME[^;]*?\bsecurity\s+(definer|invoker)";
    RETURNS = r"\breturns\s+(.*?)(?:\blanguage\b|\bas\b|\bsecurity\b|\bstable\b|\bimmutable\b|\bvolatile\b|\bset\b|$)";
    TRIGGER = r#"^create\s+(?:or\s+replace\s+)?(?:constraint\s+)?trigger\s+"?[\w$]+"?\s+before\s+(.*?)\s+on\s+NAME.*?\bexecute\s+(?:function|procedure)\s+(?:"?[\w$]+"?\s*\.\s*)?"?([\w$]+)"?"#;
    VIEW = r"^create\s+(?:or\s+replace\s+)?view\s+NAME\s*(.*)$";
    ALTER_VIEW = r"^alter\s+view\s+(?:if\s+exists\s+)?NAME\s+set\s*\(\s*security_invoker\s*=\s*(\w+)";
    GRANT = r"^(grant|revoke)\s+(?:grant\s+option\s+for\s+)?(.*?)\s+on\s+(.*?)\s+(?:to|from)\s+(.*)$";
    DEFAULTS = r"^alter\s+default\s+privileges\b.*?\b(revoke)\s+(.*?)\s+on\s+(tables|functions|routines)\s+from\s+(.*)$";
    ALL_IN = r#"^all\s+(tables|functions|routines|procedures)\s+in\s+schema\s+(.*)$"#;
    BUCKET = r"^insert\s+into\s+storage\s*\.\s*buckets\s*\(([^)]*)\)\s*(?:values\s*)?(.*)$";
    BUCKET_SET = r"^update\s+storage\s*\.\s*buckets\s+set\s+.*?\bpublic\s*=\s*(true|false).*?\b(?:id|name)\s*=\s*'([^']+)'";
    ONE_NAME = r"NAME";
    PERSON = r"references\s+(?:auth\s*\.\s*users|(?:public\s*\.\s*)?(?:profiles|users)\b)";
    IS_SUPABASE = r"\bauth\s*\.\s*(?:uid|jwt|role|users)\b|\bto\s+(?:anon|authenticated|service_role)\b|\bfrom\s+(?:anon|authenticated)\b|\bstorage\s*\.\s*(?:buckets|objects)\b";
}

struct Statement {
    line: usize,
    text: String,
}
/// Cut a file at the `;` between statements. Comments become spaces.
fn statements(text: &str, first_line: usize) -> Vec<Statement> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let (mut now, mut line, mut start) = (Vec::<u8>::new(), first_line, first_line);
    let mut at = 0;
    let mut end = |now: &mut Vec<u8>, start: usize| {
        let text = String::from_utf8_lossy(now).trim().to_owned();
        now.clear();
        if !text.is_empty() {
            out.push(Statement { line: start, text });
        }
    };
    while at < bytes.len() {
        // From here to `to` belongs together.
        let to = match bytes[at] {
            b'-' if bytes.get(at + 1) == Some(&b'-') => {
                while at < bytes.len() && bytes[at] != b'\n' {
                    at += 1;
                }
                continue;
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                let mut depth = 0usize;
                while at < bytes.len() {
                    match (bytes[at], bytes.get(at + 1)) {
                        (b'/', Some(b'*')) => {
                            depth += 1;
                            at += 1;
                        }
                        (b'*', Some(b'/')) => {
                            depth -= 1;
                            at += 1;
                        }
                        (b'\n', _) => line += 1,
                        _ => {}
                    }
                    at += 1;
                    if depth == 0 {
                        break;
                    }
                }
                now.push(b' ');
                continue;
            }
            quote @ (b'\'' | b'"') => {
                let slash = quote == b'\''
                    && at > 0
                    && matches!(bytes[at - 1], b'e' | b'E')
                    && !bytes
                        .get(at.wrapping_sub(2))
                        .is_some_and(u8::is_ascii_alphanumeric);
                let mut to = at + 1;
                while to < bytes.len() && bytes[to] != quote {
                    to += if slash && bytes[to] == b'\\' { 2 } else { 1 };
                }
                (to + 1).min(bytes.len())
            }
            b'$' => {
                let tag = bytes[at + 1..]
                    .iter()
                    .position(|b| !(b.is_ascii_alphanumeric() || *b == b'_'))
                    .map(|n| at + 1 + n)
                    .filter(|n| {
                        bytes[*n] == b'$'
                            && !bytes[at + 1].is_ascii_digit()
                            && !(at > 0
                                && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_'))
                    });
                match tag {
                    Some(tag) => {
                        let mark = &text[at..=tag];
                        text[tag + 1..]
                            .find(mark)
                            .map_or(bytes.len(), |n| tag + 1 + n + mark.len())
                    }
                    None => at + 1,
                }
            }
            b';' => {
                end(&mut now, start);
                at += 1;
                continue;
            }
            _ => at + 1,
        };
        if now.iter().all(u8::is_ascii_whitespace) && !bytes[at].is_ascii_whitespace() {
            now.clear();
            start = line;
        }
        now.extend_from_slice(&bytes[at..to]);
        line += bytes[at..to].iter().filter(|b| **b == b'\n').count();
        at = to;
    }
    end(&mut now, start);
    out
}
/// The text between the bracket at `open` and the one that closes it.
fn inside(text: &str, open: usize) -> &str {
    let blank = quotes_blank(text);
    let to = super::code::close(&blank, open);
    text.get(open + 1..to.saturating_sub(1)).unwrap_or_default()
}
/// The same length with what is in quotes blanked out.
fn quotes_blank(text: &str) -> String {
    let mut quote = None;
    text.chars()
        .flat_map(|c| {
            let out = match quote {
                Some(q) if c == q => {
                    quote = None;
                    c
                }
                Some(_) => ' ',
                None if matches!(c, '\'' | '"') => {
                    quote = Some(c);
                    c
                }
                None => c,
            };
            std::iter::repeat_n(out, if out == c { 1 } else { c.len_utf8() })
        })
        .collect()
}
fn split(text: &str) -> Vec<String> {
    super::code::commas(&quotes_blank(text))
        .into_iter()
        .map(|r| text[r].trim().to_owned())
        .collect()
}
/// Schema and name from four groups that begin at `first`.
fn named(c: &regex::Captures, first: usize) -> (String, String) {
    let pick = |quoted: usize, plain: usize| {
        c.get(quoted)
            .map(|m| super::plain_name(m.as_str()))
            .or(c.get(plain).map(|m| m.as_str().to_lowercase()))
    };
    (
        pick(first, first + 1).unwrap_or_else(|| "public".into()),
        pick(first + 2, first + 3).unwrap_or_default(),
    )
}
fn key(name: &(String, String)) -> String {
    format!("{}.{}", name.0, name.1)
}
fn roles(text: &str) -> Vec<String> {
    text.split(',')
        .map(|r| {
            r.split_whitespace()
                .next()
                .unwrap_or_default()
                .trim_matches('"')
                .to_lowercase()
        })
        .filter(|r| !r.is_empty())
        .collect()
}
/// The two roles a page can have, from the names in a rule.
fn page_roles(names: &[String]) -> Vec<&'static str> {
    let mut out = Vec::new();
    for name in names {
        match &**name {
            "public" => out.extend(["anon", "authenticated"]),
            "anon" => out.push("anon"),
            "authenticated" => out.push("authenticated"),
            _ => {}
        }
    }
    out
}

impl Database {
    /// Run through one file on top of what came before.
    pub fn read(&mut self, file: &str, text: &str) {
        self.supabase |= IS_SUPABASE.is_match(text);
        self.run(file, text, 1);
    }
    fn run(&mut self, file: &str, text: &str, line: usize) {
        for s in statements(text, line) {
            self.statement(file, s.line, &s.text);
        }
    }
    fn table(&mut self, name: &(String, String)) -> Option<&mut Table> {
        self.tables.get_mut(&key(name))
    }

    fn statement(&mut self, file: &str, line: usize, text: &str) {
        let place = Place {
            file: file.to_owned(),
            line,
        };
        let word = text
            .split(|c: char| !c.is_ascii_alphabetic())
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        match &*word {
            "create" => self.create(text, place),
            "alter" => self.alter(text, place),
            "drop" => self.drop(text),
            "grant" | "revoke" => self.grant(text),
            "insert" | "update" => self.bucket(text, place),
            "do" => self.block(text, place),
            // Inside a block: `begin create …`, `if … then alter …`.
            "begin" | "if" | "then" | "else" | "loop" | "exception" | "declare" => {
                static INNER: LazyLock<Regex> = LazyLock::new(|| {
                    regex(
                        r"\b(?:begin|then|else|loop)\s+((?:create|alter|drop|grant|revoke|insert)\b.*)$",
                    )
                });
                if let Some(c) = INNER.captures(text) {
                    let inner = c.get(1).expect("the group");
                    let above = text[..inner.start()].matches('\n').count();
                    self.statement(file, line + above, inner.as_str());
                }
            }
            _ => {}
        }
    }

    fn create(&mut self, text: &str, place: Place) {
        if let Some(c) = CREATE_TABLE.captures(text) {
            let name = named(&c, 2);
            if self.tables.contains_key(&key(&name)) {
                return;
            }
            let after = c.get(0).map_or(0, |m| m.end());
            let mut table = Table {
                schema: name.0.clone(),
                name: name.1.clone(),
                place,
                columns: vec![],
                people: vec![],
                rules: self.always,
                off: None,
                policies: vec![],
                grants: self
                    .withheld
                    .iter()
                    .map(|k| (*k, Columns::Only(BTreeSet::new())))
                    .collect(),
                guards: vec![],
            };
            if text[after..].starts_with('(') {
                for part in split(inside(text, after)) {
                    let first = part.split_whitespace().next().unwrap_or_default();
                    if !matches!(
                        &*first.to_lowercase(),
                        "constraint"
                            | "primary"
                            | "unique"
                            | "check"
                            | "foreign"
                            | "exclude"
                            | "like"
                    ) {
                        table.column(first.trim_matches('"'), &part);
                    }
                }
            }
            self.tables.insert(key(&name), table);
        } else if POLICY.is_match(text) {
            self.policy(text, place);
        } else if let Some(c) = FUNCTION.captures(text) {
            self.function(&c, text, place);
        } else if let Some(c) = TRIGGER.captures(text) {
            let name = named(&c, 2);
            let events = c[1].to_lowercase();
            let guard = c[6].to_lowercase();
            if let Some(table) = self.table(&name) {
                for (word, verb) in [("insert", Verb::Insert), ("update", Verb::Update)] {
                    if events.contains(word) {
                        table.guards.push((guard.clone(), verb));
                    }
                }
            }
        } else if let Some(c) = VIEW.captures(text) {
            let name = named(&c, 1);
            let rest = c[5].to_owned();
            let head: String = rest
                .chars()
                .take(200)
                .collect::<String>()
                .to_lowercase()
                .split_whitespace()
                .collect();
            let asker = head.starts_with("with(")
                && [
                    "security_invoker=true",
                    "security_invoker=on",
                    "security_invoker)",
                ]
                .iter()
                .any(|w| head.contains(w));
            self.views.insert(
                key(&name),
                View {
                    schema: name.0,
                    name: name.1,
                    body: rest,
                    asker,
                    closed: false,
                    place,
                },
            );
        } else if text.to_lowercase().starts_with("create event trigger")
            && self.functions.values().any(|f| {
                f.returns.contains("event_trigger")
                    && f.body.to_lowercase().contains("enable row level security")
            })
        {
            self.always = true;
        }
    }

    fn function(&mut self, c: &regex::Captures, text: &str, place: Place) {
        let name = named(c, 1);
        let open = c.get(0).map_or(1, |m| m.end()) - 1;
        let given = inside(text, open);
        let args = split(given)
            .into_iter()
            .filter(|a| {
                let first = a.split_whitespace().next().unwrap_or_default();
                !first.eq_ignore_ascii_case("out")
            })
            .filter_map(|a| {
                let mut words = a.split_whitespace().skip_while(|w| {
                    w.eq_ignore_ascii_case("in") || w.eq_ignore_ascii_case("inout")
                });
                let first = words.next()?.trim_matches('"').to_lowercase();
                let kind = words.next().unwrap_or_default().to_lowercase();
                Some((first, kind))
            })
            .collect();
        let rest = &text[(open + given.len() + 2).min(text.len())..];
        // The body stands between two dollar signs, or in one pair of quotes.
        let (mut around, mut body) = (rest.to_owned(), String::new());
        static BODY: LazyLock<Regex> = LazyLock::new(|| regex(r"\$(\w*)\$"));
        if let Some(open) = BODY.find(rest)
            && let Some(end) = rest[open.end()..].find(open.as_str())
        {
            body = rest[open.end()..open.end() + end].to_owned();
            around = format!(
                "{} {}",
                &rest[..open.start()],
                &rest[open.end() + end + open.len()..]
            );
        }
        if body.is_empty() {
            body = rest.to_owned();
        }
        // Comments inside a body explain; they do nothing.
        let body = statements(&body, 1)
            .into_iter()
            .map(|s| s.text)
            .collect::<Vec<_>>()
            .join(";\n");
        let words = around.to_lowercase();
        let known = self.functions.get(&key(&name)).map(|f| f.closed);
        self.functions.insert(
            key(&name),
            Function {
                returns: RETURNS
                    .captures(&words)
                    .map(|c| c[1].trim().to_owned())
                    .unwrap_or_default(),
                definer: words
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .windows(2)
                    .any(|w| w == ["security", "definer"]),
                schema: name.0,
                name: name.1,
                args,
                body,
                // Replacing a function keeps who may call it.
                closed: known.unwrap_or(self.functions_withheld),
                place,
            },
        );
    }

    fn policy(&mut self, text: &str, place: Place) {
        let Some(c) = POLICY.captures(text) else {
            return;
        };
        let what = c[1].to_lowercase();
        let policy = c
            .get(2)
            .map(|m| m.as_str().to_owned())
            .unwrap_or_else(|| c[3].to_lowercase());
        let name = named(&c, 4);
        let rest = c[8].to_owned();
        // Supabase makes this table itself.
        if key(&name) == "storage.objects" {
            self.tables.entry(key(&name)).or_insert_with(|| Table {
                schema: "storage".into(),
                name: "objects".into(),
                place: place.clone(),
                columns: vec![],
                people: vec![],
                rules: true,
                off: None,
                policies: vec![],
                grants: BTreeMap::new(),
                guards: vec![],
            });
        }
        let Some(table) = self.table(&name) else {
            return;
        };
        // Only what stands outside the two conditions.
        let mut head = quotes_blank(&rest);
        let mut part = |start: &Regex| -> Option<String> {
            // In what is left, since a condition can hold a `using` of its own.
            let m = start.find(&head)?;
            let text = inside(&rest, m.end() - 1);
            let to = (m.end() + text.len() + 1).min(head.len());
            head.replace_range(m.start()..to, &" ".repeat(to - m.start()));
            Some(text.trim().to_owned())
        };
        let check = part(&CHECK);
        let using = part(&USING);
        // Role names can be quoted, and were blanked above with the rest.
        let named_roles = POLICY_TO
            .captures(&head)
            .and_then(|c| c.get(1))
            .map(|m| roles(&rest[m.range()]));
        match &*what {
            "drop" => table.policies.retain(|p| p.name != policy),
            "alter" => {
                if let Some(known) = table.policies.iter_mut().find(|p| p.name == policy) {
                    known.using = using.or(known.using.take());
                    known.check = check.or(known.check.take());
                    if let Some(roles) = named_roles
                        && !head.to_lowercase().contains("rename")
                    {
                        known.roles = roles;
                    }
                    known.place = place;
                }
            }
            _ => {
                let verbs = match POLICY_FOR
                    .captures(&head)
                    .map(|c| c[1].to_lowercase())
                    .as_deref()
                {
                    Some("select") => vec![Verb::Select],
                    Some("insert") => vec![Verb::Insert],
                    Some("update") => vec![Verb::Update],
                    Some("delete") => vec![Verb::Delete],
                    _ => vec![Verb::Select, Verb::Insert, Verb::Update, Verb::Delete],
                };
                let limits = POLICY_AS
                    .captures(&head)
                    .is_some_and(|c| c[1].eq_ignore_ascii_case("restrictive"));
                table.policies.retain(|p| p.name != policy);
                table.policies.push(Policy {
                    name: policy,
                    verbs,
                    roles: named_roles.unwrap_or_else(|| vec!["public".into()]),
                    using,
                    check,
                    limits,
                    place,
                });
            }
        }
    }

    fn alter(&mut self, text: &str, place: Place) {
        if POLICY.is_match(text) {
            return self.policy(text, place);
        }
        if let Some(c) = DEFAULTS.captures(text) {
            let names = page_roles(&roles(&c[4]));
            if c[3].eq_ignore_ascii_case("tables") {
                for role in names {
                    for verb in verbs(&c[2]) {
                        self.withheld.insert((role, verb.0));
                    }
                }
            } else if !names.is_empty() {
                self.functions_withheld = true;
            }
            return;
        }
        if let Some(c) = ALTER_FUNCTION.captures(text) {
            let definer = c[5].eq_ignore_ascii_case("definer");
            if let Some(f) = self.functions.get_mut(&key(&named(&c, 1))) {
                f.definer = definer;
            }
            return;
        }
        if let Some(c) = ALTER_VIEW.captures(text) {
            let on = !matches!(&*c[5].to_lowercase(), "false" | "off");
            if let Some(v) = self.views.get_mut(&key(&named(&c, 1))) {
                v.asker = on;
            }
            return;
        }
        let Some(c) = ALTER_TABLE.captures(text) else {
            return;
        };
        let mut name = named(&c, 1);
        for action in split(&c[5]) {
            if let Some(to) = RENAME_TABLE.captures(&action) {
                if let Some(mut table) = self.tables.remove(&key(&name)) {
                    name.1 = to[1].to_lowercase();
                    table.name.clone_from(&name.1);
                    self.tables.insert(key(&name), table);
                }
                continue;
            }
            if let Some(to) = SET_SCHEMA.captures(&action) {
                if let Some(mut table) = self.tables.remove(&key(&name)) {
                    name.0 = to[1].to_lowercase();
                    table.schema.clone_from(&name.0);
                    self.tables.insert(key(&name), table);
                }
                continue;
            }
            let place = place.clone();
            let Some(table) = self.table(&name) else {
                return;
            };
            if let Some(c) = ROW_RULES.captures(&action) {
                table.rules = c[1].eq_ignore_ascii_case("enable");
                table.off = (!table.rules).then_some(place);
            } else if let Some(c) = RENAME_COLUMN.captures(&action) {
                let (from, to) = (c[1].to_lowercase(), c[2].to_lowercase());
                for list in [&mut table.columns, &mut table.people] {
                    for column in list.iter_mut().filter(|c| **c == from) {
                        column.clone_from(&to);
                    }
                }
            } else if let Some(c) = ADD_COLUMN.captures(&action) {
                if !matches!(
                    &*c[1].to_lowercase(),
                    "constraint" | "primary" | "unique" | "check" | "foreign" | "exclude"
                ) {
                    table.column(&c[1], &action);
                }
            } else if let Some(c) = DROP_COLUMN.captures(&action) {
                let gone = c[1].to_lowercase();
                if gone != "constraint" {
                    table.columns.retain(|c| *c != gone);
                    table.people.retain(|c| *c != gone);
                }
            }
        }
    }

    fn drop(&mut self, text: &str) {
        if POLICY.is_match(text) {
            return self.policy(text, Place::default());
        }
        let Some(c) = DROP.captures(text) else {
            return;
        };
        let what = c[1].to_lowercase();
        for name in split(&c[2]) {
            let Some(n) = ONE_NAME.captures(&name) else {
                continue;
            };
            let name = key(&named(&n, 1));
            match &*what {
                "table" => drop(self.tables.remove(&name)),
                "function" | "procedure" => drop(self.functions.remove(&name)),
                _ => drop(self.views.remove(&name)),
            }
        }
    }

    fn grant(&mut self, text: &str) {
        let Some(c) = GRANT.captures(text) else {
            return;
        };
        let give = c[1].eq_ignore_ascii_case("grant");
        let names = roles(&c[4]);
        let who = page_roles(&names);
        if who.is_empty() {
            return;
        }
        let on = c[3].trim().to_owned();
        let lower = on.to_lowercase();
        let function = ["function ", "procedure ", "routine "]
            .iter()
            .any(|w| lower.starts_with(w));
        let every = ALL_IN.captures(&on);
        let every_function = every
            .as_ref()
            .is_some_and(|c| !c[1].eq_ignore_ascii_case("tables"));
        if function || every_function {
            let one = on.split_once(' ').map(|(_, rest)| rest.to_owned());
            let list: Vec<String> = match one.filter(|_| function) {
                Some(rest) => split(&rest)
                    .iter()
                    .filter_map(|n| ONE_NAME.captures(n).map(|n| key(&named(&n, 1))))
                    .collect(),
                None => self.functions.keys().cloned().collect(),
            };
            for name in list {
                if let Some(f) = self.functions.get_mut(&name) {
                    f.closed = !give;
                }
            }
            return;
        }
        let list: Vec<String> = match every {
            Some(_) => {
                let places = on.to_lowercase();
                self.tables
                    .iter()
                    .map(|(k, t)| (k, &t.schema))
                    .chain(self.views.iter().map(|(k, v)| (k, &v.schema)))
                    .filter(|(_, schema)| places.contains(&***schema))
                    .map(|(k, _)| k.clone())
                    .collect()
            }
            None => split(&on)
                .iter()
                .map(|n| {
                    let n = n.trim();
                    match n.get(..6) {
                        Some(w) if w.eq_ignore_ascii_case("table ") => &n[6..],
                        _ => n,
                    }
                    .to_owned()
                })
                .filter_map(|n| ONE_NAME.captures(&n).map(|n| key(&named(&n, 1))))
                .collect(),
        };
        let rights = verbs(&c[2]);
        for name in list {
            if let Some(view) = self.views.get_mut(&name)
                && rights.iter().any(|(v, _)| *v == Verb::Select)
            {
                view.closed = !give;
            }
            let Some(table) = self.tables.get_mut(&name) else {
                continue;
            };
            for role in &who {
                for (verb, columns) in &rights {
                    let slot = table.grants.entry((*role, *verb)).or_insert(Columns::All);
                    match (give, columns) {
                        (true, None) => *slot = Columns::All,
                        (false, None) => *slot = Columns::Only(BTreeSet::new()),
                        (true, Some(columns)) => {
                            if let Columns::Only(some) = slot {
                                some.extend(columns.iter().cloned());
                            }
                        }
                        // Taking one column from a role that has them all does
                        // nothing in Postgres, however often it is written.
                        (false, Some(columns)) => {
                            if let Columns::Only(some) = slot {
                                some.retain(|c| !columns.contains(c));
                            }
                        }
                    }
                }
            }
        }
    }

    fn bucket(&mut self, text: &str, place: Place) {
        if let Some(c) = BUCKET_SET.captures(text) {
            if let Some(b) = self.buckets.get_mut(&c[2]) {
                b.public = c[1].eq_ignore_ascii_case("true");
                b.place = place;
            }
            return;
        }
        let Some(c) = BUCKET.captures(text) else {
            return;
        };
        let columns: Vec<String> = c[1]
            .split(',')
            .map(|c| c.trim().trim_matches('"').to_lowercase())
            .collect();
        let at = |name: &str| columns.iter().position(|c| c == name);
        let rest = &c[2];
        let blank = quotes_blank(rest);
        let mut from = 0;
        while let Some(open) = blank[from..].find('(').map(|n| from + n) {
            let values = split(inside(rest, open));
            from = super::code::close(&blank, open);
            let text = |name: &str| {
                at(name)
                    .and_then(|i| values.get(i))
                    .map(|v| v.trim_matches('\'').to_owned())
            };
            if values.len() == columns.len()
                && let Some(name) = text("id").or(text("name"))
            {
                self.buckets.insert(
                    name.clone(),
                    Bucket {
                        public: text("public").is_some_and(|v| v.eq_ignore_ascii_case("true")),
                        name,
                        place: place.clone(),
                    },
                );
            }
        }
    }

    /// `do $$ … $$`: the statements in it, and loops over tables by name.
    fn block(&mut self, text: &str, place: Place) {
        let Some(open) = text.find('$') else { return };
        let Some(tag) = text[open + 1..].find('$').map(|n| open + 1 + n) else {
            return;
        };
        let mark = text[open..=tag].to_owned();
        let body = text[tag + 1..]
            .find(&mark)
            .map_or(&text[tag + 1..], |n| &text[tag + 1..tag + 1 + n])
            .to_owned();
        let lower = body.to_lowercase();
        static LOOPED: LazyLock<Regex> =
            LazyLock::new(|| regex(r"\bexecute\b[^;]*\b(enable|disable)\s+row\s+level\s+security"));
        if let Some(c) = LOOPED.captures(&body) {
            let on = c[1].eq_ignore_ascii_case("enable");
            let listed: Vec<String> = self
                .tables
                .iter()
                .filter(|(_, t)| {
                    lower.contains(&format!("'{}'", t.name.to_lowercase()))
                        || lower.contains(&format!("'{}.{}'", t.schema, t.name.to_lowercase()))
                })
                .map(|(k, _)| k.clone())
                .collect();
            for (key, table) in &mut self.tables {
                if table.schema == "public" && (listed.is_empty() || listed.contains(key)) {
                    table.rules = on;
                    table.off = (!on).then(|| place.clone());
                }
            }
        }
        let before = text[..tag + 1].matches('\n').count();
        self.run(&place.file, &body, place.line + before);
    }
}
fn verbs(text: &str) -> Vec<(Verb, Option<Vec<String>>)> {
    let mut out = Vec::new();
    for part in split(text) {
        let lower = part.to_lowercase();
        let columns = part.find('(').map(|open| {
            inside(&part, open)
                .split(',')
                .map(|c| c.trim().trim_matches('"').to_lowercase())
                .collect::<Vec<_>>()
        });
        if lower.starts_with("all") {
            for verb in [Verb::Select, Verb::Insert, Verb::Update, Verb::Delete] {
                out.push((verb, columns.clone()));
            }
        }
        for (word, verb) in [
            ("select", Verb::Select),
            ("insert", Verb::Insert),
            ("update", Verb::Update),
            ("delete", Verb::Delete),
        ] {
            if lower.starts_with(word) {
                out.push((verb, columns.clone()));
            }
        }
    }
    out
}
impl Table {
    fn column(&mut self, name: &str, definition: &str) {
        let name = super::plain_name(&name.trim_matches('"').to_lowercase());
        if name.is_empty() || self.columns.contains(&name) {
            return;
        }
        let named = [
            "user",
            "owner",
            "author",
            "customer",
            "member",
            "sender",
            "created_by",
        ]
        .iter()
        .any(|w| name.contains(w))
            && (name.ends_with("_by")
                || name == "owner"
                // `user_id_2` too.
                || name.trim_end_matches(|c: char| c == '_' || c.is_ascii_digit()).ends_with("id"));
        if PERSON.is_match(definition) || named {
            self.people.push(name.clone());
        }
        self.columns.push(name);
    }
}

// ---- What a condition says -------------------------------------------------

/// Lower case, one space between words, no outer brackets.
pub fn tidy(expression: &str) -> String {
    let mut text = expression
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    loop {
        let trimmed = text.trim().to_owned();
        let whole = trimmed.starts_with('(')
            && super::code::close(&quotes_blank(&trimmed), 0) == trimmed.len();
        if !whole {
            return trimmed;
        }
        text = trimmed[1..trimmed.len() - 1].to_owned();
    }
}
/// The sides of every `word` that stands outside brackets.
pub fn sides(text: &str, word: &str) -> Vec<String> {
    let blank = quotes_blank(text);
    let bytes = blank.as_bytes();
    let (mut parts, mut depth, mut from, mut at) = (Vec::new(), 0usize, 0, 0);
    while at < bytes.len() {
        match bytes[at] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            _ if depth == 0 && bytes[at..].starts_with(word.as_bytes()) => {
                parts.push(tidy(&text[from..at]));
                at += word.len();
                from = at;
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    parts.push(tidy(&text[from..]));
    parts
}
patterns! {
    SIGNED_IN = r"^(?:\(?\s*(?:select\s+)?auth\.uid\(\)\s*\)?(?:\s+as\s+\w+\s*\))? is not null|\(?\s*(?:select\s+)?auth\.role\(\)\s*\)? = 'authenticated'(?:::text)?|auth\.jwt\(\) is not null)$";
    ANYONE = r"^(?:true|1 ?= ?1|'t'|not false|\(?\s*(?:select\s+)?auth\.role\(\)\s*\)? = 'anon'(?:::text)?|auth\.role\(\) (?:in|= any) ?\(.*'anon'.*\))$";
    THIS_BUCKET = r"^\(?bucket_id\)?(?:::text)? ?= ?'[^']*'(?:::text)?$";
}
/// How far a condition opens the door by itself.
pub fn opens(expression: &str) -> Who {
    let text = tidy(expression);
    let either = sides(&text, " or ");
    if either.len() > 1 {
        return either.iter().map(|e| opens(e)).max().unwrap_or(Who::Some);
    }
    let all = sides(&text, " and ");
    if all.len() > 1 {
        return all.iter().map(|e| opens(e)).min().unwrap_or(Who::Some);
    }
    if ANYONE.is_match(&text) || THIS_BUCKET.is_match(&text) {
        Who::Everyone
    } else if SIGNED_IN.is_match(&text) {
        Who::SignedIn
    } else {
        Who::Some
    }
}
impl Policy {
    /// Whom it lets in at all.
    pub fn role(&self) -> Option<Who> {
        let names = page_roles(&self.roles);
        if names.contains(&"anon") {
            Some(Who::Everyone)
        } else if names.contains(&"authenticated") {
            Some(Who::SignedIn)
        } else {
            None
        }
    }
    /// Who may do this to every row, by this rule alone.
    pub fn open(&self, verb: Verb) -> Who {
        let Some(role) = self.role() else {
            return Who::Some;
        };
        if self.limits || !self.verbs.contains(&verb) {
            return Who::Some;
        }
        let condition = match verb {
            Verb::Insert => self.check.as_ref().or(self.using.as_ref()),
            _ => self.using.as_ref(),
        };
        condition.map_or(Who::Some, |c| opens(c)).min(role)
    }
    /// The column a rule ties to the person who asks, when that is all it says.
    pub fn own(&self, verb: Verb) -> Option<String> {
        self.role()?;
        if self.limits || !self.verbs.contains(&verb) {
            return None;
        }
        let condition = match verb {
            Verb::Insert => self.check.as_ref().or(self.using.as_ref()),
            _ => self.using.as_ref(),
        }?;
        own_column(condition)
    }
}
/// `auth.uid() = user_id` and its other spellings give `user_id`.
pub fn own_column(expression: &str) -> Option<String> {
    patterns! {
        UID_FIRST = r#"^\(?\s*(?:select\s+)?auth\.uid\(\)(?:\s+as\s+\w+)?\s*\)?(?:::text)? ?= ?(?:"?[\w]+"?\.)?"?(\w+)"?(?:::text|::uuid)?$"#;
        UID_LAST = r#"^(?:"?[\w]+"?\.)?"?(\w+)"?(?:::text|::uuid)? ?= ?\(?\s*(?:select\s+)?auth\.uid\(\)(?:\s+as\s+\w+)?\s*\)?(?:::text)?$"#;
    }
    let text = tidy(expression);
    let either = sides(&text, " or ");
    if either.len() > 1 {
        return either.iter().find_map(|e| own_column(e));
    }
    let parts = sides(&text, " and ");
    // Being signed in as well adds nothing.
    let mut rest = parts
        .iter()
        .filter(|p| opens(p) == Who::Some)
        .collect::<Vec<_>>();
    let one = rest.pop().filter(|_| rest.is_empty())?;
    UID_FIRST
        .captures(one)
        .or_else(|| UID_LAST.captures(one))
        .map(|c| c[1].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Database {
        let mut db = Database::default();
        db.read("a.sql", text);
        db
    }

    #[test]
    fn the_last_word_counts() {
        let db = read(
            r#"
            create table if not exists public.orders ( -- the shop's; orders
              id uuid primary key default gen_random_uuid(), user_id uuid references auth.users(id) on delete cascade,
              total numeric(10,2) check (total > 0), note text default 'a;b, (c'
            );
            create temp table scratch (id int);
            alter table orders disable row level security;
            create policy "Everyone; really" on public.orders for select to anon, authenticated using (true);
            create policy mine on orders using ((select auth.uid()) = user_id) with check (auth.uid() = user_id);
            ALTER TABLE ONLY public.orders ENABLE ROW LEVEL SECURITY, ADD COLUMN paid boolean;
            drop policy if exists "Everyone; really" on orders;
            alter table orders rename to purchases;
            do $$ begin
              create policy late on purchases for update using (auth.uid() is not null);
            exception when duplicate_object then null; end $$;
            "#,
        );
        assert_eq!(db.tables.len(), 1);
        let t = &db.tables["public.purchases"];
        assert_eq!(t.columns, ["id", "user_id", "total", "note", "paid"]);
        assert_eq!(t.people, ["user_id"]);
        assert!(t.rules && t.reachable() && db.supabase);
        assert_eq!(t.place.line, 2);
        let [mine, late] = &t.policies[..] else {
            panic!("{:?}", t.policies)
        };
        assert_eq!(mine.own(Verb::Delete).as_deref(), Some("user_id"));
        assert_eq!(late.open(Verb::Update), Who::SignedIn);
        assert_eq!(late.open(Verb::Select), Who::Some);
        assert_eq!(late.place.line, 14);
    }

    #[test]
    fn conditions_are_read_as_they_work() {
        for (text, who) in [
            ("true", Who::Everyone),
            (" ( (TRUE) ) ", Who::Everyone),
            ("auth.uid() = user_id or true", Who::Everyone),
            ("bucket_id = 'avatars'", Who::Everyone),
            ("auth.uid() IS NOT NULL", Who::SignedIn),
            ("(select auth.uid()) is not null", Who::SignedIn),
            ("(auth.role() = 'authenticated'::text)", Who::SignedIn),
            (
                "bucket_id = 'a' and auth.role() = 'authenticated'",
                Who::SignedIn,
            ),
            ("true and auth.uid() = user_id", Who::Some),
            ("auth.role() = 'service_role'", Who::Some),
            ("note = 'x or true'", Who::Some),
            ("status = 'published'", Who::Some),
            ("exists (select 1 from a where true)", Who::Some),
        ] {
            assert_eq!(opens(text), who, "{text}");
        }
        for (text, column) in [
            ("auth.uid() = user_id", Some("user_id")),
            ("(user_id = ( SELECT auth.uid() AS uid))", Some("user_id")),
            ("auth.uid()::text = owner", Some("owner")),
            ("auth.uid() = id and auth.uid() is not null", Some("id")),
            ("auth.uid() = user_id and status = 'pending'", None),
            ("auth.uid() = user_id or is_admin()", Some("user_id")),
            ("is_admin() or team_id = 3", None),
        ] {
            assert_eq!(own_column(text).as_deref(), column, "{text}");
        }
    }

    #[test]
    fn rights_and_functions_are_followed() {
        let db = read(
            r#"
            create table profiles (id uuid primary key, name text, is_admin boolean);
            create table logs (id int);
            revoke update on table public.profiles from authenticated, anon;
            grant update (name) on public.profiles to authenticated;
            revoke all on logs from public, anon, authenticated;
            create or replace function public.add_points(p_user uuid, p_amount int default 1) returns void
              language plpgsql security definer set search_path = public as $fn$
              begin -- auth.uid() is not looked at
                update profiles set points = points + p_amount where id = p_user;
              end $fn$;
            create function f2() returns trigger as $$ begin return new; end; $$ language plpgsql;
            revoke execute on function f2() from public;
            insert into storage.buckets (id, name, public) values ('docs', 'docs', true), ('pics','pics',false);
            update storage.buckets set public = false where id = 'docs';
            "#,
        );
        let t = &db.tables["public.profiles"];
        assert!(!t.may("authenticated", Verb::Update).has("is_admin"));
        assert!(t.may("authenticated", Verb::Update).has("name"));
        assert!(t.may("authenticated", Verb::Select).has("is_admin"));
        assert!(!db.tables["public.logs"].reachable());
        let f = &db.functions["public.add_points"];
        assert!(f.definer && !f.closed && !f.body.contains("auth.uid"));
        assert_eq!(
            f.args,
            [
                ("p_user".into(), "uuid".into()),
                ("p_amount".into(), "int".into())
            ]
        );
        assert!(db.functions["public.f2"].closed);
        assert_eq!(db.functions["public.f2"].returns, "trigger");
        assert!(!db.buckets["docs"].public && db.buckets.len() == 2);
    }

    #[test]
    fn rules_can_be_switched_on_in_a_loop_or_for_every_new_table() {
        let db = read(
            "create table a (id int); create table b (id int); create table c (id int);
             do $$ declare t text; begin foreach t in array array['a','b'] loop execute format('alter table public.%I enable row level security', t); end loop; end $$;",
        );
        let on: Vec<_> = db
            .tables
            .values()
            .filter(|t| t.rules)
            .map(|t| &*t.name)
            .collect();
        assert_eq!(on, ["a", "b"]);
        let db = read(
            "create function on_new() returns event_trigger language plpgsql as $$ begin execute format('alter table %s enable row level security', x); end $$;
             create event trigger always on ddl_command_end execute function on_new();
             create table later (id int);",
        );
        assert!(db.tables["public.later"].rules);
    }

    #[test]
    fn odd_files_are_read_without_trouble() {
        for text in [
            "",
            ";;;",
            "create table",
            "create table x (",
            "create policy \"a",
            "do $$",
            "$a$ $b$",
            "grant",
            "revoke all on",
            "é $1 'ü",
            "alter table é enable row level security",
            "create policy p on t using (true",
            "/* /* */",
            "insert into storage.buckets (id) values ('x'",
        ] {
            read(text);
        }
    }
}
