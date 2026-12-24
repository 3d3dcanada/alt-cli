//! What the page's own scripts give away, and whether the addresses they name
//! answer a stranger.
//!
//! An address that may hold people's records is opened only on this computer or
//! where the owner said that the records were made for the test. Then the
//! answer is counted and the names of its fields are read; no value is kept,
//! shown or written to the record.
use super::*;
use crate::redteam::rules;

/// Built scripts are large. Keys can stand anywhere in them.
const MAX_SCRIPT: usize = 4 * 1024 * 1024;
const MAX_SCRIPTS: usize = 12;
const MAX_MAPS: usize = 4;
/// Enough to see what kind of answer it is.
const MAX_ANSWER: usize = 64 * 1024;
const MAX_LISTS: usize = 24;
const MAX_NUMBERED: usize = 6;
const MAX_TABLES: usize = 10;

type Add<'a> = dyn FnMut(&str, Severity, &str, &Url, String, &str, &str) + Send + 'a;

macro_rules! patterns {
    ($($name:ident = $text:expr;)*) => {
        $(static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).expect("constant"));)*
    };
}
patterns! {
    SCRIPT = r#"(?i)<script\b[^>]*\bsrc\s*=\s*["']([^"'<>]+)["']|<link\b[^>]*\bhref\s*=\s*["']([^"'<>]+\.m?js)["']"#;
    PATHS = r#"["'`](/(?:[\w-]+/){0,2}(?:api|rest|trpc|admin)(?:/[\w.-]+)*/?)(?:(\$\{)|\?(\w{0,20}id)=)?"#;
    TABLE = r#"\.from\(\s*["'`]([a-z][a-z0-9_]{1,60})["'`]\s*\)"#;
    // On one's own computer, an address counts when the key comes right after it.
    DATABASE_AT = r#"(https://[a-z0-9-]{8,40}\.supabase\.(?:co|in))\b|["'`](http://(?:127\.0\.0\.1|localhost):\d{2,5})/?["'`][^"'`]{0,20}["'`](?:eyJ|sb_publishable_)"#;
    PUBLIC_KEY = r"\b(eyJ[\w-]{10,}\.eyJ[\w-]{10,}\.[\w-]{16,}|sb_publishable_[\w-]{16,})";
    MAP = r"(?m)//[#@]\s*sourceMappingURL=(\S+)\s*$";
    // Fields that say something about a person.
    PRIVATE = r"(?i)^(?:.*e_?mail(?:_?address)?|(?:.*_)?(?:phone|mobile|tel)(?:_?number)?|(?:.*_)?(?:home|shipping|billing|street|postal)_?address\d?|address|birth_?(?:day|date)|date_?of_?birth|dob|ssn|passport.*|salary|iban|card_?number|password.*|(?:.*_)?(?:access|refresh|reset|api|auth)_?(?:token|key)|diagnosis|medical.*)$";
    WORST = r"(?i)password|token|_?key$|ssn|card|iban|passport|medical|diagnosis";
    // Shops, places and teams want to be found.
    MEANT = r"(?i)store|shop|location|venue|compan|business|team|staff|director|dealer|product|catalog|event|listing|partner|sponsor|branch|office|vendor|supplier|contact-?info|config|settings|health|status";
    FIELDS = r#""(\w{1,60})"\s*:"#;
    AI = r"(?i)(?:^|[/_-])(?:ai|chat|completions?|generate\w*|assistant|gpt|llm|ask|prompt|summari[sz]e|transcribe|image-?gen\w*)(?:[/_-]|$)";
    DOOR = r#"(?i)type\s*=\s*["']?password|\b(?:log|sign)[ -]?in\b|connexion|unauthori[sz]ed|forbidden|not allowed"#;
    ADMIN_WORDS = r"(?i)<(?:table|form)\b|\b(?:users|orders|customers|settings|dashboard|revenue)\b";
    PERSONAL_TABLE = r"^(?:\w+_)?(?:orders?|payments?|invoices?|messages?|conversations?|customers?|patients?|clients?|leads|contacts?|subscriptions?|bookings?|appointments?|documents?|children|addresses|submissions?|api_keys?|tokens)$";
    PEOPLE_TABLE = r"^(?:\w+_)?(?:users?|profiles?|accounts?|members?)$";
}
/// Addresses many apps have, asked for even when no script names them.
const LISTS: [&str; 13] = [
    "/api/chat",
    "/api/ai",
    "/api/generate",
    "/api/users",
    "/api/orders",
    "/api/customers",
    "/api/profiles",
    "/api/messages",
    "/api/payments",
    "/api/bookings",
    "/api/leads",
    "/api/admin/users",
    "/api/admin/orders",
];

/// Collected from pages and scripts while they are read.
#[derive(Default)]
pub struct Scripts {
    files: BTreeSet<String>,
    paths: BTreeSet<String>,
    /// Addresses that go on with a number: `/api/orders/` and `/api/orders?id=`.
    numbered: BTreeSet<String>,
    tables: BTreeSet<String>,
    database: Option<String>,
    key: Option<String>,
    seen: BTreeSet<String>,
}
impl Scripts {
    /// A page: its script files, and what is written into it.
    pub fn page(&mut self, url: &Url, body: &str, add: &mut Add) {
        for c in SCRIPT.captures_iter(body) {
            let to = c.get(1).or(c.get(2)).map_or("", |m| m.as_str());
            if let Ok(to) = url.join(to)
                && to.origin() == url.origin()
            {
                self.files.insert(to.to_string());
            }
        }
        self.text(url, body, add);
    }
    /// A link to such an address, for later.
    pub fn door(&mut self, path: &str) {
        self.paths.insert(path.trim_end_matches('/').to_owned());
    }
    fn text(&mut self, url: &Url, body: &str, add: &mut Add) {
        for hit in rules::page_secrets(body) {
            let value = &body[hit.range];
            if self.seen.insert(value.to_owned()) {
                let count = value.chars().count();
                add(
                    hit.secret.id,
                    hit.secret.severity,
                    &format!("{} is in what every visitor downloads", hit.secret.name),
                    url,
                    format!("{count} characters long. The key itself is not in this report"),
                    "Replace it now where it was issued. Then let your own server use the new one and keep it out of everything the page loads.",
                    // Not the key: this name is part of the finding's ID.
                    hit.secret.name,
                );
            }
        }
        for c in PATHS.captures_iter(body) {
            let path = c[1].to_owned();
            if path.contains("..") || path.len() > 120 || super::changes(&path) {
                continue;
            }
            if let Some(name) = c.get(3) {
                self.numbered.insert(format!("{path}?{}=", name.as_str()));
            } else if c.get(2).is_some() || path.ends_with('/') {
                self.numbered
                    .insert(format!("{}/", path.trim_end_matches('/')));
            }
            self.paths.insert(path.trim_end_matches('/').to_owned());
        }
        if let Some(m) = DATABASE_AT
            .captures(body)
            .and_then(|c| c.get(1).or(c.get(2)))
        {
            self.database.get_or_insert_with(|| m.as_str().to_owned());
            self.tables
                .extend(TABLE.captures_iter(body).map(|c| c[1].to_owned()));
        }
        if self.key.is_none() {
            self.key = PUBLIC_KEY
                .find_iter(body)
                .map(|m| m.as_str())
                .find(|k| rules::key_role(k).as_deref() == Some("anon"))
                .map(str::to_owned);
        }
    }
}

/// What an answer holds: how many records, and which fields about a person.
fn records(answer: &Answer) -> Option<(usize, Vec<String>, bool)> {
    let body = answer.body.trim_start();
    if answer.status != 200 || answer.html() || !body.starts_with(['[', '{']) {
        return None;
    }
    let names = |value: &Value| -> Vec<String> {
        let mut names: Vec<_> = value
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, v)| !v.is_null())
            .map(|(k, _)| k.clone())
            .collect();
        // `{ "user": { "email": … } }`
        for inner in value.as_object().into_iter().flat_map(|o| o.values()) {
            names.extend(
                inner
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(k, _)| k.clone()),
            );
        }
        names.retain(|n| PRIVATE.is_match(n));
        names.sort();
        names.dedup();
        names
    };
    if let Ok(value) = serde_json::from_str::<Value>(body) {
        let list = value.as_array().or_else(|| {
            value
                .as_object()?
                .values()
                .filter_map(Value::as_array)
                .max_by_key(|l| l.len())
        });
        return match list.filter(|l| l.iter().any(Value::is_object)) {
            Some(list) => Some((list.len(), names(&list[0]), true)),
            None => Some((1, names(&value), false)),
        };
    }
    // Only its beginning was read. The names are enough.
    let mut counts = BTreeMap::<&str, usize>::new();
    for c in FIELDS.captures_iter(body) {
        let name = c.get(1).map_or("", |m| m.as_str());
        if PRIVATE.is_match(name) {
            *counts.entry(name).or_default() += 1;
        }
    }
    let most = counts.values().max().copied()?;
    Some((
        most,
        counts.keys().map(|n| (*n).to_owned()).collect(),
        most > 1,
    ))
}
fn named(fields: &[String]) -> String {
    fields
        .iter()
        .take(6)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ")
}

/// Read the scripts and try the doors they name.
pub async fn look(
    visitor: &mut Visitor<'_>,
    others: &[Target],
    again: &[String],
    nowhere: Option<&Answer>,
    scripts: &mut Scripts,
    add: &mut Add<'_>,
    progress: &impl Fn(String),
) -> Result<()> {
    let target = &visitor.target.clone();
    let base = Url::parse(&target.origin)?;
    let files: Vec<_> = scripts.files.iter().cloned().collect();
    if files.len() > MAX_SCRIPTS {
        visitor.left.push(format!(
            "{} more script(s) after the first {MAX_SCRIPTS}",
            files.len() - MAX_SCRIPTS
        ));
    }
    let mut maps = 0;
    for file in files.iter().take(MAX_SCRIPTS) {
        let url = Url::parse(file)?;
        progress(format!("Reading the script {}", url.path()));
        let Some(answer) = visitor.ask(&url, None, MAX_SCRIPT).await? else {
            continue;
        };
        if answer.status != 200 || answer.html() {
            continue;
        }
        if answer.body.len() >= MAX_SCRIPT {
            visitor.left.push(format!(
                "the end of {}, which is over 4 MB",
                crate::redteam::one_line(url.path(), 100)
            ));
        }
        scripts.text(&url, &answer.body, add);
        let map = MAP
            .captures_iter(&answer.body)
            .last()
            .map(|c| c[1].to_owned())
            .or_else(|| answer.header("sourcemap").map(str::to_owned));
        let Some(map) = map.filter(|_| maps < MAX_MAPS) else {
            continue;
        };
        maps += 1;
        let inline = map.starts_with("data:");
        let (place, open) = if inline {
            (url.clone(), true)
        } else {
            let Ok(to) = url.join(&map) else { continue };
            if to.origin() != base.origin() {
                continue;
            }
            let there = visitor.ask(&to, None, MAX_ANSWER).await?;
            let open = there.is_some_and(|a| {
                a.status == 200
                    && !a.html()
                    && a.body.contains("\"version\"")
                    && a.body.contains("\"sources\"")
                    || a.status == 200
                        && !a.html()
                        && a.body.trim_start().starts_with("{\"version\":3")
            });
            (to, open)
        };
        if open {
            add(
                "file.source-map",
                Low,
                "The page gives away its code as you wrote it",
                &place,
                if inline {
                    "The map is part of the script"
                } else {
                    "The map to the original code can be opened"
                }
                .into(),
                "Switch source maps off for the build you publish, or keep them where only you can read them.",
                "",
            );
        }
    }

    admin(visitor, &base, nowhere, scripts, add).await?;
    doors(visitor, target, &base, again, scripts, add, progress).await?;
    tables(visitor, others, scripts, add).await
}

/// Whether two answers are the same page, as those of an app that is built in
/// the browser are at every address.
fn same_page(a: &Answer, b: &Answer) -> bool {
    a.status == b.status && a.body.len().abs_diff(b.body.len()) < 64 && a.html() == b.html()
}

async fn admin(
    visitor: &mut Visitor<'_>,
    base: &Url,
    nowhere: Option<&Answer>,
    scripts: &Scripts,
    add: &mut Add<'_>,
) -> Result<()> {
    let mut paths = BTreeSet::from(["/admin".to_owned()]);
    paths.extend(
        scripts
            .paths
            .iter()
            .filter(|p| p.contains("/admin") && !p.contains("/api"))
            .take(3)
            .cloned(),
    );
    let mut built_in_the_page = false;
    for path in paths {
        let url = base.join(&path)?;
        let Some((at, answer)) = visitor.page(&url, None).await? else {
            continue;
        };
        if answer.status != 200 || at.path() != url.path() {
            // Refused, or sent to the door.
            visitor.looked.insert(bare(&url));
            continue;
        }
        if nowhere.is_some_and(|n| same_page(n, &answer)) {
            built_in_the_page = true;
            continue;
        }
        if answer.html() && !DOOR.is_match(&answer.body) && ADMIN_WORDS.is_match(&answer.body) {
            add(
                "app.open-admin",
                High,
                "The admin page opens for a visitor who is not signed in",
                &url,
                format!(
                    "It answered with {} bytes and no sign-in",
                    answer.body.len()
                ),
                "Let the server ask who is there, and whether that person is an admin, before it sends the page or any of its data.",
                "",
            );
        }
    }
    if built_in_the_page && scripts.paths.iter().any(|p| p.contains("admin")) {
        visitor.left.push(
            "whether the admin page is protected: it is put together in the browser, so look at the addresses it takes its data from".into(),
        );
    }
    Ok(())
}

async fn doors(
    visitor: &mut Visitor<'_>,
    target: &Target,
    base: &Url,
    again: &[String],
    scripts: &Scripts,
    add: &mut Add<'_>,
    progress: &impl Fn(String),
) -> Result<()> {
    let mut paths: Vec<String> = Vec::new();
    let mut want = |path: &str| {
        let path = path.trim_end_matches('/').to_owned();
        if !path.is_empty() && !paths.contains(&path) {
            paths.push(path);
        }
    };
    // Where something was found before comes first.
    for url in again.iter().filter_map(|p| Url::parse(p).ok()) {
        if is_door(url.path()) && url.origin() == base.origin() {
            want(url.path());
        }
    }
    for path in scripts
        .paths
        .iter()
        .filter(|p| p.contains("/api") || p.contains("/rest"))
    {
        want(path);
    }
    for path in LISTS {
        want(path);
    }
    // Asking an AI costs money, so its address is only opened, never asked.
    for path in paths.iter().filter(|p| AI.is_match(p)).take(6) {
        let url = base.join(path)?;
        let Some(answer) = visitor.ask(&url, None, MAX_ANSWER).await? else {
            continue;
        };
        match answer.status {
            200 | 400 | 422 if !answer.html() && !DOOR.is_match(&answer.body) => add(
                "app.open-ai",
                Medium,
                "The AI's address answers a visitor who is not signed in",
                &url,
                format!(
                    "It answered an empty visit with status {}. No question was sent",
                    answer.status
                ),
                "Ask who is calling before the AI is asked, count the calls of each person and day, and set a spending limit where you bought the AI.",
                "",
            ),
            401 | 403 => {}
            404 => {}
            _ => visitor.left.push(format!(
                "whether {} asks for a sign-in: it only takes data, and this check sends none",
                crate::redteam::one_line(path, 100)
            )),
        }
    }
    paths.retain(|p| !AI.is_match(p));
    if !target.may_open_records() {
        visitor.left.push(
            "addresses that may hold customers' records: they are only opened on a copy, or when you say that the records were made for the test".into(),
        );
        return Ok(());
    }
    if paths.len() > MAX_LISTS {
        visitor.left.push(format!(
            "{} more address(es) named in scripts",
            paths.len() - MAX_LISTS
        ));
    }
    progress("Asking for lists as a stranger".into());
    let mut numbered: Vec<String> = scripts.numbered.iter().cloned().collect();
    // Where a record was opened by its number before.
    for url in again.iter().filter_map(|p| Url::parse(p).ok()) {
        if is_door(url.path())
            && url.origin() == base.origin()
            && !super::changes(url.path())
            && let Some((name, _)) = url.query_pairs().next()
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            let start = format!("{}?{name}=", url.path());
            numbered.retain(|n| *n != start);
            numbered.insert(0, start);
        }
    }
    for path in paths.iter().take(MAX_LISTS) {
        let url = base.join(path)?;
        let Some(answer) = visitor.ask(&url, None, MAX_ANSWER).await? else {
            continue;
        };
        let parent = path.rsplit_once('/').map_or("", |(parent, last)| {
            if last.bytes().all(|b| b.is_ascii_digit()) {
                parent
            } else {
                ""
            }
        });
        if !parent.is_empty() {
            // It was found by its number before.
            let start = format!("{parent}/");
            numbered.retain(|n| *n != start);
            numbered.insert(0, start);
            continue;
        }
        let Some((count, fields, list)) = records(&answer) else {
            continue;
        };
        let start = format!("{path}/");
        if list && !numbered.contains(&start) && path.contains("/api") {
            numbered.push(start);
        }
        if fields.is_empty() || !list || MEANT.is_match(path) {
            continue;
        }
        let worst = fields.iter().any(|f| WORST.is_match(f));
        add(
            "app.open-data",
            if worst || path.contains("admin") {
                Critical
            } else {
                High
            },
            &format!("Anyone can download a list of people at {path}"),
            &url,
            format!(
                "{}{count} record(s) came without a sign-in. Fields about a person: {}",
                if answer.body.len() >= MAX_ANSWER {
                    "At least "
                } else {
                    ""
                },
                named(&fields)
            ),
            "Ask on the server who is signed in before anything is answered, and give people only what is their own.",
            "",
        );
    }
    // Two neighbours' records, to know that counting up works.
    for path in numbered
        .iter()
        .filter(|p| !MEANT.is_match(p))
        .take(MAX_NUMBERED)
    {
        let mut bodies = Vec::new();
        let mut fields = Vec::new();
        for number in ["1", "2"] {
            let url = base.join(&format!("{path}{number}"))?;
            let Some(answer) = visitor.ask(&url, None, MAX_ANSWER).await? else {
                break;
            };
            match records(&answer) {
                // A question to a database answers with a list of one.
                Some((1, names, list)) if !names.is_empty() && (!list || path.ends_with('=')) => {
                    bodies.push(answer.body);
                    fields = names;
                }
                _ => break,
            }
        }
        if let [first, second] = &bodies[..]
            && first != second
        {
            add(
                "app.by-number",
                High,
                &format!("Anyone can open other people's records by counting up {path}1"),
                &base.join(&format!("{path}1"))?,
                format!(
                    "Numbers 1 and 2 both answered without a sign-in. Fields about a person: {}",
                    named(&fields)
                ),
                "Ask on the server who is signed in, and whether the record is theirs, each time. A longer number is no protection.",
                "",
            );
        }
    }
    Ok(())
}
/// Addresses this part looks at by itself, with little of each answer read.
pub fn is_door(path: &str) -> bool {
    path.contains("/api/") || path.contains("/rest/")
}

/// Ask the app's own database how many rows a stranger may read. The answer to
/// a HEAD request has a number and no row in it.
async fn tables(
    visitor: &mut Visitor<'_>,
    others: &[Target],
    scripts: &Scripts,
    add: &mut Add<'_>,
) -> Result<()> {
    let Some(origin) = &scripts.database else {
        return Ok(());
    };
    let Some(target) = others.iter().find(|t| t.origin == *origin) else {
        visitor.left.push(format!(
            "{origin}, the app's database: it is another address and needs its own permission"
        ));
        return Ok(());
    };
    if !target.may_open_records() {
        visitor.left.push(format!(
            "{origin}, the app's database: it is only asked when its records were made for the test"
        ));
        return Ok(());
    }
    let Some(key) = &scripts.key else {
        return Ok(());
    };
    let wanted: Vec<_> = scripts
        .tables
        .iter()
        .filter_map(|t| {
            if PEOPLE_TABLE.is_match(t) {
                Some((t, "email"))
            } else {
                PERSONAL_TABLE.is_match(t).then_some((t, "id"))
            }
        })
        .collect();
    let client = client(target)?;
    for (table, column) in wanted.into_iter().take(MAX_TABLES) {
        ensure!(!visitor.cancel.load(Ordering::Relaxed), "Stopped");
        ensure!(
            !target.expired(crate::redteam::now()),
            "The permission to test {origin} has run out"
        );
        if visitor.asked >= MAX_REQUESTS {
            break;
        }
        tokio::time::sleep(visitor.pause).await;
        visitor.asked += 1;
        let url = Url::parse(&format!("{origin}/rest/v1/{table}?select={column}&limit=1"))?;
        let answer = client
            .head(url.clone())
            .header("apikey", key)
            .header("Prefer", "count=exact")
            .send()
            .await;
        let Ok(answer) = answer else {
            visitor.left.push(format!("{origin}, which gave no answer"));
            return Ok(());
        };
        let status = answer.status().as_u16();
        visitor
            .log
            .push(json!({"method": "HEAD", "url": url.as_str(), "status": status}));
        let place = Url::parse(&bare(&url))?;
        visitor.looked.insert(place.to_string());
        let rows = answer
            .headers()
            .get("content-range")
            .and_then(|v| v.to_str().ok()?.rsplit('/').next()?.parse::<u64>().ok())
            .unwrap_or(0);
        if matches!(status, 200 | 206) && rows > 0 {
            add(
                "app.open-table",
                High,
                &format!("Anyone can read {rows} row(s) of the table \"{table}\""),
                &place,
                format!(
                    "Asked with the key from the page, and only for the number. The column \"{column}\" can be read"
                ),
                &format!(
                    "Run: alter table {table} enable row level security; then let people read their own rows only."
                ),
                "",
            );
        }
    }
    Ok(())
}
