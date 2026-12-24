//! Looks at a running web app from outside, the way a careful visitor could.
//!
//! Only GET requests (and HEAD to the app's own database, when that is on the
//! list too), one at a time and spaced out, only to addresses the user listed,
//! with a fixed ceiling, and only until the day the permission ends. It never signs in, sends no forms, follows
//! no redirect elsewhere, and skips links whose name says that they change
//! something. Found contents are not kept, only the fact that they were there.
mod scripts;

use super::{
    Found, Outcome,
    Severity::{self, *},
    Target,
};
use crate::models::Cancel;
use anyhow::{Context, Result, bail, ensure};
use futures_util::StreamExt;
use regex::Regex;
use reqwest::Url;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{LazyLock, atomic::Ordering},
    time::{Duration, Instant},
};

pub const MAX_REQUESTS: usize = 150;
const MAX_PAGES: usize = 30;
const MAX_INPUTS: usize = 12;
const MAX_FOLDERS: usize = 5;
const MAX_BODY: usize = 512 * 1024;
/// The beginning of a private file proves that it can be opened.
const MAX_PROOF: usize = 16 * 1024;
/// An address that can never exist, used as "some other website".
const ELSEWHERE: &str = "https://alt-check.invalid";
const MARK: &str = "alt7q";

struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}
impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
    fn html(&self) -> bool {
        self.header("content-type")
            .is_some_and(|t| t.contains("text/html") || t.contains("xhtml"))
    }
}

struct Visitor<'a> {
    client: reqwest::Client,
    target: Target,
    origin: String,
    pause: Duration,
    last: Option<Instant>,
    asked: usize,
    failed: usize,
    cancel: &'a Cancel,
    log: Vec<Value>,
    /// Addresses, without what follows the "?", that gave a usable answer.
    looked: BTreeSet<String>,
    silent: BTreeSet<String>,
    broken: BTreeSet<String>,
    /// What else the user should know was not seen.
    left: Vec<String>,
}
/// An address without its query.
fn bare(url: &Url) -> String {
    let mut url = url.clone();
    url.set_query(None);
    url.to_string()
}
/// The place of a finding about one input.
fn input_place(url: &Url, name: &str) -> Url {
    let mut url = url.clone();
    url.query_pairs_mut().clear().append_key_only(name);
    url
}
impl Visitor<'_> {
    /// None when the ceiling is reached or this one address gave no answer.
    async fn get(&mut self, url: &Url, origin: Option<&str>) -> Result<Option<Answer>> {
        self.ask(url, origin, MAX_BODY).await
    }
    /// The same, reading no more than `most` bytes of the answer.
    async fn ask(
        &mut self,
        url: &Url,
        origin: Option<&str>,
        most: usize,
    ) -> Result<Option<Answer>> {
        // Checked here and nowhere else, so no caller can leave the address.
        ensure!(
            url.origin().ascii_serialization() == self.origin,
            "{url} is outside {}",
            self.origin
        );
        ensure!(!self.cancel.load(Ordering::Relaxed), "Stopped");
        ensure!(
            !self.target.expired(super::now()),
            "The permission to test {} has run out",
            self.origin
        );
        if self.asked >= MAX_REQUESTS {
            return Ok(None);
        }
        if let Some(last) = self.last {
            tokio::time::sleep(self.pause.saturating_sub(last.elapsed())).await;
        }
        self.asked += 1;
        self.last = Some(Instant::now());
        let mut request = self.client.get(url.clone());
        if let Some(origin) = origin {
            request = request.header("Origin", origin);
        }
        let work = async {
            let response = request.send().await?;
            let status = response.status().as_u16();
            let headers: Vec<_> = response
                .headers()
                .iter()
                .map(|(n, v)| {
                    (
                        n.to_string(),
                        String::from_utf8_lossy(v.as_bytes()).into_owned(),
                    )
                })
                .collect();
            let mut bytes = Vec::new();
            let mut stream = response.bytes_stream();
            while let Some(chunk) = stream.next().await {
                bytes.extend_from_slice(&chunk?);
                if bytes.len() >= most {
                    bytes.truncate(most);
                    break;
                }
            }
            Ok::<_, reqwest::Error>(Answer {
                status,
                headers,
                body: String::from_utf8_lossy(&bytes).into_owned(),
            })
        };
        let result = tokio::select! {
            result = work => result,
            _ = crate::models::cancelled(self.cancel) => bail!("Stopped"),
        };
        match result {
            Ok(answer) => {
                self.failed = 0;
                self.log.push(json!({
                    "url": url.as_str(),
                    "status": answer.status,
                    "bytes": answer.body.len(),
                    "headers": answer.headers.iter().map(|(n, v)| match n.as_str() {
                        "set-cookie" => format!("{n}: {}", cookie_without_value(v)),
                        _ => format!("{n}: {}", super::rules::mask(v)),
                    }).collect::<Vec<_>>(),
                }));
                ensure!(
                    answer.status != 429,
                    "The app asked for fewer requests, so the check stopped"
                );
                match answer.status {
                    // It is there, but what is behind it was not seen.
                    401 | 403 => {}
                    500.. => {
                        self.broken.insert(bare(url));
                    }
                    _ => {
                        self.looked.insert(bare(url));
                    }
                }
                Ok(Some(answer))
            }
            Err(error) => {
                self.log
                    .push(json!({"url": url.as_str(), "error": error.to_string()}));
                self.failed += 1;
                self.silent.insert(bare(url));
                if self.asked == 1 {
                    return Err(anyhow::Error::new(error)
                        .context(format!("{} did not answer", self.origin)));
                }
                ensure!(
                    self.failed < 4,
                    "The app stopped answering after {} requests, so the check stopped",
                    self.asked
                );
                Ok(None)
            }
        }
    }
}
impl Visitor<'_> {
    /// Open a page and go along when it leads to another page of this address.
    /// None when it leads elsewhere or gives no answer.
    async fn page(&mut self, url: &Url, origin: Option<&str>) -> Result<Option<(Url, Answer)>> {
        let mut url = url.clone();
        for _ in 0..4 {
            let Some(answer) = self.get(&url, origin).await? else {
                return Ok(None);
            };
            let to = (300..400)
                .contains(&answer.status)
                .then(|| answer.header("location").and_then(|to| url.join(to).ok()))
                .flatten();
            let Some(to) = to else {
                return Ok(Some((url, answer)));
            };
            if to.origin().ascii_serialization() != self.origin {
                self.left.push(format!(
                    "{}, where {} leads; it is another address and needs its own check",
                    super::one_line(&to.origin().ascii_serialization(), 100),
                    super::one_line(url.path(), 100)
                ));
                return Ok(None);
            }
            if changes(&format!("{}?{}", to.path(), to.query().unwrap_or_default())) {
                self.left.push(format!(
                    "{}, because its name says that it changes something",
                    super::one_line(to.path(), 100)
                ));
                return Ok(None);
            }
            url = to;
        }
        self.left.push(format!(
            "{}, which leads in circles",
            super::one_line(url.path(), 100)
        ));
        Ok(None)
    }
}
fn cookie_without_value(cookie: &str) -> String {
    let (pair, rest) = cookie.split_once(';').unwrap_or((cookie, ""));
    let name = pair.split('=').next().unwrap_or_default();
    format!("{name}=…;{rest}")
}

static LISTING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)<title>\s*(?:Index of /|Directory listing for /)").expect("constant")
});
static PASSWD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"root:[^:\n]*:0:0:").expect("constant"));
static ACTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\baction\s*=\s*["']([^"']*)"#).expect("constant"));
/// Words in a link that say it changes something. GET should not, but some do.
static CHANGES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)log-?_?out|sign-?_?out|delete|remove|destroy|drop|purge|clear|unsubscribe|cancel|reset|confirm|approve|reject|accept|buy|pay|order|checkout|send|submit|publish|install|uninstall|shut-?_?down|restart|reboot|stop|start|run|exec|disable|enable|revoke|grant|ban|block|kick|add|create|update|edit|toggle|vote|like|follow|export|backup|import")
        .expect("constant")
});
/// Lists that are named like something one does. Opening them changes nothing.
static THINGS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(^|[/_-])(?:orders|payments|addresses|exports|updates|votes|likes|followers|submissions|cancellations)(/|$|\?)")
        .expect("constant")
});
fn changes(link: &str) -> bool {
    CHANGES.is_match(&THINGS.replace_all(link, "$1$2"))
}
static LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\b(?:href|src)\s*=\s*["']([^"'#<>]+)"#).expect("constant"));
static FIELD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?is)<form\b([^>]*)>(.*?)</form>"#).expect("constant"));
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)<(?:input|select|textarea)\b[^>]*\bname\s*=\s*["']([^"'<>]+)"#)
        .expect("constant")
});
static DATABASE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)you have an error in your sql syntax|sqlite3?\.(?:operational|programming)error|SQLITE_ERROR|unterminated quoted string|unrecognized token:|PG::SyntaxError|psycopg2?\.errors|ORA-\d{5}|unclosed quotation mark|SQLSTATE\[")
        .expect("constant")
});
static TRACE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Traceback \(most recent call last\)|\n\s+at [\w.$<>\[\] ]+ \([^)\n]*:\d+:\d+\)|Werkzeug Debugger|You're seeing this error because you have <code>DEBUG|Whitelabel Error Page|goroutine \d+ \[|Fatal error</b>:|\.php</b> on line <b>|thread '[^']+' panicked at")
        .expect("constant")
});
/// Files that should not be readable, with the text that proves it is them.
#[rustfmt::skip]
static FILES: LazyLock<Vec<(&str, Regex, Severity, &str)>> = LazyLock::new(|| [
    ("/.env", r"(?m)^\s*(?:export\s+)?[A-Z][A-Z0-9_]{2,}\s*=", Critical, "The settings file with the app's secrets"),
    ("/.git/HEAD", r"^(?:ref: refs/|[0-9a-f]{40}\s*$)", High, "The project's whole history, source code included"),
    ("/.aws/credentials", r"aws_access_key_id", Critical, "Cloud sign-ins"),
    ("/.npmrc", r"_authToken", High, "A package registry sign-in"),
    ("/docker-compose.yml", r"(?m)^services:", Medium, "The description of the servers behind the app"),
    ("/backup.sql", r"INSERT INTO|CREATE TABLE", Critical, "A copy of the database"),
    ("/server-status", r"Apache Server Status", Medium, "The web server's list of current visitors"),
    ("/actuator/env", r#""propertySources""#, High, "The app's settings"),
    ("/debug/pprof/", r"(?i)types of profiles available", Medium, "The app's debugging tools"),
    ("/phpinfo.php", r"PHP Version", Medium, "Details of the server's setup"),
    ("/metrics", r"(?m)^# (?:HELP|TYPE) ", Low, "Internal measurements"),
    ("/graphql?query=%7B__schema%7BqueryType%7Bname%7D%7D%7D", r#""queryType""#, Low, "The full list of what the GraphQL interface offers"),
    ("/openapi.json", r#""(?:openapi|swagger)"\s*:"#, Info, "The description of the app's interface"),
].into_iter().map(|(path,proof,severity,what)|(path,Regex::new(proof).expect("constant"),severity,what)).collect());

fn client(target: &Target) -> Result<reqwest::Client> {
    let mut client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("alt-security-check");
    if target.local() {
        // The name could be made to lead elsewhere; the check stays here.
        client = client.no_proxy().resolve_to_addrs(
            "localhost",
            &[
                (std::net::Ipv4Addr::LOCALHOST, 0).into(),
                (std::net::Ipv6Addr::LOCALHOST, 0).into(),
            ],
        );
    }
    Ok(client.build()?)
}
/// One request, to know that a scanner has something to look at.
pub async fn answers(target: &Target) -> Result<()> {
    let status = client(target)?
        .get(&target.origin)
        .send()
        .await
        .with_context(|| format!("{} did not answer", target.origin))?
        .status()
        .as_u16();
    ensure!(
        status < 500,
        "{} only answered with an error ({status})",
        target.origin
    );
    Ok(())
}

/// Look at one listed address, and again at the places in `again`. The second
/// value is a record of every request.
pub async fn run(
    target: &Target,
    again: &[String],
    cancel: &Cancel,
    progress: impl Fn(String),
) -> Result<(Outcome, Value)> {
    run_with(target, &[], again, cancel, progress).await
}
/// The same, with the other addresses the user listed. The app's database is
/// often one of them.
pub async fn run_with(
    target: &Target,
    others: &[Target],
    again: &[String],
    cancel: &Cancel,
    progress: impl Fn(String),
) -> Result<(Outcome, Value)> {
    let mut visitor = Visitor {
        client: client(target)?,
        target: target.clone(),
        origin: target.origin.clone(),
        pause: Duration::from_millis(if target.local() { 50 } else { 500 }),
        last: None,
        asked: 0,
        failed: 0,
        cancel,
        log: vec![],
        looked: BTreeSet::new(),
        silent: BTreeSet::new(),
        broken: BTreeSet::new(),
        left: vec![],
    };
    let mut found = Vec::new();
    let result = look(&mut visitor, target, others, again, &mut found, &progress).await;
    let log = json!({"address": target.origin, "requests": visitor.log});
    let mut outcome = Outcome {
        found,
        looked_at: format!("{} requests to {}", visitor.asked, target.origin),
        not_covered: vec![
            "pages behind a sign-in, and whether one signed-in person can open another's things: that takes two accounts made for the test and a person".into(),
            "forms and links that change something".into(),
            "pages that only scripts link to".into(),
        ],
        complete: false,
        ..Default::default()
    };
    let names = |list: &BTreeSet<String>| {
        let first: Vec<_> = list
            .iter()
            .take(3)
            .map(|url| super::one_line(url, 100))
            .collect();
        format!(
            "{}{}",
            first.join(", "),
            if list.len() > 3 { " …" } else { "" }
        )
    };
    if !visitor.silent.is_empty() {
        outcome.not_covered.push(format!(
            "{} address(es) that gave no answer: {}",
            visitor.silent.len(),
            names(&visitor.silent)
        ));
        // Some findings of the front page can come from any page.
        visitor.looked.remove(&format!("{}/", target.origin));
    }
    if !visitor.broken.is_empty() {
        outcome.not_covered.push(format!(
            "{} address(es) that answered with a server error: {}",
            visitor.broken.len(),
            names(&visitor.broken)
        ));
    }
    outcome.not_covered.append(&mut visitor.left);
    outcome.looked = Some(std::mem::take(&mut visitor.looked));
    match result {
        Ok(seen) if visitor.asked < MAX_REQUESTS => outcome.complete = seen,
        Ok(_) => outcome
            .not_covered
            .push(format!("the rest after {MAX_REQUESTS} requests")),
        // What was seen before it stopped still counts.
        Err(error) if visitor.asked > 1 && error.to_string() != "Stopped" => {
            outcome.not_covered.push(format!("{error:#}"));
        }
        Err(error) => return Err(error),
    }
    Ok((outcome, log))
}

/// False when the front page showed nothing to go by.
async fn look(
    visitor: &mut Visitor<'_>,
    target: &Target,
    others: &[Target],
    again: &[String],
    found: &mut Vec<Found>,
    progress: &impl Fn(String),
) -> Result<bool> {
    let base = Url::parse(&target.origin)?;
    let mut add =
        |check: &str, severity, title: &str, place: &Url, shown: String, fix: &str, key: &str| {
            found.push(Found {
                check: check.into(),
                severity,
                sure: super::meaning::sure(check),
                title: title.into(),
                place: place.to_string(),
                line: None,
                shown: crate::project::bounded(
                    &crate::display_text(&super::rules::mask(&shown)),
                    300,
                ),
                fix: fix.into(),
                key: key.into(),
            });
        };

    // The front page and what it says about the server.
    progress(format!("Opening {}", target.origin));
    let front = visitor.page(&base, Some(ELSEWHERE)).await?;
    let mut usable = true;
    match front.as_ref().map(|(_, answer)| answer.status) {
        // It leads elsewhere, and what was noted says where.
        None => usable = false,
        Some(500..) => {
            usable = false;
            visitor
                .left
                .push("the app itself: its front page is a server error".into());
        }
        Some(401 | 403) => visitor
            .left
            .push("the front page, which wants a sign-in".into()),
        _ => {}
    }
    let (home_at, home) = front.unwrap_or_else(|| {
        (
            base.clone(),
            Answer {
                status: 0,
                headers: vec![],
                body: String::new(),
            },
        )
    });
    if base.scheme() == "http" && !target.local() {
        add(
            "web.no-encryption",
            High,
            "Everything is sent unencrypted",
            &base,
            String::new(),
            "Serve the app over https and redirect http to it.",
            "",
        );
    }
    if home.html() {
        let policy = home.header("content-security-policy").unwrap_or_default();
        let mut missing = Vec::new();
        if policy.is_empty() {
            missing.push("Content-Security-Policy");
        }
        if home.header("x-frame-options").is_none() && !policy.contains("frame-ancestors") {
            missing.push("X-Frame-Options");
        }
        if home.header("x-content-type-options").is_none() {
            missing.push("X-Content-Type-Options");
        }
        if base.scheme() == "https" && home.header("strict-transport-security").is_none() {
            missing.push("Strict-Transport-Security");
        }
        if !missing.is_empty() {
            add(
                "web.headers",
                Low,
                "Browser protections are not switched on",
                &base,
                format!("Missing: {}", missing.join(", ")),
                "Send these headers with every page. They limit the damage of other mistakes.",
                "",
            );
        }
    }
    let banner: Vec<_> = ["server", "x-powered-by", "x-aspnet-version"]
        .iter()
        .filter_map(|n| home.header(n).map(|v| format!("{n}: {v}")))
        .filter(|v| v.bytes().any(|b| b.is_ascii_digit()))
        .collect();
    if !banner.is_empty() {
        add(
            "web.version",
            Info,
            "Tells every visitor which software version it runs",
            &base,
            banner.join(", "),
            "Switch the version off in the server's settings, and keep it up to date.",
            "",
        );
    }
    if home.header("access-control-allow-origin") == Some(ELSEWHERE) {
        let signed_in = home.header("access-control-allow-credentials") == Some("true");
        add(
            "web.cors-any",
            if signed_in { High } else { Low },
            "Any website may read this app's answers",
            &base,
            format!(
                "It allowed {ELSEWHERE}{}",
                if signed_in {
                    ", with the visitor's sign-in"
                } else {
                    ""
                }
            ),
            "List the exact addresses that may read answers.",
            "",
        );
    }
    cookies(&home, &base, &mut add);

    // What an error page gives away; also how "not here" looks on this server.
    let nowhere = base.join(&format!("/{MARK}-nothing-here"))?;
    let missing = visitor.get(&nowhere, None).await?;
    if let Some(answer) = &missing
        && TRACE.is_match(&answer.body)
    {
        add(
            "web.error-details",
            Medium,
            "Error pages show the inside of the app",
            &nowhere,
            String::new(),
            "Switch debug mode off and show visitors a plain error page.",
            "",
        );
    }

    progress("Looking for files that should be private".into());
    for (path, proof, severity, what) in FILES.iter() {
        let url = base.join(path)?;
        let Some(answer) = visitor.ask(&url, None, MAX_PROOF).await? else {
            continue;
        };
        let page = answer.html()
            && !path.starts_with("/debug")
            && !path.starts_with("/server")
            && !path.ends_with(".php");
        if matches!(answer.status, 401 | 403) {
            // Refused is what it should be.
            visitor.looked.insert(bare(&url));
        }
        if answer.status == 200 && !page && proof.is_match(&answer.body) {
            let mut url = url;
            url.set_query(None);
            add(
                "web.exposed-file",
                *severity,
                &format!("{what} can be opened by anyone"),
                &url,
                match answer.body.len() {
                    MAX_PROOF.. => format!("Only its first {} KB were opened", MAX_PROOF / 1024),
                    few => format!("It answered with {few} bytes"),
                },
                "Keep it out of the folder the web server publishes, or refuse it. If it held secrets, replace them.",
                "",
            );
        }
    }

    // Follow links on the same address and collect the inputs they use.
    let mut pages = VecDeque::from([(home_at.clone(), Some(home))]);
    let mut visited = BTreeSet::from([base.path().to_owned(), home_at.path().to_owned()]);
    let mut inputs = BTreeMap::<(String, String), Url>::new();
    let mut first = BTreeSet::new();
    for url in again.iter().filter_map(|place| Url::parse(place).ok()) {
        let text = format!("{}?{}", url.path(), url.query().unwrap_or_default());
        if url.origin() != base.origin() || changes(&text) || scripts::is_door(url.path()) {
            continue;
        }
        for (name, _) in url.query_pairs() {
            let mut link = url.clone();
            link.query_pairs_mut().clear().append_pair(&name, "1");
            let key = (url.path().to_owned(), name.into_owned());
            first.insert(key.clone());
            inputs.insert(key, link);
        }
        if visited.insert(url.path().to_owned()) {
            let mut url = url;
            url.set_query(None);
            pages.push_back((url, None));
        }
    }
    let mut folders = BTreeSet::new();
    let mut read = 0;
    let mut code = scripts::Scripts::default();
    while let Some((url, answer)) = pages.pop_front() {
        if read >= MAX_PAGES {
            visitor.left.push(format!(
                "{} more page(s) after the first {MAX_PAGES}",
                pages.len() + 1
            ));
            break;
        }
        progress(format!("Reading {}", url.path()));
        let (url, answer) = match answer {
            Some(answer) => (url, answer),
            None => match visitor.page(&url, None).await? {
                Some((to, answer)) => {
                    visited.insert(to.path().to_owned());
                    (to, answer)
                }
                None => continue,
            },
        };
        let url = Url::parse(&bare(&url))?;
        read += 1;
        if answer.status == 200 && LISTING.is_match(&answer.body) {
            add(
                "web.folder-list",
                Low,
                "Lists the files of a folder",
                &url,
                String::new(),
                "Switch folder listings off in the web server.",
                "",
            );
        }
        cookies(&answer, &url, &mut add);
        code.page(&url, &answer.body, &mut add);
        let mut wanted: Vec<Url> = LINK
            .captures_iter(&answer.body)
            .filter_map(|c| url.join(&c[1].replace("&amp;", "&")).ok())
            .collect();
        // A search form is a link with an input; forms that send data are left alone.
        for form in FIELD.captures_iter(&answer.body) {
            let head = form[1].to_lowercase();
            if head.contains("post") {
                continue;
            }
            let action = ACTION
                .captures(&form[1])
                .map(|c| c[1].to_owned())
                .unwrap_or_default();
            if let Ok(mut to) = url.join(&action) {
                {
                    let mut query = to.query_pairs_mut();
                    query.clear();
                    for name in NAMED.captures_iter(&form[2]) {
                        query.append_pair(&name[1], "1");
                    }
                }
                wanted.push(to);
            }
        }
        for link in wanted {
            let same = link.origin() == base.origin();
            if !same
                || changes(&format!(
                    "{}?{}",
                    link.path(),
                    link.query().unwrap_or_default()
                ))
            {
                continue;
            }
            for (name, _) in link.query_pairs() {
                inputs
                    .entry((link.path().to_owned(), name.into_owned()))
                    .or_insert_with(|| link.clone());
            }
            if let Some((folder, _)) = link.path().rsplit_once('/')
                && !folder.is_empty()
            {
                folders.insert(format!("{folder}/"));
            }
            let file = link.path().rsplit('.').next().unwrap_or_default();
            let static_file = matches!(
                file,
                "css"
                    | "js"
                    | "png"
                    | "jpg"
                    | "jpeg"
                    | "gif"
                    | "svg"
                    | "ico"
                    | "woff"
                    | "woff2"
                    | "webp"
                    | "map"
                    | "pdf"
                    | "zip"
                    | "mp4"
            );
            if scripts::is_door(link.path()) {
                code.door(link.path());
            } else if !static_file && visited.insert(link.path().to_owned()) {
                pages.push_back((link, None));
            }
        }
    }
    scripts::look(
        visitor,
        target,
        others,
        again,
        missing.as_ref(),
        &mut code,
        &mut add,
        progress,
    )
    .await?;
    folders.retain(|folder| !visited.contains(folder));
    if folders.len() > MAX_FOLDERS {
        visitor.left.push(format!(
            "{} folder(s) that might list their files",
            folders.len() - MAX_FOLDERS
        ));
    }
    for folder in folders.into_iter().take(MAX_FOLDERS) {
        if visited.insert(folder.clone()) {
            let url = base.join(&folder)?;
            if let Some(answer) = visitor.get(&url, None).await?
                && answer.status == 200
                && LISTING.is_match(&answer.body)
            {
                add(
                    "web.folder-list",
                    Low,
                    "Lists the files of a folder",
                    &url,
                    String::new(),
                    "Switch folder listings off in the web server.",
                    "",
                );
            }
        }
    }

    // How each input is handled, with harmless values.
    if inputs.len() > MAX_INPUTS {
        visitor.left.push(format!(
            "{} more input(s) after the first {MAX_INPUTS}",
            inputs.len() - MAX_INPUTS
        ));
    }
    // Where something was found before comes first.
    let mut inputs: Vec<_> = inputs.into_iter().collect();
    inputs.sort_by_key(|(key, _)| !first.contains(key));
    for ((path, name), link) in inputs.iter().take(MAX_INPUTS) {
        let place = &input_place(link, name);
        let before = visitor.asked;
        progress(format!(
            "Trying the input \"{}\" of {path}",
            crate::project::bounded(name, 30)
        ));
        let with = |value: &str| {
            let mut url = link.clone();
            let pairs: Vec<_> = link.query_pairs().into_owned().collect();
            url.query_pairs_mut().clear().extend_pairs(
                pairs
                    .iter()
                    .map(|(n, v)| (n.as_str(), if n == name { value } else { v.as_str() })),
            );
            url
        };
        let mark = format!("{MARK}<i>\"'");
        if let Some(answer) = visitor.get(&with(&mark), None).await? {
            if answer.html() && answer.body.contains(&format!("{MARK}<i>")) {
                add(
                    "web.html-injection",
                    High,
                    "A visitor's input becomes part of the page",
                    place,
                    format!("The input \"{name}\" came back as HTML"),
                    "Escape the value where the page is made. Most template systems do when you do not switch it off.",
                    name,
                );
            }
            // The mark ends in a quote, which is what breaks a pasted-together query.
            if DATABASE.is_match(&answer.body) {
                add(
                    "web.sql",
                    Critical,
                    "A visitor's input reaches the database as a command",
                    place,
                    format!("A quote in \"{name}\" caused a database error"),
                    "Use placeholders and pass values separately, everywhere this input is used.",
                    name,
                );
            } else if TRACE.is_match(&answer.body) {
                add(
                    "web.error-details",
                    Medium,
                    "Error pages show the inside of the app",
                    place,
                    format!("With an odd value for \"{name}\""),
                    "Switch debug mode off and show visitors a plain error page.",
                    name,
                );
            }
        }
        let lowered = name.to_lowercase();
        if [
            "next", "url", "return", "redirect", "goto", "dest", "continue", "back",
        ]
        .iter()
        .any(|w| lowered.contains(w))
            && let Some(answer) = visitor.get(&with(&format!("{ELSEWHERE}/")), None).await?
            && (300..400).contains(&answer.status)
            && answer
                .header("location")
                .is_some_and(|to| to.starts_with(ELSEWHERE))
        {
            add(
                "web.open-redirect",
                Medium,
                "A link to this app can send people anywhere",
                place,
                format!("Through the input \"{name}\""),
                "Only allow paths of this app, or addresses on a list.",
                name,
            );
        }
        if [
            "file", "path", "page", "doc", "template", "name", "dir", "include", "view",
        ]
        .iter()
        .any(|w| lowered.contains(w))
            && let Some(answer) = visitor
                .get(&with("../../../../../../../../etc/passwd"), None)
                .await?
            && PASSWD.is_match(&answer.body)
        {
            add(
                "web.file-read",
                Critical,
                "Any file of the server can be read",
                place,
                format!("Through the input \"{name}\""),
                "Choose the file from a fixed list, and refuse names that lead out of its folder.",
                name,
            );
        }
        // Only an input whose every answer could be read was looked at.
        let fine = visitor.log[before..].iter().all(|r| {
            r["status"]
                .as_u64()
                .is_some_and(|s| s < 500 && s != 401 && s != 403)
        });
        if fine && visitor.asked > before && visitor.asked < MAX_REQUESTS {
            visitor.looked.insert(place.to_string());
        }
    }
    Ok(usable)
}

fn cookies(
    answer: &Answer,
    url: &Url,
    add: &mut impl FnMut(&str, Severity, &str, &Url, String, &str, &str),
) {
    for (_, cookie) in answer.headers.iter().filter(|(n, _)| n == "set-cookie") {
        let name = cookie.split('=').next().unwrap_or_default().trim();
        let lowered = name.to_lowercase();
        let signs_in = ["sess", "sid", "auth", "token", "jwt", "login"]
            .iter()
            .any(|w| lowered.contains(w));
        if !signs_in || lowered.contains("csrf") || lowered.contains("xsrf") {
            continue;
        }
        let rest = cookie.split_once(';').map_or("", |(_, r)| r).to_lowercase();
        let has = |word: &str| rest.split(';').any(|p| p.trim().starts_with(word));
        let mut missing = Vec::new();
        if !has("httponly") {
            missing.push("HttpOnly");
        }
        if !has("samesite") {
            missing.push("SameSite");
        }
        if url.scheme() == "https" && !has("secure") {
            missing.push("Secure");
        }
        if !missing.is_empty() {
            let mut place = url.clone();
            place.set_path("/");
            add(
                "web.cookie",
                if missing.contains(&"HttpOnly") {
                    Medium
                } else {
                    Low
                },
                "The sign-in cookie is not protected",
                &place,
                format!("\"{name}\" is missing {}", missing.join(", ")),
                "Set HttpOnly, SameSite=Lax and, with https, Secure.",
                name,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_that_change_something_are_recognised() {
        for link in [
            "/logout",
            "/item/3/delete?x=1",
            "/cart?add=5",
            "/api/sign_out",
            "/jobs/run",
        ] {
            assert!(changes(link), "{link}");
        }
        for link in [
            "/",
            "/search?q=1",
            "/about",
            "/users/3",
            "/docs/page?name=a",
            "/api/orders",
            "/api/orders/1",
        ] {
            assert!(!changes(link), "{link}");
        }
        assert_eq!(cookie_without_value("sid=abc; Path=/"), "sid=…; Path=/");
        assert_eq!(FILES.len(), 13);
    }
}
