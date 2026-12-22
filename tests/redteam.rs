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
