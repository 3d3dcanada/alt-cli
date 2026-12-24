//! What goes wrong in web apps: database rules that let everybody in, server
//! addresses that ask nobody who he is, prices and roles the browser may set,
//! and master keys in the page. All of it is read from the project's files.
//!
//! Every check here has look-alikes in its tests that must stay silent. Where
//! the files do not settle a question, the finding says "look at it", and what
//! was not in the project is named as not covered.
mod code;
mod db;
mod firebase;
mod handlers;
mod sql;

use super::{Found, Severity, Sure};
use code::Code;
use handlers::{Maybe, Shape, Side};
use regex::Regex;
use sql::{Database, Place};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

/// SQL is kept until every file was seen. More than this is no app's schema.
const MAX_SQL: usize = 32 * 1024 * 1024;
/// A line this long was written by a build and not by a person.
const LONG_LINE: usize = 5000;

#[allow(clippy::too_many_arguments)]
fn found(
    check: &str,
    severity: Severity,
    sure: Sure,
    title: String,
    place: &Place,
    shown: impl Into<String>,
    fix: impl Into<String>,
    key: &str,
) -> Found {
    Found {
        check: check.into(),
        severity,
        sure,
        title,
        place: place.file.clone(),
        line: Some(place.line as u64),
        shown: shown.into().chars().take(300).collect(),
        fix: fix.into(),
        key: key.into(),
    }
}
/// A name from the project, fit to stand in a sentence. A name can be written
/// to be read as an order, and sentences are passed on to people and to AIs.
fn plain_name(name: &str) -> String {
    name.chars()
        .take(80)
        .map(|c| {
            if c.is_alphanumeric() || "_-./:[]{}()*$@=".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}
/// The first names of a list, and how many more there are.
fn words<'a>(list: impl IntoIterator<Item = &'a str>, most: usize) -> String {
    let all: Vec<_> = list.into_iter().collect();
    let shown = all.iter().take(most).copied().collect::<Vec<_>>();
    match all.len().saturating_sub(most) {
        0 => match shown.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
            _ => shown.concat(),
        },
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

/// One server file's results, until the whole project was read.
struct Waiting {
    path: String,
    all: Vec<Maybe>,
    /// Imported names and where they come from.
    imports: Vec<(String, String)>,
}

/// Reads a project's files one by one, and judges them when all were seen.
pub struct Reader {
    shape: Shape,
    /// Functions that let calls without any token through, and where it says so.
    open_functions: BTreeMap<String, String>,
    all_open: Option<String>,
    functions: Vec<(String, String)>,
    sql: Vec<(String, String)>,
    sql_bytes: usize,
    supabase: bool,
    firebase: bool,
    firebase_rules: bool,
    out: Vec<Found>,
    /// What the page writes to a table. The table's own rules decide about it.
    pages: Vec<Found>,
    /// Tables whose rules were read.
    judged: BTreeSet<String>,
    waiting: Vec<Waiting>,
    /// Files that export a database client with the master key.
    masters: Vec<(String, String)>,
    guarded: bool,
    server: usize,
    knows_admin: bool,
    shows_admin: Option<Place>,
    skipped: usize,
    now: i64,
}

const SOURCE: [&str; 11] = [
    ".js", ".jsx", ".ts", ".tsx", ".mjs", ".cjs", ".mts", ".vue", ".svelte", ".html", ".py",
];

impl Reader {
    pub fn new(files: &[String], now: i64) -> Self {
        Self {
            shape: Shape::of(files),
            open_functions: BTreeMap::new(),
            all_open: None,
            functions: Vec::new(),
            sql: Vec::new(),
            sql_bytes: 0,
            supabase: files.iter().any(|f| f.ends_with("supabase/config.toml")),
            firebase: false,
            firebase_rules: false,
            out: Vec::new(),
            pages: Vec::new(),
            judged: BTreeSet::new(),
            waiting: Vec::new(),
            masters: Vec::new(),
            guarded: false,
            server: 0,
            knows_admin: false,
            shows_admin: None,
            skipped: 0,
            now,
        }
    }
    pub fn read(&mut self, path: &str, text: &str) {
        let name = path.rsplit('/').next().unwrap_or(path);
        if name.ends_with(".sql") {
            // The way back is not where the database stands.
            if name == "down.sql" || name.ends_with(".down.sql") {
                return;
            }
            self.sql_bytes += text.len();
            if self.sql_bytes <= MAX_SQL {
                self.sql.push((path.into(), text.into()));
            } else {
                self.skipped += 1;
            }
            return;
        }
        if path.ends_with("supabase/config.toml") {
            self.config(path, text);
            return;
        }
        if firebase::is_rules(path, text) {
            self.firebase_rules = true;
            self.knows_admin |= text.to_lowercase().contains("admin");
            self.out.extend(firebase::judge(path, text, self.now));
            return;
        }
        if firebase::is_database(path)
            && let Ok(value) = serde_json::from_str::<serde_json::Value>(&without_comments(text))
            && value.get("rules").is_some()
        {
            self.firebase_rules = true;
            self.out
                .extend(firebase::judge_database(path, text, &value, self.now));
            return;
        }
        if name == "package.json" || name.ends_with(".sh") || path.contains(".github/workflows/") {
            self.supabase |= text.contains("\"@supabase/");
            self.firebase |= text.contains("\"firebase\"");
            self.deploys(path, text);
            return;
        }
        if !SOURCE.iter().any(|end| name.ends_with(end)) {
            return;
        }
        if text.lines().any(|l| l.len() > LONG_LINE) {
            // Built files. Keys in them are still looked for, line by line.
            return;
        }
        self.supabase |= text.contains("@supabase/");
        self.firebase |= text.contains("firebase/firestore") || text.contains("firebase/database");
        self.source(path, text);
    }

    fn config(&mut self, path: &str, text: &str) {
        let Ok(value) = toml::from_str::<toml::Value>(text) else {
            return;
        };
        let functions = value.get("functions").and_then(toml::Value::as_table);
        for (name, settings) in functions.into_iter().flatten() {
            if settings.get("verify_jwt").and_then(toml::Value::as_bool) == Some(false) {
                let line = text
                    .lines()
                    .position(|l| l.trim() == format!("[functions.{name}]"))
                    .map_or(1, |n| n + 1);
                self.open_functions
                    .insert(name.clone(), format!("{path}:{line}"));
            }
        }
    }
    fn deploys(&mut self, path: &str, text: &str) {
        static DEPLOY: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"functions\s+deploy\b([^\n&;|]*?)--no-verify-jwt").expect("constant")
        });
        for c in DEPLOY.captures_iter(text) {
            let line = code::line_of(text, c.get(0).map_or(0, |m| m.start()));
            let place = format!("{path}:{line}");
            match c[1]
                .split_whitespace()
                .find(|w| !w.starts_with('-') && !w.contains('$'))
            {
                Some(name) => {
                    self.open_functions.insert(name.into(), place);
                }
                None => self.all_open = Some(place),
            }
        }
    }

    fn source(&mut self, path: &str, text: &str) {
        let python = path.ends_with(".py");
        let code = Code::new(text, python);
        if !python {
            self.out.extend(handlers::built_in(path, &code));
        }
        if handlers::function_name(path).is_some() {
            // The settings file can come later; these wait for it.
            self.functions.push((path.into(), text.into()));
            return;
        }
        match self.shape.side(path, text) {
            Side::Browser if !python => {
                // Server files may use a client that a page file makes.
                self.masters.extend(
                    handlers::service_clients(&code)
                        .into_iter()
                        .map(|name| (path.to_owned(), name)),
                );
                for f in handlers::browser(path, &code) {
                    match f.check.starts_with("page.sets-") {
                        true => self.pages.push(f),
                        false => self.out.push(f),
                    }
                }
                static SHOWS: LazyLock<Regex> = LazyLock::new(|| {
                    Regex::new(r#"(?i)\brole\s*[!=]={1,2}\s*["']admin["']|\bisAdmin\s*(?:&&|\?[^.])|!\s*isAdmin\b"#)
                        .expect("constant")
                });
                if self.shows_admin.is_none()
                    && let Some(m) = SHOWS.find_iter(&code.text).find(|m| {
                        // `role === 'admin' ? 'Team lead' : …` only picks a word to show.
                        code.text[m.end()..]
                            .trim_start()
                            .strip_prefix('?')
                            .is_none_or(|r| !r.trim_start().starts_with(['"', '\'', '`']))
                    })
                {
                    self.shows_admin = Some(Place {
                        file: path.into(),
                        line: code::line_of(text, m.start()),
                    });
                }
            }
            _ => self.server_file(path, &code, None),
        }
    }
    fn server_file(&mut self, path: &str, code: &Code, off: Option<&str>) {
        self.guarded |= handlers::guards(path, code);
        self.masters.extend(
            handlers::service_clients(code)
                .into_iter()
                .map(|name| (path.to_owned(), name)),
        );
        self.out.extend(handlers::self_written(path, code));
        let (count, all) = handlers::server(path, code, off);
        if count == 0 {
            return;
        }
        self.server += count;
        self.knows_admin |= code.text.to_lowercase().contains("admin");
        if !all.is_empty() {
            self.waiting.push(Waiting {
                path: path.into(),
                imports: imports(&code.text),
                all,
            });
        }
    }

    /// Everything that was found, and what could not be judged.
    pub fn finish(mut self) -> (Vec<Found>, Vec<String>) {
        for (path, text) in std::mem::take(&mut self.functions) {
            let name = handlers::function_name(&path)
                .unwrap_or_default()
                .to_owned();
            let off = self
                .open_functions
                .get(&name)
                .or(self.all_open.as_ref())
                .cloned();
            self.server_file(&path, &Code::new(&text, false), off.as_deref());
        }
        for waiting in std::mem::take(&mut self.waiting) {
            for mut maybe in waiting.all {
                // An imported client counts when it was made with the master key.
                if let Some(name) = &maybe.client
                    && !self.is_master(&waiting.path, name, &waiting.imports)
                {
                    continue;
                }
                // Something in front of every address may ask who is there.
                if maybe.sign_in && self.guarded {
                    maybe.found.sure = Sure::Look;
                    maybe.found.severity = super::sweep::lower(maybe.found.severity);
                    maybe.found.shown = format!(
                        "{}. A check that stands in front of several addresses is in the project; see whether it covers this one",
                        maybe.found.shown
                    );
                }
                self.out.push(maybe.found);
            }
        }
        let mut notes = Vec::new();
        self.databases(&mut notes);
        for f in std::mem::take(&mut self.pages) {
            let table = f.key.split(' ').next().unwrap_or_default();
            if !self.judged.contains(table) {
                self.out.push(f);
            }
        }
        if self.firebase && !self.firebase_rules {
            notes.push(
                "the Firebase rules: the project uses Firebase, and no rules file is in it".into(),
            );
        }
        if self.skipped > 0 {
            notes.push(format!(
                "{} SQL file(s): there is too much SQL here",
                self.skipped
            ));
        }
        if let Some(place) = self.shows_admin.take()
            && !self.knows_admin
            && (self.server > 0 || !self.sql.is_empty() || self.firebase_rules)
        {
            self.out.push(found(
                "admin.page-only",
                Severity::Medium,
                Sure::Look,
                "Only the page itself seems to know who is an admin".into(),
                &place,
                "Neither the server files nor the database rules in this project say the word",
                "Let the server or the row rules check the role each time admin data is asked for. Whatever the page hides, a visitor can still ask for.",
                "",
            ));
        }
        self.out
            .sort_by(|a, b| (&a.place, a.line, &a.check).cmp(&(&b.place, b.line, &b.check)));
        let mut seen = BTreeSet::new();
        self.out
            .retain(|f| seen.insert((f.check.clone(), f.place.clone(), f.key.clone())));
        (self.out, notes)
    }
    fn is_master(&self, path: &str, name: &str, imports: &[(String, String)]) -> bool {
        let named: Vec<_> = self.masters.iter().filter(|(_, n)| n == name).collect();
        if named.is_empty() {
            return false;
        }
        if named.iter().any(|(file, _)| file == path) {
            return true;
        }
        let Some((_, from)) = imports.iter().find(|(n, _)| n == name) else {
            return false;
        };
        let from = from.trim_start_matches(['.', '/', '@', '~']);
        named.iter().any(|(file, _)| {
            let stem = file.rsplit_once('.').map_or(&**file, |(stem, _)| stem);
            let stem = stem.strip_suffix("/index").unwrap_or(stem);
            let from = from.rsplit_once('.').map_or(from, |(stem, end)| {
                if matches!(end, "js" | "ts" | "mjs") {
                    stem
                } else {
                    from
                }
            });
            stem.ends_with(from) && !from.is_empty()
        })
    }

    fn databases(&mut self, notes: &mut Vec<String>) {
        let mut groups: BTreeMap<String, Vec<&(String, String)>> = BTreeMap::new();
        let mut loose: Vec<&(String, String)> = Vec::new();
        for file in &self.sql {
            let folders: Vec<&str> = file.0.split('/').collect();
            let at = folders[..folders.len() - 1]
                .iter()
                .position(|p| matches!(*p, "migrations" | "migrate" | "drizzle"));
            match at {
                Some(at) => groups
                    .entry(folders[..=at].join("/"))
                    .or_default()
                    .push(file),
                None => loose.push(file),
            }
        }
        let read = |files: &[&(String, String)], db: &mut Database| {
            for (path, text) in files {
                db.read(path, text);
            }
        };
        let admins = self.shows_admin.is_some();
        let mut judged = BTreeSet::new();
        let mut judge = |db: &Database, folder: &str| {
            let ours = db.supabase || self.supabase || folder.contains("supabase");
            if !ours {
                return vec![];
            }
            judged.extend(db.tables.values().map(|t| t.name.clone()));
            db::judge(db, admins)
        };
        let mut out = Vec::new();
        for (folder, files) in &groups {
            let mut db = Database::default();
            read(files, &mut db);
            let mut list = judge(&db, folder);
            if !loose.is_empty() && !list.is_empty() {
                // Someone may have run a file by hand that closes it.
                let mut later = db.clone();
                read(&loose, &mut later);
                let still: BTreeSet<_> = db::judge(&later, admins)
                    .into_iter()
                    .map(|f| (f.check, f.key))
                    .collect();
                for f in &mut list {
                    if !still.contains(&(f.check.clone(), f.key.clone())) {
                        f.sure = Sure::Look;
                        f.shown.push_str(
                            ". A SQL file outside the migrations closes it; see whether it was ever run",
                        );
                    }
                }
            }
            out.extend(list);
        }
        if groups.is_empty() && !loose.is_empty() {
            let mut db = Database::default();
            read(&loose, &mut db);
            let mut list = judge(&db, &loose[0].0);
            for f in &mut list {
                // Nobody knows in which order, or whether, these were run.
                f.sure = f.sure.max(Sure::Likely);
            }
            out.extend(list);
        }
        // A column alone checks nothing: a rule, a function or a grant has to use it.
        static IN_USE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?is)\b(?:policy|function|trigger|grant|revoke)\b[^;]*?admin|\$\$.*?admin")
                .expect("constant")
        });
        self.knows_admin |= self.sql.iter().any(|(_, text)| IN_USE.is_match(text));
        if self.supabase && judged.is_empty() {
            notes.push("the database's row rules: the project uses Supabase, and no file here says which rules its tables have".into());
        }
        self.judged = judged;
        self.out.extend(out);
    }
}

/// Imported names, and the file each comes from.
fn imports(text: &str) -> Vec<(String, String)> {
    static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\bimport\s+(?:type\s+)?([^"';]*?)\s*from\s*["']([^"']+)["']|\b(?:const|let|var)\s+([^=;]+?)\s*=\s*(?:await\s+import|require)\(\s*["']([^"']+)["']"#)
            .expect("constant")
    });
    IMPORT
        .captures_iter(text)
        .flat_map(|c| {
            let names = c.get(1).or(c.get(3)).map_or("", |m| m.as_str());
            let from = c.get(2).or(c.get(4)).map_or("", |m| m.as_str()).to_owned();
            names
                .split([',', '{', '}'])
                .filter_map(|n| {
                    let n = n.trim().rsplit([' ', ':']).next()?;
                    (!n.is_empty()).then(|| (n.to_owned(), from.clone()))
                })
                .collect::<Vec<_>>()
        })
        .collect()
}
/// JSON as Firebase takes it, with comments.
fn without_comments(text: &str) -> String {
    Code::new(text, false).text
}

#[cfg(test)]
mod tests;
