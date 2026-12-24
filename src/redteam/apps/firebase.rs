//! Reads Firebase rules: Firestore and Storage in their own language, the
//! Realtime Database as JSON. Each file is the whole truth about itself.
use super::{found, sql::Place, words};
use crate::redteam::{
    Found,
    Severity::*,
    Sure::{self, *},
};
use regex::Regex;
use serde_json::Value;
use std::{collections::BTreeMap, sync::LazyLock};

fn constant(text: &str) -> Regex {
    Regex::new(text).expect("constant")
}

struct Allow {
    path: String,
    verbs: Vec<String>,
    /// The condition with the file's own functions written out.
    condition: String,
    line: usize,
}

/// True for a file of rules, whatever it is called.
pub fn is_rules(path: &str, text: &str) -> bool {
    path.ends_with(".rules")
        && (text.contains("service cloud.firestore") || text.contains("service firebase.storage"))
}
pub fn is_database(path: &str) -> bool {
    path.ends_with(".rules.json") || path.ends_with("database-rules.json")
}

fn read(text: &str) -> Vec<Allow> {
    let code = super::code::Code::new(text, false);
    static WORD: LazyLock<Regex> = LazyLock::new(|| {
        constant(
            r"\b(?:match\s+((?:/(?:\{[^}]*\}|[^\s/{}]+))+)\s*\{|function\s+(\w+)\s*\(([^)]*)\)\s*\{|allow\s+([\w,\s]+?)\s*(:\s*if\b|;|\n))",
        )
    });
    let mut functions: BTreeMap<String, (Vec<String>, String)> = BTreeMap::new();
    let mut raw = Vec::new();
    // Where each open `match` ends, and its path.
    let mut around: Vec<(usize, String)> = Vec::new();
    for c in WORD.captures_iter(&code.text) {
        let at = c.get(0).map_or(0, |m| m.start());
        let end = c.get(0).map_or(0, |m| m.end());
        around.retain(|(to, _)| *to > at);
        if let Some(path) = c.get(1) {
            around.push((code.close(end - 1), path.as_str().to_owned()));
        } else if let Some(name) = c.get(2) {
            let to = code.close(end - 1);
            let body = code.text[end..to.saturating_sub(1).max(end)]
                .trim()
                .trim_start_matches("return")
                .trim()
                .trim_end_matches(';')
                .to_owned();
            let args = c[3].split(',').map(|a| a.trim().to_owned()).collect();
            functions.insert(name.as_str().to_owned(), (args, body));
        } else {
            let condition = if c[5].starts_with(':') {
                let to = code.text[end..]
                    .find(';')
                    .map_or(code.text.len(), |n| end + n);
                code.text[end..to].trim().to_owned()
            } else {
                "true".into()
            };
            raw.push(Allow {
                path: around.iter().map(|(_, p)| &**p).collect(),
                verbs: c[4].split(',').map(|v| v.trim().to_owned()).collect(),
                condition,
                line: super::code::line_of(text, at),
            });
        }
    }
    static CALL: LazyLock<Regex> = LazyLock::new(|| constant(r"(^|[^.\w])(\w+)\(([^()]*)\)"));
    for allow in &mut raw {
        for _ in 0..3 {
            allow.condition = CALL
                .replace_all(&allow.condition, |c: &regex::Captures| {
                    match functions.get(&c[2]) {
                        Some((args, body)) => {
                            let mut body = body.clone();
                            for (name, given) in args.iter().zip(c[3].split(',')) {
                                if !name.is_empty()
                                    && let Ok(name) = Regex::new(&format!(r"\b{name}\b"))
                                {
                                    body = name
                                        .replace_all(&body, regex::NoExpand(given.trim()))
                                        .into_owned();
                                }
                            }
                            format!("{}({body})", &c[1])
                        }
                        None => c[0].to_owned(),
                    }
                })
                .into_owned();
        }
    }
    raw
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Who {
    Some,
    SignedIn,
    Everyone,
}
/// How far a condition opens the door by itself, on the day `now`.
fn opens(condition: &str, now: i64) -> Who {
    let text = super::sql::tidy(condition);
    for (word, any) in [("||", true), ("&&", false)] {
        let parts = super::sql::sides(&text, word);
        if parts.len() > 1 {
            let each = parts.iter().map(|p| opens(p, now));
            return if any { each.max() } else { each.min() }.unwrap_or(Who::Some);
        }
    }
    static SIGNED: LazyLock<Regex> = LazyLock::new(|| {
        constant(r"^(?:request\.)?auth(?:\.uid)? ?!= ?null$|^null ?!= ?(?:request\.)?auth$")
    });
    // The test rules new projects begin with stop on a day.
    static UNTIL: LazyLock<Regex> = LazyLock::new(|| {
        constant(r"^request\.time ?< ?timestamp\.date\( ?(\d{4}) ?, ?(\d{1,2}) ?, ?(\d{1,2}) ?\)$")
    });
    static BEFORE: LazyLock<Regex> = LazyLock::new(|| constant(r"^now ?< ?(\d{10,14})$"));
    if text == "true" {
        Who::Everyone
    } else if SIGNED.is_match(&text) {
        Who::SignedIn
    } else if let Some(c) = UNTIL.captures(&text) {
        let part = |i: usize| c[i].parse::<i64>().unwrap_or(0);
        // Days since 1970, near enough for a comparison with today.
        let days = (part(1) - 1970) * 36_525 / 100 + (part(2) - 1) * 304 / 10 + part(3);
        if days * 86_400 > now {
            Who::Everyone
        } else {
            Who::Some
        }
    } else if let Some(c) = BEFORE.captures(&text) {
        let until: i64 = c[1].parse().unwrap_or(0);
        if until / 1000 > now {
            Who::Everyone
        } else {
            Who::Some
        }
    } else {
        Who::Some
    }
}

static PRIVATE: LazyLock<Regex> = LazyLock::new(|| {
    constant(
        r"(?i)/(?:users?|profiles?|accounts?|orders?|payments?|invoices?|messages?|chats?|conversations?|customers?|clients?|patients?|bookings?|appointments?|subscriptions?|transactions?|private\w*|documents?|leads|contacts?|children|journals?|notes)(?:/|$)",
    )
});

pub fn judge(path: &str, text: &str, now: i64) -> Vec<Found> {
    let files = text.contains("service firebase.storage");
    let allows = read(text);
    let mut out: Vec<Found> = Vec::new();
    let place = |line: usize| Place {
        file: path.to_owned(),
        line,
    };
    // Roles that rules look up in a person's own document.
    static ROLE: LazyLock<Regex> = LazyLock::new(|| {
        constant(
            r"get\(\s*/databases/[^/]+/documents/(\w+)/\$\(request\.auth\.uid\)\s*\)\.data\.(\w*(?:role|admin|staff|moderator|premium|plan|tier)\w*)",
        )
    });
    let roles: Vec<(String, String)> = allows
        .iter()
        .flat_map(|a| ROLE.captures_iter(&a.condition))
        .map(|c| (c[1].to_owned(), c[2].to_owned()))
        .collect();
    static OWN_NEW: LazyLock<Regex> = LazyLock::new(|| {
        constant(
            r"request\.auth\.uid\s*==\s*request\.resource\.data\.(\w+)|request\.resource\.data\.(\w+)\s*==\s*request\.auth\.uid",
        )
    });
    static VARIABLE: LazyLock<Regex> = LazyLock::new(|| constant(r"\{(\w+)\}"));
    for allow in &allows {
        let short = allow
            .path
            .trim_start_matches("/databases")
            .split_once("/documents")
            .map(|(_, rest)| rest)
            .or(allow.path.split_once("/o").map(|(_, rest)| rest))
            .unwrap_or(&allow.path);
        let short = &*super::plain_name(short);
        let all = short.contains("=**") && !short.trim_start_matches('/').contains('/');
        let what = if all || short.is_empty() {
            if files { "every file" } else { "everything" }.to_owned()
        } else {
            format!("\"{}\"", short.trim_start_matches('/'))
        };
        let has = |names: &[&str]| allow.verbs.iter().any(|v| names.contains(&&**v));
        let writes = has(&["write", "update", "delete"]);
        let reads = has(&["read", "list", "get"]);
        let who = opens(&allow.condition, now);
        let people = match who {
            Who::Everyone => "Everyone",
            _ => "Every signed-in person",
        };
        let shown = format!("allow {}", words(allow.verbs.iter().map(|v| &**v), 5));
        let fix = "Name each collection, and let people reach their own things only: allow read, write: if request.auth != null && request.auth.uid == userId.";
        let private = PRIVATE.is_match(short);
        // The person's own ID is part of the document's address.
        let own_path = VARIABLE.captures_iter(short).any(|c| {
            let uid = "request.auth.uid";
            let plain = allow.condition.replace(' ', "");
            plain.contains(&format!("{uid}=={}", &c[1]))
                || plain.contains(&format!("{}=={uid}", &c[1]))
        });
        // What the rule is worth, or nothing worth a word.
        let verdict: Option<(_, Sure, &str)> = match (who, writes, reads) {
            (Who::Some, _, _) => None,
            (Who::Everyone, true, r) => Some((
                if all || private { Critical } else { High },
                Seen,
                if r || has(&["write"]) && all {
                    "read and change"
                } else {
                    "change"
                },
            )),
            (Who::SignedIn, true, r) => Some((
                if all || private { High } else { Medium },
                if all || private { Seen } else { Look },
                if r { "read and change" } else { "change" },
            )),
            (Who::Everyone, false, true) if all && !files => Some((High, Seen, "read")),
            (Who::Everyone, false, true) if all => Some((Medium, Look, "read")),
            (Who::Everyone, false, true) if private => Some((High, Likely, "read")),
            (Who::SignedIn, false, true) if all && !files => Some((Medium, Likely, "read")),
            _ => None,
        };
        if let Some((severity, sure, verb)) = verdict {
            // A folder's rule often stands twice, for read and for write.
            out.push(found(
                if verb == "read" {
                    "firebase.open-read"
                } else {
                    "firebase.open-write"
                },
                severity,
                sure,
                format!("{people} can {verb} {what}"),
                &place(allow.line),
                shown,
                fix,
                &format!("{short} {}", allow.verbs.join(",")),
            ));
            continue;
        }
        if files {
            continue;
        }
        // The new text of a document says who owns it, and the browser wrote that.
        if has(&["write", "update"])
            && let Some(c) = OWN_NEW.captures(&allow.condition)
            && !allow
                .condition
                .replace("request.resource.data", "")
                .contains("resource.data")
            && !own_path
        {
            let field = c.get(1).or(c.get(2)).map_or("", |m| m.as_str());
            out.push(found(
                "firebase.browser-id",
                High,
                Likely,
                format!("People can take over other people's documents in {what}"),
                &place(allow.line),
                format!("The rule compares {field} in the new text, which the browser wrote"),
                format!("For update and delete, ask the document that is there: resource.data.{field} == request.auth.uid. The new text only matters for create."),
                short,
            ));
        }
        // A person's own document also says what he may do.
        let collection = short
            .trim_start_matches('/')
            .split('/')
            .next()
            .unwrap_or_default();
        if has(&["write", "update"])
            && short.trim_start_matches('/').split('/').count() == 2
            && let Some((_, field)) = roles.iter().find(|(c, _)| c == collection)
            && own_path
            && !allow.condition.contains(&**field)
            && !allow.condition.contains("affectedKeys")
            && !allow.condition.contains("hasOnly")
        {
            out.push(found(
                "firebase.self-admin",
                Critical,
                Likely,
                format!("People can change their own \"{field}\" in {what}"),
                &place(allow.line),
                format!("Other rules trust {collection}.{field}, and this one lets its owner write it"),
                format!("Keep the field as it is: && !request.resource.data.diff(resource.data).affectedKeys().hasAny(['{field}']), or use custom claims."),
                short,
            ));
        }
    }
    out
}

/// The Realtime Database: `.read` and `.write` at any depth.
pub fn judge_database(path: &str, text: &str, value: &Value, now: i64) -> Vec<Found> {
    let mut out = Vec::new();
    walk(&value["rules"], "", &mut |at, verb, rule| {
        let condition = match rule {
            Value::Bool(yes) => yes.to_string(),
            Value::String(text) => text.clone(),
            _ => return,
        };
        let who = opens(&condition, now);
        let root = at.is_empty();
        let private = PRIVATE.is_match(at);
        let (severity, sure) = match (who, verb, root || private) {
            (Who::Some, ..) => return,
            (Who::Everyone, ".write", true) => (Critical, Seen),
            (Who::Everyone, ".write", false) => (High, Seen),
            (Who::Everyone, _, true) => (High, Seen),
            (Who::SignedIn, ".write", true) => (High, Seen),
            (Who::SignedIn, _, _) if root => (Medium, Likely),
            _ => return,
        };
        let what = if root {
            "the whole database".to_owned()
        } else {
            format!("\"{}\"", at.trim_start_matches('/'))
        };
        // The nth `.write` in the file is close enough to point at the line.
        let line = text
            .find(&format!("\"{verb}\""))
            .map_or(1, |n| super::code::line_of(text, n));
        out.push(found(
            if verb == ".write" { "firebase.open-write" } else { "firebase.open-read" },
            severity,
            sure,
            format!(
                "{} can {} {what}",
                match who {
                    Who::Everyone => "Everyone",
                    _ => "Every signed-in person",
                },
                if verb == ".write" { "change" } else { "read" }
            ),
            &Place { file: path.to_owned(), line },
            format!("{verb} at {}", if root { "/" } else { at }),
            "Let people reach their own things only: \"$uid\": { \".read\": \"$uid === auth.uid\", \".write\": \"$uid === auth.uid\" }.",
            &format!("{at} {verb}"),
        ));
    });
    out
}
fn walk(value: &Value, at: &str, see: &mut impl FnMut(&str, &str, &Value)) {
    for (key, inner) in value.as_object().into_iter().flatten() {
        if matches!(&**key, ".read" | ".write") {
            see(at, key, inner);
        } else if !key.starts_with('.') {
            walk(inner, &format!("{at}/{key}"), see);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_798_000_000; // The end of 2026.
    fn firestore(inner: &str) -> Vec<String> {
        let text = format!(
            "rules_version = '2';\nservice cloud.firestore {{ match /databases/{{database}}/documents {{\n{inner}\n}} }}"
        );
        assert!(is_rules("firestore.rules", &text));
        checks(&judge("firestore.rules", &text, NOW))
    }
    fn checks(found: &[Found]) -> Vec<String> {
        found
            .iter()
            .map(|f| format!("{} {}", f.check, f.line.unwrap_or(0)))
            .collect()
    }

    #[test]
    fn open_rules_are_found_and_closed_ones_are_not() {
        for (wrong, check) in [
            (
                "match /{document=**} { allow read, write: if true; }",
                "firebase.open-write 3",
            ),
            (
                "match /{document=**} { allow read, write; }",
                "firebase.open-write 3",
            ),
            (
                "match /{document=**} { allow read, write: if request.time < timestamp.date(2027, 2, 1); }",
                "firebase.open-write 3",
            ),
            (
                "match /{document=**} { allow read, write: if request.auth != null; }",
                "firebase.open-write 3",
            ),
            (
                "match /orders/{id} { allow read: if true; allow write: if false; }",
                "firebase.open-read 3",
            ),
            (
                "function signedIn() { return request.auth != null; }\nmatch /messages/{id} { allow write: if signedIn(); }",
                "firebase.open-write 4",
            ),
            (
                "match /notes/{id} { allow update: if request.auth.uid == request.resource.data.ownerId; }",
                "firebase.browser-id 3",
            ),
            (
                "function admin() { return get(/databases/$(database)/documents/users/$(request.auth.uid)).data.role == 'admin'; }\nmatch /users/{uid} { allow write: if request.auth.uid == uid; }\nmatch /news/{id} { allow write: if admin(); }",
                "firebase.self-admin 4",
            ),
        ] {
            assert_eq!(firestore(wrong), [check], "{wrong}");
        }
        for fine in [
            "match /{document=**} { allow read, write: if false; }",
            "match /{document=**} { allow read, write: if request.time < timestamp.date(2024, 2, 1); }",
            "match /posts/{id} { allow read: if true; allow create: if request.auth.uid == request.resource.data.userId; }",
            "match /products/{id} { allow read; allow write: if request.auth.token.admin == true; }",
            "match /users/{userId} { allow read, write: if request.auth != null && request.auth.uid == userId; }",
            "match /contact/{id} { allow create: if true; }",
            "match /notes/{id} { allow update: if resource.data.ownerId == request.auth.uid && request.resource.data.ownerId == request.auth.uid; }",
            "function admin() { return get(/databases/$(database)/documents/users/$(request.auth.uid)).data.role == 'admin'; }\nmatch /users/{uid} { allow update: if request.auth.uid == uid && request.resource.data.role == resource.data.role; }\nmatch /news/{id} { allow write: if admin(); }",
            "// match /{document=**} { allow read, write: if true; }",
        ] {
            assert!(firestore(fine).is_empty(), "{fine}: {:?}", firestore(fine));
        }
    }

    #[test]
    fn files_and_the_realtime_database_are_read_too() {
        let storage = |rule: &str| {
            let text = format!(
                "service firebase.storage {{ match /b/{{bucket}}/o {{ match /{{allPaths=**}} {{ {rule} }} }} }}"
            );
            checks(&judge("storage.rules", &text, NOW))
        };
        assert_eq!(
            storage("allow read, write: if true;"),
            ["firebase.open-write 1"]
        );
        assert!(storage("allow read, write: if false;").is_empty());
        let database = |text: &str| {
            let value = serde_json::from_str(text).unwrap();
            checks(&judge_database("database.rules.json", text, &value, NOW))
        };
        assert_eq!(
            database("{\"rules\":{\n\".read\":true,\n\".write\":\"auth != null\"}}"),
            ["firebase.open-read 2", "firebase.open-write 3"]
        );
        assert_eq!(
            database(r#"{"rules":{".write":"now < 1830000000000"}}"#),
            ["firebase.open-write 1"]
        );
        for fine in [
            r#"{"rules":{".read":false,".write":"now < 1600000000000"}}"#,
            r#"{"rules":{"scores":{".read":true},"users":{"$uid":{".read":"$uid === auth.uid",".write":"$uid === auth.uid"}}}}"#,
        ] {
            assert!(database(fine).is_empty(), "{fine}");
        }
    }
}
