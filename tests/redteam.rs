//! The running-app check and the scanner runner, against fixtures on this machine.
use alt_cli::redteam::{Ledger, Severity, probe, tools};
use std::{
    collections::BTreeSet,
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    sync::{Arc, Mutex},
};

type Seen = Arc<Mutex<Vec<String>>>;

/// A small web server that answers `(status, headers, body)`.
fn serve(
    answer: impl Fn(&str, &str) -> (u16, String, String) + Send + Sync + 'static,
) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let seen = Seen::default();
    let record = seen.clone();
    let answer = Arc::new(answer);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let (record, answer) = (record.clone(), answer.clone());
            std::thread::spawn(move || {
                let (mut text, mut buffer) = (Vec::new(), [0; 4096]);
                while !text.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buffer) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => text.extend_from_slice(&buffer[..n]),
                    }
                }
                let text = String::from_utf8_lossy(&text).into_owned();
                let line = text.lines().next().unwrap().to_owned();
                let path = line.split(' ').nth(1).unwrap().to_owned();
                record.lock().unwrap().push(line);
                let (status, headers, body) = answer(&path, &text);
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
                    body.len()
                );
            });
        }
    });
    (address, seen)
}
const HTML: &str = "Content-Type: text/html\r\n";

fn careless(path: &str, request: &str) -> (u16, String, String) {
    let (page, query) = path.split_once('?').unwrap_or((path, ""));
    let value = query.split('=').nth(1).unwrap_or_default();
    let plain = value
        .replace("%3C", "<")
        .replace("%3E", ">")
        .replace("%22", "\"")
        .replace("%27", "'")
        .replace("%2F", "/")
        .replace("%3A", ":");
    match page {
        "/" => {
            let origin = request
                .lines()
                .find_map(|l| l.strip_prefix("origin: ").or(l.strip_prefix("Origin: ")))
                .unwrap_or("none");
            (
                200,
                format!(
                    "{HTML}Server: demo/1.2\r\nAccess-Control-Allow-Origin: {origin}\r\nAccess-Control-Allow-Credentials: true\r\nSet-Cookie: session=verysecretvalue; Path=/\r\n"
                ),
                r#"<a href="/hello?name=you">hi</a> <a href="/item?id=1">item</a> <a href="/go?next=/a">go</a>
                <a href="/read?file=a.txt">read</a> <a href="/logout">out</a> <a href="/item/1/delete">x</a>
                <a href="http://elsewhere.invalid/x">other</a> <script src="/files/app.js"></script>
                <form action="/save" method="post"><input name="note"></form>
                <form action="/find"><input name="q"></form>"#
                    .into(),
            )
        }
        "/hello" => (200, HTML.into(), format!("<p>Hello {plain}</p>")),
        "/item" if plain.contains('\'') => (
            500,
            HTML.into(),
            "sqlite3.OperationalError: unrecognized token".into(),
        ),
        "/go" => (302, format!("Location: {plain}\r\n"), String::new()),
        "/read" if plain.ends_with("/etc/passwd") => {
            (200, String::new(), "root:x:0:0:root:/root:/bin/sh\n".into())
        }
        "/files/" => (200, HTML.into(), "<title>Index of /files/</title>".into()),
        "/.env" => (200, String::new(), "DB_PASSWORD=hunter2hunter2\n".into()),
        "/.git/HEAD" => (200, String::new(), "ref: refs/heads/main\n".into()),
        "/item" | "/find" | "/read" => (200, HTML.into(), "fine".into()),
        _ => (
            404,
            HTML.into(),
            "Traceback (most recent call last)\n File x".into(),
        ),
    }
}

fn allowed(address: &str) -> alt_cli::redteam::Target {
    let mut ledger = Ledger::default();
    ledger.allow(address, "It is mine", 1).unwrap().clone()
}

#[tokio::test]
async fn a_careless_app_is_seen_through_and_left_as_it_was() {
    let (address, seen) = serve(careless);
    let (out, log) = probe::run(&allowed(&address), &[], &Default::default(), |_| ())
        .await
        .unwrap();
    let checks: BTreeSet<_> = out.found.iter().map(|f| f.check.as_str()).collect();
    assert_eq!(
        checks,
        BTreeSet::from([
            "web.cookie",
            "web.cors-any",
            "web.error-details",
            "web.exposed-file",
            "web.file-read",
            "web.folder-list",
            "web.headers",
            "web.html-injection",
            "web.open-redirect",
            "web.sql",
            "web.version",
        ])
    );
    assert!(out.complete, "{:?}", out.not_covered);
    let env = out
        .found
        .iter()
        .find(|f| f.place.ends_with("/.env"))
        .unwrap();
    assert_eq!(env.severity, Severity::Critical);
    // Only GET, only pages that do not change anything.
    let seen = seen.lock().unwrap();
    assert!(seen.len() <= probe::MAX_REQUESTS);
    for line in seen.iter() {
        assert!(line.starts_with("GET "), "{line}");
        assert!(
            !["logout", "delete", "/save"]
                .iter()
                .any(|w| line.contains(w)),
            "{line}"
        );
    }
    // Neither the result nor the record holds what was private.
    let all = format!("{}{log}", serde_json::to_string(&out).unwrap());
    assert!(
        !all.contains("verysecretvalue") && !all.contains("hunter2"),
        "{all}"
    );
}

#[tokio::test]
async fn a_careful_app_and_one_that_answers_everything_give_no_false_alarms() {
    let safe = "Content-Type: text/html\r\nContent-Security-Policy: default-src 'self'; frame-ancestors 'none'\r\nX-Content-Type-Options: nosniff\r\nSet-Cookie: session=a; HttpOnly; SameSite=Lax\r\n";
    let (address, _) = serve(move |_, _| {
        (
            200,
            safe.into(),
            "<a href='/a?name=x'>a</a> Every address shows this page. KEY=1".into(),
        )
    });
    let (out, _) = probe::run(&allowed(&address), &[], &Default::default(), |_| ())
        .await
        .unwrap();
    assert!(out.found.is_empty(), "{:?}", out.found);
}

#[tokio::test]
async fn an_app_that_wants_a_pause_or_is_gone_is_not_called_safe() {
    let (address, seen) = serve(|path, _| {
        if path == "/" {
            (200, HTML.into(), "hi".into())
        } else {
            (429, HTML.into(), String::new())
        }
    });
    let (out, _) = probe::run(&allowed(&address), &[], &Default::default(), |_| ())
        .await
        .unwrap();
    assert!(!out.complete);
    assert_eq!(seen.lock().unwrap().len(), 2);
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let error = probe::run(
        &allowed(&format!("http://{port}")),
        &[],
        &Default::default(),
        |_| (),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("did not answer"), "{error:#}");
}

fn script(folder: &Path, text: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = folder.join("tool");
    std::fs::write(&path, format!("#!/bin/sh\n{text}")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[tokio::test]
async fn a_scanner_that_fails_is_never_a_clean_result() {
    let (root, project, bin) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let osv = tools::find("osv-scanner").unwrap();
    let run = async |text: &str| {
        let program = script(bin.path(), text);
        tools::run(
            root.path(),
            project.path(),
            osv,
            &program,
            None,
            &Default::default(),
        )
        .await
    };
    let (out, evidence) = run("echo '{\"results\":[]}'").await.unwrap();
    assert!(out.found.is_empty());
    assert_eq!(
        std::fs::read_to_string(evidence).unwrap(),
        "{\"results\":[]}\n"
    );
    let error = run("echo '{\"results\":[]}'; echo no network >&2; exit 127")
        .await
        .unwrap_err();
    assert!(error.to_string().contains("no network"), "{error:#}");
    assert!(run("exit 0").await.is_err());
    // It asks for a file this project does not have.
    let npm = tools::find("npm").unwrap();
    let program = script(bin.path(), "exit 0");
    let error = tools::run(
        root.path(),
        project.path(),
        npm,
        &program,
        None,
        &Default::default(),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("package-lock.json"));
    // Stopping ends the program and what it started.
    let program = script(bin.path(), "echo HALF; echo $$ > pid; sleep 60 & wait");
    let cancel = alt_cli::models::Cancel::default();
    let stop = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    let error = tools::run(root.path(), project.path(), osv, &program, None, &cancel)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "Stopped");
    let kept = alt_cli::redteam::evidence_dir(root.path(), project.path());
    for file in std::fs::read_dir(kept).unwrap() {
        let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
        assert!(!text.contains("HALF"), "half an answer was kept");
    }
}

#[tokio::test]
async fn an_app_that_is_broken_or_elsewhere_is_not_called_clean() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mode = Arc::new(AtomicUsize::new(0));
    let now = mode.clone();
    let (address, seen) = serve(move |path, request| {
        let (page, query) = path.split_once('?').unwrap_or((path, ""));
        match (now.load(Ordering::Relaxed), page) {
            // The start page leads to the app, as most do.
            (0 | 3, "/") => (302, "Location: /home\r\n".into(), String::new()),
            (0, "/home") => (200, HTML.into(), r#"<a href="/find?q=1">x</a>"#.into()),
            (0 | 3, "/find") if query.contains("%3Ci%3E") => {
                (200, HTML.into(), "alt7q<i>\"'".into())
            }
            (0 | 3, "/find") => (200, HTML.into(), "fine".into()),
            // Nothing links to the page any more, but it is still there.
            (3, "/home") => (200, HTML.into(), "empty".into()),
            (1, _) => (500, HTML.into(), "sorry".into()),
            (2, "/") => (
                302,
                "Location: http://elsewhere.invalid/a\r\n".into(),
                String::new(),
            ),
            (4, "/") => (200, HTML.into(), "hi".into()),
            (4, "/find") => (200, HTML.into(), "&lt;i&gt;".into()),
            _ => {
                let _ = request;
                (404, HTML.into(), String::new())
            }
        }
    });
    let mut ledger = Ledger::default();
    let target = allowed(&address);
    let source = format!("app {address}");
    let mut at = 0;
    let mut check = async |state: usize, ledger: &mut Ledger| {
        mode.store(state, Ordering::Relaxed);
        let again: Vec<_> = ledger
            .findings
            .iter()
            .map(|f| f.found.place.clone())
            .collect();
        let (out, _) = probe::run(&target, &again, &Default::default(), |_| ())
            .await
            .unwrap();
        at += 1;
        (ledger.record(&source, &out, at), out)
    };
    let injected = |ledger: &Ledger| {
        let f = ledger
            .findings
            .iter()
            .find(|f| f.found.check == "web.html-injection")
            .unwrap();
        (f.found.place.clone(), f.state.counts())
    };
    let (pass, _) = check(0, &mut ledger).await;
    assert!(pass.complete, "{:?}", pass.not_covered);
    let place = format!("{address}/find?q");
    assert_eq!(injected(&ledger), (place.clone(), true));
    let (pass, _) = check(1, &mut ledger).await;
    assert!(!pass.complete && pass.gone == 0, "{pass:?}");
    let (pass, _) = check(2, &mut ledger).await;
    assert!(!pass.complete && pass.gone == 0, "{pass:?}");
    assert!(
        pass.not_covered
            .iter()
            .any(|l| l.contains("http://elsewhere.invalid")),
        "{pass:?}"
    );
    let (pass, _) = check(3, &mut ledger).await;
    assert!(pass.complete);
    assert_eq!(injected(&ledger), (place.clone(), true), "it looks again");
    let (pass, _) = check(4, &mut ledger).await;
    assert!(pass.complete && pass.gone > 0);
    assert_eq!(injected(&ledger), (place, false));
    assert!(!seen.lock().unwrap().iter().any(|l| l.contains("elsewhere")));
}

#[tokio::test]
async fn scanners_that_follow_a_projects_settings_run_without_them() {
    let (root, project, bin) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let p = project.path();
    std::fs::write(p.join("package.json"), "{}").unwrap();
    std::fs::write(p.join("package-lock.json"), "{}").unwrap();
    std::fs::write(p.join(".npmrc"), "registry=http://x.invalid\naudit=false\n").unwrap();
    let program = script(
        bin.path(),
        "test -e .npmrc && exit 3\ntest -f package.json || exit 4\necho '{\"vulnerabilities\":{},\"metadata\":{\"dependencies\":{\"total\":1}}}'",
    );
    let npm = tools::find("npm").unwrap();
    let run = async || tools::run(root.path(), p, npm, &program, None, &Default::default()).await;
    let (out, _) = run().await.unwrap();
    assert!(
        out.not_covered.iter().any(|l| l.contains(".npmrc")),
        "{:?}",
        out.not_covered
    );
    // A link in their place could lead to something private.
    std::fs::remove_file(p.join("package-lock.json")).unwrap();
    std::os::unix::fs::symlink(bin.path().join("tool"), p.join("package-lock.json")).unwrap();
    assert!(run().await.is_err());
    // nuclei says nothing at all about an app that is not there.
    let nuclei = tools::find("nuclei").unwrap();
    let program = script(bin.path(), "exit 0");
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    for (address, there) in [
        (format!("http://{port}"), false),
        (serve(|_, _| (500, String::new(), String::new())).0, false),
        (serve(|_, _| (200, String::new(), String::new())).0, true),
    ] {
        let target = allowed(&address);
        let result = tools::run(
            root.path(),
            p,
            nuclei,
            &program,
            Some(&target),
            &Default::default(),
        )
        .await;
        assert_eq!(result.is_ok(), there, "{address}");
    }
}

const JSON: &str = "Content-Type: application/json\r\n";
const SCRIPT: &str = "Content-Type: application/javascript\r\n";
/// A key as Supabase makes it, put together here so that no file holds one.
fn supabase_key(role: &str) -> String {
    let part = |text: &str| {
        alt_cli::pictures::base64(text.as_bytes())
            .trim_end_matches('=')
            .replace('+', "-")
            .replace('/', "_")
    };
    format!(
        "{}.{}.{}",
        part(r#"{"alg":"HS256","typ":"JWT"}"#),
        part(&format!(
            r#"{{"iss":"supabase","role":"{role}","exp":2000000000}}"#
        )),
        "q7Rk2Xv9".repeat(5)
    )
}
fn names(out: &alt_cli::redteam::Outcome) -> BTreeSet<&str> {
    out.found.iter().map(|f| f.check.as_str()).collect()
}

#[tokio::test]
async fn lists_records_and_keys_that_strangers_can_have_are_found_and_not_kept() {
    let key = supabase_key("service_role");
    let script = format!(
        "const u=\"https://abcdefghijkl.supabase.co\",k=\"{key}\";db.from(\"orders\");fetch(`/api/orders/${{id}}`);fetch(\"/api/chat\",{{method:\"POST\"}});fetch(\"/api/delete-account\");\n//# sourceMappingURL=app.js.map"
    );
    let (address, seen) = serve(move |path, _| {
        match path {
        "/" => (200, HTML.into(), "<script type=\"module\" src=\"/assets/app.js\"></script>".into()),
        "/assets/app.js" => (200, SCRIPT.into(), script.clone()),
        "/assets/app.js.map" => (
            200,
            JSON.into(),
            r#"{"version":3,"sources":["../src/App.jsx"],"sourcesContent":["x"]}"#.into(),
        ),
        "/api/users" => (
            200,
            JSON.into(),
            r#"{"users":[{"id":1,"email":"ann@example.com","phone":"555-0101"},{"id":2,"email":"bob@example.com","phone":"555-0102"}]}"#.into(),
        ),
        "/api/orders/1" => (200, JSON.into(), r#"{"id":1,"address":"1 Example St"}"#.into()),
        "/api/orders/2" => (200, JSON.into(), r#"{"id":2,"address":"2 Example St"}"#.into()),
        "/api/chat" => (200, JSON.into(), r#"{"reply":"hello"}"#.into()),
        "/admin" => (
            200,
            HTML.into(),
            "<h1>Admin</h1><table><tr><td>ann@example.com</td></tr></table>".into(),
        ),
        _ => (404, HTML.into(), "not here".into()),
    }
    });
    let (out, log) = probe::run(&allowed(&address), &[], &Default::default(), |_| ())
        .await
        .unwrap();
    assert_eq!(
        names(&out),
        BTreeSet::from([
            "app.by-number",
            "app.open-admin",
            "app.open-ai",
            "app.open-data",
            "file.source-map",
            "secret.supabase-service",
            "web.headers",
        ]),
        "{:#?}",
        out.found
    );
    let list = out
        .found
        .iter()
        .find(|f| f.check == "app.open-data")
        .unwrap();
    assert_eq!(
        (&*list.place, &*list.shown),
        (
            &*format!("{address}/api/users"),
            "2 record(s) came without a sign-in. Fields about a person: email, phone"
        )
    );
    // Its database is another address, and nobody allowed that one.
    assert!(
        out.not_covered
            .iter()
            .any(|l| l.contains("abcdefghijkl.supabase.co") && l.contains("permission")),
        "{:?}",
        out.not_covered
    );
    // Only the names of fields and the number of records are left of it.
    let all = format!("{}{log}", serde_json::to_string(&out).unwrap());
    for value in ["ann@example.com", "555-0101", "Example St", &key[60..90]] {
        assert!(!all.contains(value), "{value}");
    }
    for line in seen.lock().unwrap().iter() {
        assert!(
            line.starts_with("GET ") && !line.contains("delete"),
            "{line}"
        );
    }
    assert!(seen.lock().unwrap().len() <= probe::MAX_REQUESTS);
}

#[tokio::test]
async fn an_app_that_asks_who_is_there_stays_silent() {
    let key = supabase_key("anon");
    // In parts, so that a scan of this file does not take it for a secret.
    let style = ["sk-", "a-long-name-of-a-style-with-words-only"].concat();
    let script = format!(
        "const u=\"https://abcdefghijkl.supabase.co\",k=\"{key}\";fetch(`/api/orders/${{id}}`);fetch(\"/api/chat\");fetch(\"/api/stores\");fetch(\"/api/products\");class_=\"{style}\";"
    );
    let head = format!(
        "{HTML}Content-Security-Policy: default-src 'self'; frame-ancestors 'none'\r\nX-Content-Type-Options: nosniff\r\n"
    );
    let (address, _) = serve(move |path, _| {
        match path {
        "/" => (200, head.clone(), "<script src=\"/app.js\"></script>".into()),
        "/app.js" => (200, SCRIPT.into(), script.clone()),
        // What a shop wants people to find, and what says nothing about anyone.
        "/api/stores" => (
            200,
            JSON.into(),
            r#"[{"id":1,"address":"1 Example St","phone":"555-0101"},{"id":2,"address":"2 Example St","phone":"555-0102"}]"#.into(),
        ),
        "/api/products" => (200, JSON.into(), r#"[{"id":1,"name":"Mug","price":12}]"#.into()),
        "/api/products/1" => (200, JSON.into(), r#"{"id":1,"name":"Mug"}"#.into()),
        "/api/products/2" => (200, JSON.into(), r#"{"id":2,"name":"Cup"}"#.into()),
        "/admin" => (200, head.clone(), "<h1>Admin</h1><form><input type=\"password\"></form>".into()),
        "/app.js.map" => (404, HTML.into(), String::new()),
        p if p.starts_with("/api/") => (401, JSON.into(), r#"{"error":"Sign in first"}"#.into()),
        _ => (404, head.clone(), "not here".into()),
    }
    });
    let (out, _) = probe::run(&allowed(&address), &[], &Default::default(), |_| ())
        .await
        .unwrap();
    assert!(out.found.is_empty(), "{:#?}", out.found);
    assert!(out.complete, "{:?}", out.not_covered);

    // An app that is put together in the browser shows one page everywhere.
    let shell = "<html><head><title>App</title></head><body><div id=\"root\"></div><!-- users orders settings --></body></html>";
    let head = "Content-Type: text/html\r\nContent-Security-Policy: default-src 'self'; frame-ancestors 'none'\r\nX-Content-Type-Options: nosniff\r\n";
    let (address, _) = serve(move |_, _| (200, head.into(), shell.into()));
    let (out, _) = probe::run(&allowed(&address), &[], &Default::default(), |_| ())
        .await
        .unwrap();
    assert!(out.found.is_empty(), "{:#?}", out.found);
}

#[tokio::test]
async fn the_apps_database_is_only_asked_for_numbers_and_only_when_it_is_listed() {
    let (database, asked) = serve(|path, request| {
        // Closed for one table, open for the other two.
        assert!(request.to_lowercase().contains("apikey: "));
        match path.split('?').next().unwrap() {
            "/rest/v1/orders" => (200, "Content-Range: 0-0/3\r\n".into(), String::new()),
            "/rest/v1/profiles" => (200, "Content-Range: */0\r\n".into(), String::new()),
            _ => (401, String::new(), String::new()),
        }
    });
    let script = format!(
        "const u=\"{database}\",k=\"{}\";db.from(\"orders\");db.from(\"profiles\");db.from(\"payments\");db.from(\"products\")",
        supabase_key("anon")
    );
    let (address, _) = serve(move |path, _| match path {
        "/" => (200, HTML.into(), format!("<script>{script}</script>")),
        _ => (404, HTML.into(), String::new()),
    });
    let tables = |out: &alt_cli::redteam::Outcome| -> Vec<String> {
        out.found
            .iter()
            .filter(|f| f.check == "app.open-table")
            .map(|f| f.title.clone())
            .collect()
    };
    let target = allowed(&address);
    let (out, _) = probe::run(&target, &[], &Default::default(), |_| ())
        .await
        .unwrap();
    assert!(tables(&out).is_empty() && asked.lock().unwrap().is_empty());
    let others = [allowed(&database)];
    let (out, _) = probe::run_with(&target, &others, &[], &Default::default(), |_| ())
        .await
        .unwrap();
    assert_eq!(
        tables(&out),
        ["Anyone can read 3 row(s) of the table \"orders\""]
    );
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 3, "{asked:?}");
    assert!(
        asked
            .iter()
            .all(|l| l.starts_with("HEAD ") && l.contains("limit=1"))
    );
}

#[tokio::test]
async fn a_permission_that_ends_stops_the_check() {
    let (address, seen) = serve(|_, _| (200, HTML.into(), "hi".into()));
    let mut target = allowed(&address);
    target.until = Some(1);
    let error = probe::run(&target, &[], &Default::default(), |_| ())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("run out"), "{error:#}");
    assert!(seen.lock().unwrap().is_empty());
}

/// The made-up shop, with keys put in and the settings file committed.
fn shop(name: &str) -> tempfile::TempDir {
    fn copy(from: &Path, to: &Path, keys: &[(&str, String)]) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            if entry.path().is_dir() {
                copy(&entry.path(), &to.join(name), keys);
                continue;
            }
            let mut text = std::fs::read_to_string(entry.path()).unwrap();
            for (mark, key) in keys {
                text = text.replace(mark, key);
            }
            let name = if name == "dot-env" { ".env" } else { &name };
            std::fs::write(to.join(name), text).unwrap();
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let keys = [
        ("@SERVICE_KEY@", supabase_key("service_role")),
        ("@ANON_KEY@", supabase_key("anon")),
        ("@STRIPE_KEY@", format!("sk_live_{}", "a7Kq2Xw9".repeat(3))),
    ];
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    copy(&from, dir.path(), &keys);
    for args in [
        &["init", "-q"][..],
        &["add", "-A", "-f"],
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-qm",
            "one",
        ],
    ] {
        let done = std::process::Command::new("git")
            .current_dir(dir.path())
            .args(args)
            .status()
            .unwrap();
        assert!(done.success(), "{args:?}");
    }
    dir
}

/// The careless page from above, with what a built app usually adds to it.
fn careless_shop(path: &str, request: &str) -> (u16, String, String) {
    let page = path.split('?').next().unwrap();
    match page {
        "/" => {
            let (status, headers, body) = careless(path, request);
            (status, headers, body + "<script src=\"/built/shop.js\"></script>")
        }
        "/built/shop.js" => (
            200,
            SCRIPT.into(),
            format!(
                "const k=\"{}\";fetch(\"/api/orders/\"+id);fetch(\"/api/chat\");\n//# sourceMappingURL=shop.js.map",
                supabase_key("service_role")
            ),
        ),
        "/built/shop.js.map" => (
            200,
            JSON.into(),
            r#"{"version":3,"sources":["../src/App.jsx"],"sourcesContent":["x"]}"#.into(),
        ),
        "/api/users" => (
            200,
            JSON.into(),
            r#"[{"id":1,"email":"ann@example.com","role":"admin"},{"id":2,"email":"bob@example.com","role":"customer"}]"#.into(),
        ),
        "/api/orders/1" => (200, JSON.into(), r#"{"id":1,"address":"1 Example St"}"#.into()),
        "/api/orders/2" => (200, JSON.into(), r#"{"id":2,"address":"2 Example St"}"#.into()),
        "/api/chat" => (200, JSON.into(), r#"{"reply":"Hello, what may I do?"}"#.into()),
        "/admin" => (
            200,
            HTML.into(),
            "<h1>Admin</h1><table><tr><td>ann@example.com</td></tr></table>".into(),
        ),
        _ => careless(path, request),
    }
}
/// The same shop put right: the same addresses, inputs and lists.
fn careful_shop(path: &str, _: &str) -> (u16, String, String) {
    let head = format!(
        "{HTML}Content-Security-Policy: default-src 'self'; frame-ancestors 'none'\r\nX-Content-Type-Options: nosniff\r\nSet-Cookie: session=verysecretvalue; Path=/; Secure; HttpOnly; SameSite=Lax\r\n"
    );
    let (page, query) = path.split_once('?').unwrap_or((path, ""));
    match page {
        "/" => (
            200,
            head,
            r#"<a href="/hello?name=you">hi</a> <a href="/item?id=1">item</a> <a href="/go?next=/a">go</a>
            <a href="/read?file=a.txt">read</a> <a href="/logout">out</a>
            <form action="/find"><input name="q"></form><script src="/built/shop.js"></script>"#
                .into(),
        ),
        // What was typed is shown as text.
        "/hello" => (200, head, format!("<p>Hello {}</p>", query.replace('%', "&#37;"))),
        "/item" | "/find" => (200, head, "fine".into()),
        "/go" => (302, format!("{head}Location: /a\r\n"), String::new()),
        "/built/shop.js" => (
            200,
            SCRIPT.into(),
            format!(
                "const k=\"{}\";fetch(\"/api/orders/\"+id);fetch(\"/api/chat\");fetch(\"/api/stores\")",
                supabase_key("anon")
            ),
        ),
        "/api/stores" => (
            200,
            JSON.into(),
            r#"[{"id":1,"name":"Main Street","phone":"555-0100"}]"#.into(),
        ),
        "/admin" => (
            200,
            head,
            "<h1>Sign in</h1><form method=\"post\"><input type=\"password\" name=\"word\"></form>"
                .into(),
        ),
        p if p.starts_with("/api/") => (401, JSON.into(), r#"{"error":"Sign in first"}"#.into()),
        _ => (404, head, "not here".into()),
    }
}

/// What is planted in the careless shop: a name for it, and the checks that see it.
const IN_THE_CODE: &[(&str, &[&str])] = &[
    ("Keys in a committed settings file", &["secret.stripe"]),
    ("Database question built from text", &["code.sql"]),
    ("Raw HTML in a page", &["code.html"]),
    ("Sign-in token kept by the page", &["code.token-in-storage"]),
    (
        "Master key of the database in the page",
        &["secret.supabase-service"],
    ),
    ("Table without row rules", &["db.no-rules"]),
    ("Private table anyone may read", &["db.open-read"]),
    ("Firebase rules open to all", &["firebase.open-write"]),
    ("AI address without sign-in or limit", &["ai.open-endpoint"]),
    (
        "Payment message without a signature",
        &["pay.unsigned-webhook"],
    ),
    ("Someone else's order by number", &["data.no-owner"]),
    ("Admin known only to the page", &["admin.page-only"]),
    ("Admin address without a check", &["admin.open-route"]),
    ("Model and prompt from the browser", &["ai.browser-picks"]),
    ("Price from the browser", &["pay.browser-price"]),
    ("Credits from the browser", &["pay.browser-paid"]),
    ("Every field from the browser", &["data.any-field"]),
    ("Own role at sign-up", &["data.self-admin"]),
    ("Mail to anybody", &["mail.open-relay"]),
    ("Function with verify_jwt off", &["function.open"]),
    ("Password compared in the page", &["page.password"]),
    ("Paid mark kept by the browser", &["page.keeps-role"]),
    (
        "Secret setting built into the page",
        &["page.secret-setting"],
    ),
    ("Rule that lets everyone write", &["db.open-write"]),
    ("Own role in the database", &["db.self-admin"]),
    ("Own credits in the database", &["db.self-paid"]),
    ("Joining without an invitation", &["db.self-invited"]),
    ("Rule that believes a request header", &["db.browser-id"]),
    ("Database function open to all", &["db.open-function"]),
    ("Files anyone may delete", &["db.open-files"]),
];
const IN_THE_RUNNING_APP: &[(&str, &[&str])] = &[
    ("Settings file on the web", &["web.exposed-file /.env"]),
    ("Old versions on the web", &["web.exposed-file /.git/HEAD"]),
    ("Any file of the server", &["web.file-read"]),
    ("Way into the database", &["web.sql"]),
    ("Text that becomes page code", &["web.html-injection"]),
    ("Any website may read answers", &["web.cors-any"]),
    ("Cookie without its marks", &["web.cookie"]),
    ("Error page with inner details", &["web.error-details"]),
    ("Link that leads anywhere", &["web.open-redirect"]),
    ("Missing page protections", &["web.headers"]),
    ("Tells its version", &["web.version"]),
    ("Key in the page's script", &["secret.supabase-service"]),
    ("Source map with the code", &["file.source-map"]),
    ("List of customers", &["app.open-data"]),
    ("Records by number", &["app.by-number"]),
    ("Admin page open to all", &["app.open-admin"]),
    ("AI address open to all", &["app.open-ai"]),
];
fn score(title: &str, planted: &[(&str, &[&str])], found: &[String], twin: usize) -> usize {
    let seen = |checks: &[&str]| {
        checks.iter().all(|c| {
            found
                .iter()
                .any(|f| f == c || f.split(' ').next() == Some(c))
        })
    };
    println!("\n{title}");
    for (name, checks) in planted {
        println!(
            "  {:<6} {name}",
            if seen(checks) { "found" } else { "MISSED" }
        );
    }
    let count = planted.iter().filter(|(_, c)| seen(c)).count();
    println!(
        "  {count} of {} found, {twin} false alarm(s) in the careful twin",
        planted.len()
    );
    count
}

#[tokio::test]
async fn every_planted_hole_is_found_and_the_careful_twin_stays_silent() {
    use alt_cli::redteam::{self, Finding};
    let none = Default::default();
    let mut all: Vec<(Vec<Finding>, Vec<Finding>, String)> = Vec::new();
    for (name, answer) in [
        ("careless-app", careless_shop as fn(&str, &str) -> _),
        ("careful-app", careful_shop),
    ] {
        let (data, project) = (tempfile::tempdir().unwrap(), shop(name));
        let (root, project) = (data.path(), project.path());
        let (address, _) = serve(answer);
        redteam::update(root, project, |ledger| {
            ledger.allow(&address, "", 1).map(|_| ())
        })
        .unwrap();
        for check in ["sweep".to_owned(), format!("app {address}")] {
            let pass = redteam::check(root, project, &check, &none, |_| ())
                .await
                .unwrap();
            assert!(pass.complete, "{name} {check}: {:?}", pass.not_covered);
        }
        let ledger = redteam::load(root, project).unwrap();
        let (code, app) = ledger
            .findings
            .iter()
            .cloned()
            .partition(|f| f.source == "sweep");
        for format in ["customer", "markdown", "sarif", "json"] {
            let text = ledger.report(format).unwrap();
            for value in [
                "ann@example.com",
                "Example St",
                "hunter2",
                "verysecretvalue",
                "blue-mug",
            ] {
                assert!(!text.contains(value), "{value} in the {format} report");
            }
        }
        all.push((code, app, ledger.report("customer").unwrap()));
    }
    let list = |found: &[Finding]| -> Vec<String> {
        found
            .iter()
            .map(|f| match f.found.check.as_str() {
                "web.exposed-file" => {
                    let at = f.found.place.splitn(4, '/').nth(3).unwrap_or_default();
                    format!("web.exposed-file /{at}")
                }
                check => check.to_owned(),
            })
            .collect()
    };
    let (careless, careful) = (&all[0], &all[1]);
    let code = score(
        "The project's files",
        IN_THE_CODE,
        &list(&careless.0),
        careful.0.len(),
    );
    let app = score(
        "The running app",
        IN_THE_RUNNING_APP,
        &list(&careless.1),
        careful.1.len(),
    );
    let silent = |found: &[Finding]| {
        let list: Vec<_> = found.iter().map(|f| (&f.found.title, f.place())).collect();
        assert!(list.is_empty(), "false alarms: {list:#?}");
    };
    silent(&careful.0);
    silent(&careful.1);
    assert_eq!(code, IN_THE_CODE.len(), "{:#?}", list(&careless.0));
    assert_eq!(app, IN_THE_RUNNING_APP.len(), "{:#?}", list(&careless.1));
    assert!(careless.2.contains("Fix Before Anyone Uses It"));
    assert!(careful.2.contains("None of the mistakes this check knows"));
}

#[tokio::test]
async fn a_record_asked_for_by_its_number_is_found_in_a_question_too() {
    let shop = |open: bool| {
        move |path: &str, _: &str| match path {
            "/" => (
                200,
                HTML.into(),
                "<script>fetch(\"/api/orders?id=\"+n);fetch(\"/api/stores?id=1\")</script>".into(),
            ),
            "/api/orders?id=1" | "/api/stores?id=1" if open => (
                200,
                JSON.into(),
                r#"[{"id":1,"address":"1 Example St"}]"#.into(),
            ),
            "/api/orders?id=2" | "/api/stores?id=2" if open => (
                200,
                JSON.into(),
                r#"[{"id":2,"address":"2 Example St"}]"#.into(),
            ),
            // The same answer for every number is nobody's record.
            "/api/orders?id=1" | "/api/orders?id=2" => (
                200,
                JSON.into(),
                r#"[{"id":0,"address":"Example St"}]"#.into(),
            ),
            _ => (404, HTML.into(), String::new()),
        }
    };
    let (address, _) = serve(shop(true));
    let target = allowed(&address);
    let (out, _) = probe::run(&target, &[], &Default::default(), |_| ())
        .await
        .unwrap();
    let places = |out: &alt_cli::redteam::Outcome| -> Vec<String> {
        out.found
            .iter()
            .filter(|f| f.check.starts_with("app."))
            .map(|f| f.place.clone())
            .collect()
    };
    let place = format!("{address}/api/orders?id=1");
    assert_eq!(places(&out), [place.as_str()]);
    // It is asked again where it was found, even when no script names it now.
    let (closed, seen) = serve(|_, _| (404, HTML.into(), String::new()));
    let again = [place.replace(&address, &closed)];
    probe::run(&allowed(&closed), &again, &Default::default(), |_| ())
        .await
        .unwrap();
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("/api/orders?id=1 "))
    );
    let (address, _) = serve(shop(false));
    let (out, _) = probe::run(&allowed(&address), &[], &Default::default(), |_| ())
        .await
        .unwrap();
    assert!(places(&out).is_empty(), "{:#?}", out.found);
}
