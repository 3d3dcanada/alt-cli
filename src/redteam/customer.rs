//! The report for the person whose app was checked: one file, to open or to
//! print. It says what is wrong, why that matters, how sure we are and how to
//! fix it, and what was not looked at. No line of code and no value found in
//! the project or the app is in it.
use super::{Finding, Ledger, Severity, State, Sure, one_line};
use std::{collections::BTreeMap, fmt::Write};

/// What no report from this program may leave out.
pub const PROMISE: &str =
    "A check like this lowers the risk. It cannot promise that there are no holes.";

/// Places named in full before the rest is only counted.
const PLACES: usize = 12;

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in one_line(&crate::display_text(text), 2000).chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}
fn weight(severity: Severity) -> (&'static str, &'static str) {
    match severity {
        Severity::Critical => ("Fix Before Anyone Uses It", "critical"),
        Severity::High => ("Fix This Week", "high"),
        Severity::Medium => ("Fix Soon", "medium"),
        _ => ("When There Is Time", "low"),
    }
}
/// What was seen, when it is our own sentence. The rest is lines from the
/// project, which stay there.
fn seen(f: &Finding) -> &str {
    let ours = match &*f.found.check {
        "ai.orders" | "ai.hidden-text" => false,
        check => {
            matches!(
                check.split('.').next().unwrap_or_default(),
                "db" | "firebase"
                    | "ai"
                    | "mail"
                    | "pay"
                    | "data"
                    | "admin"
                    | "function"
                    | "page"
                    | "app"
                    | "web"
            ) && !(check == "web.cors-any" && f.source == "sweep")
        }
    };
    if ours { &f.found.shown } else { "" }
}
fn kind_of_check(source: &str) -> String {
    match source.split(' ').collect::<Vec<_>>().as_slice() {
        ["sweep"] => "The project's files".into(),
        ["history"] => "Earlier versions of the files".into(),
        ["app", address] => format!("The running app at {address}"),
        ["tool", name, ..] => format!("The program {name}"),
        ["model" | "hunt", ..] => "An AI that looked for holes".into(),
        _ => source.into(),
    }
}
/// A key's name says nothing about what is wrong with it.
fn title(f: &Finding) -> String {
    let title = &f.found.title;
    match &*f.source {
        "sweep" if f.found.check.starts_with("secret.") => {
            format!("{title} is in the project's files")
        }
        "history" if f.found.check.starts_with("secret.") => {
            format!("{title} is in an earlier version of the files")
        }
        _ => title.clone(),
    }
}
fn number(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

pub fn html(ledger: &Ledger) -> String {
    let day = |at: i64| {
        let text = crate::schedule::local(at);
        text.split(' ').next().unwrap_or_default().to_owned()
    };
    let name = ledger
        .project
        .file_name()
        .unwrap_or_default()
        .to_string_lossy();
    let open: Vec<&Finding> = ledger
        .findings
        .iter()
        .filter(|f| matches!(f.state, State::Open | State::Confirmed))
        .collect();
    let mut out = String::with_capacity(32 * 1024);
    let _ = write!(
        out,
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:\">\n<meta name=\"robots\" content=\"noindex\">\n<title>App Check: {0}</title>\n<style>{STYLE}</style>\n</head>\n<body>\n<main>\n<header>\n<p class=\"small\">App Check</p>\n<h1>{0}</h1>\n<p class=\"small\">Written {1}</p>\n</header>\n",
        escape(&name),
        day(super::now()),
    );

    // The summary.
    let mut counts = BTreeMap::new();
    for f in &open {
        *counts.entry(weight(f.found.severity).1).or_insert(0usize) += 1;
    }
    let finished = !ledger.passes.is_empty() && last_passes(ledger).iter().all(|p| p.complete);
    let lead = match (ledger.passes.is_empty(), open.len()) {
        (true, _) => "Nothing was checked yet.".to_owned(),
        (_, 0) => {
            "None of the mistakes this check knows was found in what it looked at.".to_owned()
        }
        (_, n) => format!(
            "{} to deal with. Mistakes of the same kind are told together.",
            number(n, "thing", "things")
        ),
    };
    let _ = write!(
        out,
        "<section>\n<h2>In Short</h2>\n<p class=\"lead\">{lead}</p>\n"
    );
    if !open.is_empty() {
        out.push_str("<ul class=\"counts\">\n");
        for severity in [
            Severity::Critical,
            Severity::High,
            Severity::Medium,
            Severity::Low,
        ] {
            let (words, class) = weight(severity);
            let _ = writeln!(
                out,
                "<li class=\"{class}\"><b>{}</b> <span>{words}</span></li>",
                counts.get(class).copied().unwrap_or(0)
            );
        }
        out.push_str("</ul>\n");
    }
    let _ = writeln!(out, "<p>{PROMISE}</p>");
    if !finished && !ledger.passes.is_empty() {
        out.push_str("<p>One of the checks did not finish. Look under What Was Not Checked.</p>\n");
    }
    out.push_str("</section>\n");

    // What is wrong, the heaviest first. The same kind of mistake is told once.
    let mut count = 0;
    for class in ["critical", "high", "medium", "low"] {
        let mut kinds: Vec<Vec<&Finding>> = Vec::new();
        for f in open.iter().filter(|f| weight(f.found.severity).1 == class) {
            match kinds
                .iter_mut()
                .find(|k| k[0].found.check == f.found.check && k[0].found.sure == f.found.sure)
            {
                Some(kind) => kind.push(f),
                None => kinds.push(vec![f]),
            }
        }
        let Some(first) = kinds.first() else { continue };
        let _ = write!(
            out,
            "<section class=\"{class}\">\n<h2>{}</h2>\n<ol class=\"rows\" start=\"{}\">\n",
            weight(first[0].found.severity).0,
            count + 1
        );
        for kind in &kinds {
            count += 1;
            row(&mut out, count, kind);
        }
        out.push_str("</ol>\n</section>\n");
    }

    checked(&mut out, ledger, &day);

    let list = |out: &mut String, title: &str, words: &str, rows: &[String]| {
        if !rows.is_empty() {
            let _ = write!(
                out,
                "<section>\n<h2>{title}</h2>\n<p>{words}</p>\n<ul class=\"plain\">\n"
            );
            for row in rows {
                let _ = writeln!(out, "<li>{row}</li>");
            }
            out.push_str("</ul>\n</section>\n");
        }
    };
    let with = |state: State| ledger.findings.iter().filter(move |f| f.state == state);
    let fixed: Vec<_> = with(State::Fixed)
        .map(|f| {
            let when = f.history.last().map_or(f.last_seen, |e| e.at);
            format!(
                "{} <span class=\"small\">{}</span>",
                escape(&title(f)),
                day(when)
            )
        })
        .collect();
    list(
        &mut out,
        "No Longer There",
        "Found earlier, and gone the last time we looked.",
        &fixed,
    );
    let aside: Vec<_> = with(State::FalseAlarm)
        .map(|f| match &*f.note {
            "" => escape(&title(f)),
            note => format!(
                "{} <span class=\"small\">{}</span>",
                escape(&title(f)),
                escape(note)
            ),
        })
        .collect();
    list(
        &mut out,
        "Looked At and Set Aside",
        "A person looked at these and found that they are meant this way.",
        &aside,
    );
    let claims = with(State::Claimed).count();
    if claims > 0 {
        let _ = write!(
            out,
            "<section>\n<h2>Not Confirmed</h2>\n<p>An AI named {} that nobody has confirmed yet. They are not counted above.</p>\n</section>\n",
            number(claims, "more possible hole", "more possible holes")
        );
    }

    out.push_str("<section>\n<h2>How Sure We Are</h2>\n<ul class=\"plain\">\n");
    for sure in [Sure::Seen, Sure::Likely, Sure::Look] {
        let _ = writeln!(out, "<li>{}</li>", sure.words());
    }
    let _ = write!(
        out,
        "</ul>\n</section>\n<footer>\n<p>{PROMISE}</p>\n<p class=\"small\">Made with Alt {}. This report lists weak places. Give it only to people who fix them.</p>\n</footer>\n</main>\n</body>\n</html>\n",
        env!("CARGO_PKG_VERSION")
    );
    out
}

fn row(out: &mut String, count: usize, kind: &[&Finding]) {
    let first = kind[0];
    let _ = write!(
        out,
        "<li id=\"n{count}\">\n<h3>{}</h3>\n<dl>\n",
        escape(&title(first))
    );
    let mut part = |name: &str, text: &str| {
        if !text.is_empty() {
            let _ = writeln!(out, "<dt>{name}</dt><dd>{text}</dd>");
        }
    };
    part("Why it matters", &escape(first.found.why()));
    part("Where", &format!("<code>{}</code>", escape(&first.place())));
    part("What we saw", &escape(seen(first)));
    part("How sure", &escape(first.found.sure.words()));
    part("How to fix it", &escape(&first.found.fix));
    let more = &kind[1..];
    if !more.is_empty() {
        let mut list = String::from("<ul>");
        for f in more.iter().take(PLACES) {
            let _ = write!(
                list,
                "<li>{}<br><code>{}</code></li>",
                escape(&title(f)),
                escape(&f.place())
            );
        }
        if more.len() > PLACES {
            let _ = write!(list, "<li>and {} more</li>", more.len() - PLACES);
        }
        list.push_str("</ul>");
        part("The same kind", &list);
    }
    out.push_str("</dl>\n</li>\n");
}

fn last_passes(ledger: &Ledger) -> Vec<&super::Pass> {
    let mut last = BTreeMap::new();
    for pass in &ledger.passes {
        last.insert(&pass.source, pass);
    }
    last.into_values().collect()
}
fn checked(out: &mut String, ledger: &Ledger, day: &impl Fn(i64) -> String) {
    let passes = last_passes(ledger);
    out.push_str("<section>\n<h2>What Was Checked</h2>\n<ul class=\"plain\">\n");
    if passes.is_empty() {
        out.push_str("<li>Nothing yet.</li>\n");
    }
    for pass in &passes {
        let _ = writeln!(
            out,
            "<li>{}: {}, on {}{}</li>",
            escape(&kind_of_check(&pass.source)),
            escape(&pass.looked_at),
            day(pass.at),
            if pass.complete {
                ""
            } else {
                ". It did not finish"
            }
        );
    }
    for t in &ledger.targets {
        let _ = match t.until {
            Some(until) if !t.local() => writeln!(
                out,
                "<li>Permission to test {}: {}, until {}. {}</li>",
                escape(&t.origin),
                escape(&t.allowed_by),
                day(until),
                if t.test_data {
                    "Its records were made for the test"
                } else {
                    "No address that may hold customers' records was opened"
                }
            ),
            _ => writeln!(
                out,
                "<li>The app at {} ran on the same computer as this check</li>",
                escape(&t.origin)
            ),
        };
    }
    out.push_str(
        "</ul>\n</section>\n<section>\n<h2>What Was Not Checked</h2>\n<ul class=\"plain\">\n",
    );
    let mut said = std::collections::BTreeSet::new();
    for left in passes.iter().flat_map(|p| &p.not_covered) {
        if said.insert(left) {
            let mut text = escape(left);
            if let Some(first) = text.get(..1) {
                let first = first.to_uppercase();
                text.replace_range(..1, &first);
            }
            let _ = writeln!(out, "<li>{text}</li>");
        }
    }
    if !passes.iter().any(|p| p.source.starts_with("app ")) {
        out.push_str("<li>The running app. Only its files were read</li>\n");
    }
    if !passes.iter().any(|p| p.source == "sweep") {
        out.push_str("<li>The project's files. Only the running app was looked at</li>\n");
    }
    out.push_str("<li>Whether people can be tricked, and whether the companies the app depends on do their part</li>\n</ul>\n</section>\n");
}

const STYLE: &str = r#"
:root{color-scheme:dark}
*{box-sizing:border-box}
body{margin:0;background:#0A0B0D url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='56' height='97' viewBox='0 0 56 97'%3E%3Cpath d='M28 1 55 16.500v32L28 64 1 48.500v-32zM28 64v33M1 48.500 0 49M55 48.500l1 .5' fill='none' stroke='%23fff' stroke-opacity='.035'/%3E%3C/svg%3E");color:#E8EAED;font:17px/1.55 Geist,system-ui,-apple-system,"Segoe UI",sans-serif;overflow-wrap:anywhere}
main{max-width:880px;margin:0 auto;padding:40px 20px 64px}
header{padding-bottom:8px}
h1{font-size:clamp(32px,7vw,52px);line-height:1.1;letter-spacing:-.02em;margin:4px 0 8px;font-weight:600}
h2{font-size:24px;line-height:1.25;margin:0 0 14px;font-weight:600;letter-spacing:-.01em}
h3{font-size:19px;line-height:1.35;margin:0 0 12px;font-weight:600}
p{margin:0 0 12px;max-width:65ch}
section{padding:36px 0 0}
.small{color:#A3A9B2;font-size:15px;margin:0}
.lead{font-size:21px;line-height:1.4}
.counts{list-style:none;margin:0 0 16px;padding:0;border-top:1px solid #25282D}
.counts li{display:flex;align-items:baseline;gap:14px;padding:9px 0;border-bottom:1px solid #25282D}
.counts b{min-width:2ch;text-align:right;font-size:21px;font-weight:600;font-variant-numeric:tabular-nums}
.counts .critical b{color:#FF7A6B}.counts .high b{color:#FFB454}
.rows{list-style:none;margin:0;padding:0;border-top:1px solid #25282D;counter-reset:none}
.rows>li{display:list-item;position:relative;padding:22px 0 22px 52px;border-bottom:1px solid #25282D}
.rows>li::before{content:counter(list-item);position:absolute;left:0;top:20px;color:#04D9C4;font-size:21px;font-weight:600;font-variant-numeric:tabular-nums}
dl{margin:0;display:grid;grid-template-columns:140px minmax(0,1fr);gap:8px 18px}
dt{color:#A3A9B2;font-size:15px;line-height:1.75}
dd{margin:0}
dd ul{margin:0;padding:0;list-style:none}
dd li{padding:0 0 8px}
code{font:15px/1.5 "Geist Mono",ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;color:#04D9C4}
.plain{margin:0;padding:0;list-style:none;border-top:1px solid #25282D}
.plain li{padding:10px 0;border-bottom:1px solid #25282D}
footer{padding-top:40px}
@media (max-width:640px){main{padding:28px 18px 48px}.rows>li{padding-left:38px}dl{grid-template-columns:minmax(0,1fr);gap:0}dd{padding-bottom:10px}}
@page{margin:16mm 14mm}
@media print{:root{color-scheme:light}body{background:#fff;color:#111;font-size:11pt}main{max-width:none;padding:0}.small,dt{color:#444}code,.rows>li::before,.counts .critical b,.counts .high b{color:#111}.counts,.counts li,.rows,.rows>li,.plain,.plain li{border-color:#bbb}h2{break-after:avoid}.rows>li{break-inside:avoid}}
"#;

#[cfg(test)]
mod tests {
    use super::super::{Found, Outcome};
    use super::*;

    fn found(check: &str, severity: Severity, sure: Sure, title: &str, key: &str) -> Found {
        Found {
            check: check.into(),
            severity,
            sure,
            title: title.into(),
            place: "supabase/migrations/1.sql".into(),
            line: Some(3),
            shown: "a line <b>of theirs</b>".into(),
            fix: "Do this.".into(),
            key: key.into(),
        }
    }

    #[test]
    fn the_customers_report_says_what_why_where_how_sure_and_how_to_fix() {
        let mut ledger = Ledger {
            project: "/work/shop <x>".into(),
            ..Default::default()
        };
        let mut all = vec![
            found(
                "web.version",
                Severity::Info,
                Sure::Seen,
                "Tells its version",
                "",
            ),
            found(
                "secret.openai",
                Severity::Critical,
                Sure::Seen,
                "An OpenAI-style API key",
                "sk",
            ),
        ];
        for n in 0..20 {
            all.push(found(
                "db.no-rules",
                Severity::Critical,
                Sure::Likely,
                &format!("Everyone can read and change the table \"t{n}\""),
                &n.to_string(),
            ));
        }
        let outcome = Outcome {
            found: all,
            looked_at: "12 text files".into(),
            not_covered: vec!["pages behind a sign-in".into()],
            complete: true,
            ..Default::default()
        };
        ledger.record("sweep", &outcome, 5);
        ledger
            .allow("https://shop.example", "The owner signed on paper", 7)
            .unwrap();
        let text = html(&ledger);
        for part in [
            "shop &lt;x&gt;",
            "22 things to deal with.",
            "API key is in the project&#39;s files",
            "Why it matters",
            "supabase/migrations/1.sql:3",
            "Nobody tried it",
            "Do this.",
            "and 7 more",
            "The owner signed on paper",
            "Pages behind a sign-in",
            "12 text files",
            "a line &lt;b&gt;of theirs&lt;/b&gt;",
        ] {
            assert!(text.contains(part), "{part} is missing");
        }
        assert_eq!(text.matches(PROMISE).count(), 2);
        // The heaviest comes first, and one kind of mistake is told once.
        assert!(text.find("Fix Before").unwrap() < text.find("When There Is").unwrap());
        assert_eq!(text.matches("<li id=").count(), 3);
        // What was in the project beside a key stays out.
        let key = text.split("An OpenAI-style").nth(1).unwrap();
        assert!(!key[..key.find("</li>").unwrap()].contains("of theirs"));
        assert!(!text.contains("<script") && !text.contains("<b>of"));
        verdicts(&text);
    }

    /// It never says that an app is in order.
    fn verdicts(text: &str) {
        let words = text[text.find("<body>").unwrap()..].to_lowercase();
        for word in [
            "secure",
            "safe",
            "protected against",
            "no holes found",
            "certified",
            "\u{2014}",
            "\u{2013}",
        ] {
            assert!(!words.contains(word), "{word}");
        }
    }

    #[test]
    fn a_report_without_findings_gives_no_all_clear() {
        let mut ledger = Ledger::default();
        let text = html(&ledger);
        assert!(text.contains("Nothing was checked yet") && text.contains(PROMISE));
        verdicts(&text);
        ledger.record(
            "sweep",
            &Outcome {
                looked_at: "2 text files".into(),
                complete: true,
                ..Default::default()
            },
            5,
        );
        let text = html(&ledger);
        assert!(text.contains("in what it looked at") && text.contains(PROMISE));
        assert!(text.contains("The running app. Only its files were read"));
        verdicts(&text);
        // An unfinished check says so where the customer reads first.
        ledger.record("app http://127.0.0.1:3000", &Outcome::default(), 6);
        assert!(html(&ledger).contains("One of the checks did not finish"));
    }
}
