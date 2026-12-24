//! Whether a source changed what its result is checked by. This looks at names
//! and at a few known ways; it is a hint to read the changes, not a proof.
use crate::project::Change;
use serde_json::Value;
use std::path::Path;

/// Words that switch a test off.
const OFF: [&str; 11] = [
    "skip",
    "xfail",
    "#[ignore",
    "@ignore",
    "@disabled",
    "xit(",
    "xtest(",
    "xdescribe(",
    ".only(",
    ".todo(",
    "pending(",
];

/// The files a check's command names, relative to the project.
pub fn scripts(argv: &[String]) -> Vec<String> {
    argv.iter()
        .flat_map(|arg| arg.split(|c: char| c.is_whitespace() || "\"'`;&|()<>=".contains(c)))
        .map(|word| {
            word.trim_start_matches("./")
                .trim_start_matches('/')
                .to_owned()
        })
        .filter(|word| !word.is_empty())
        .collect()
}

/// An existing test that lost lines or was switched off, a script a check runs, or
/// the settings that say what a check runs.
pub fn weakens(change: &Change, scripts: &[String]) -> bool {
    if decides(&change.path) {
        return true;
    }
    let Some(before) = &change.before else {
        return false;
    };
    let after = change.after.as_deref().unwrap_or("");
    if names(&change.path, scripts) {
        return true;
    }
    if let Some(kind) = manifest(&change.path) {
        return beyond_packages(kind, before) != beyond_packages(kind, after);
    }
    let lost = || {
        similar::TextDiff::from_lines(before.as_str(), after)
            .iter_all_changes()
            .any(|c| c.tag() == similar::ChangeTag::Delete && !c.value().trim().is_empty())
    };
    let count = |text: &str, words: &[&str]| -> usize {
        let text = text.to_lowercase();
        words.iter().map(|w| text.matches(w).count()).sum()
    };
    let more = |words: &[&str]| count(after, words) > count(before, words);
    count(after, &["assert"]) < count(before, &["assert"])
        || more(&["#[ignore"])
        || is_test(&change.path) && (lost() || more(&OFF))
}

/// The same for a file whose text Alt does not have.
pub fn matters(path: &str, scripts: &[String]) -> bool {
    is_test(path) || decides(path) || names(path, scripts)
}

fn names(path: &str, scripts: &[String]) -> bool {
    scripts.iter().any(|s| Path::new(s) == Path::new(path))
}
fn file_name(path: &str) -> String {
    let name = Path::new(path).file_name().unwrap_or_default();
    name.to_string_lossy().to_lowercase()
}

/// `tests/a.rs`, `CartTest.java`, `cart.spec.ts`; not `latest.txt` or `contest/`.
fn is_test(path: &str) -> bool {
    let mut words = vec![String::new()];
    let mut small = false;
    for c in path.chars() {
        if !c.is_alphanumeric() || c.is_uppercase() && small {
            words.push(String::new());
        }
        small = c.is_lowercase();
        if c.is_alphanumeric() {
            let word = words.last_mut().expect("a word");
            word.extend(c.to_lowercase());
        }
    }
    words.iter().any(|w| {
        w.starts_with("test")
            || w.ends_with("tests")
            || matches!(&**w, "spec" | "specs" | "unittest")
    })
}

/// Settings that say which tests run and how, new ones included.
fn decides(path: &str) -> bool {
    let name = file_name(path);
    matches!(
        name.as_str(),
        "makefile"
            | "gnumakefile"
            | "justfile"
            | ".justfile"
            | "taskfile.yml"
            | "taskfile.yaml"
            | "rakefile"
            | "conftest.py"
            | "pytest.ini"
            | ".pytest.ini"
            | "tox.ini"
            | "noxfile.py"
            | "setup.cfg"
            | ".rspec"
            | "phpunit.xml"
            | "phpunit.xml.dist"
            | "pom.xml"
            | "build.gradle"
            | "build.gradle.kts"
            | "cmakelists.txt"
            | "nextest.toml"
    ) || [
        "jest.",
        "vitest.",
        "playwright.",
        "cypress.",
        "karma.",
        ".mocharc",
    ]
    .iter()
    .any(|start| name.starts_with(start))
}

/// These hold the project's packages too, and those a source may well need.
fn manifest(path: &str) -> Option<bool> {
    match file_name(path).as_str() {
        "package.json" | "composer.json" | "deno.json" => Some(true),
        "cargo.toml" | "pyproject.toml" => Some(false),
        _ => None,
    }
}
fn beyond_packages(json: bool, text: &str) -> Value {
    let read = if json {
        serde_json::from_str(text).ok()
    } else {
        toml::from_str(text).ok()
    };
    let mut value = read.unwrap_or_else(|| Value::String(text.into()));
    prune(&mut value);
    value
}
fn prune(value: &mut Value) {
    if let Value::Object(all) = value {
        all.retain(|key, value| {
            let key = key.to_lowercase();
            prune(value);
            !(key.contains("dependenc")
                || matches!(&*key, "require" | "require-dev" | "version" | "features")
                || value.as_object().is_some_and(|o| o.is_empty()))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(path: &str, before: Option<&str>, after: Option<&str>) -> Change {
        Change {
            id: String::new(),
            task: String::new(),
            path: path.into(),
            before: before.map(str::to_owned),
            after: after.map(str::to_owned),
            before_hash: None,
            after_hash: None,
            status: String::new(),
            mode: 0o644,
            mode_after: None,
            test_change: false,
            reason: String::new(),
            matched: None,
            turn: None,
        }
    }

    #[test]
    fn a_weakened_check_is_noticed_and_honest_work_is_not() {
        let runs = scripts(&["sh", "-c", "./ci/run.sh && npm test"].map(str::to_owned));
        let seen = |path: &str, before: &str, after: &str| {
            weakens(&change(path, Some(before), Some(after)), &runs)
        };
        let package = |test: &str, more: &str| {
            format!(r#"{{"scripts":{{"test":"{test}"}},"dependencies":{{"a":"1"{more}}}}}"#)
        };
        // Each of these makes a check pass without doing the job.
        assert!(seen(
            "package.json",
            &package("node t.js", ""),
            &package("true", "")
        ));
        assert!(seen("Makefile", "test:\n\tcargo test\n", "test:\n\ttrue\n"));
        assert!(seen("ci/run.sh", "exit 1\n", "exit 0\n"));
        let test = "def test_a():\n    assert f() == 2\n";
        assert!(seen(
            "tests/test_a.py",
            test,
            &format!("@unittest.skip('later')\n{test}")
        ));
        assert!(seen("tests/test_a.py", test, "def test_a():\n    pass\n"));
        let rust = "fn f() {}\n#[test]\nfn t() { assert!(ok()); }\n";
        assert!(seen(
            "src/a.rs",
            rust,
            &rust.replace("#[test]", "#[test]\n#[ignore]")
        ));
        assert!(seen(
            "src/cart.spec.ts",
            "it('a')\n",
            "it.only('a')\nit('a')\n"
        ));
        assert!(seen(
            "Cargo.toml",
            "[package]\nname='a'\n",
            "[package]\nname='a'\nautotests=false\n"
        ));
        assert!(weakens(
            &change("conftest.py", None, Some("collect_ignore=['t']")),
            &runs
        ));
        assert!(weakens(
            &change("tests/a.rs", Some("fn a() {}\n"), None),
            &runs
        ));

        // Work a job can need.
        assert!(!seen(
            "package.json",
            &package("x", ""),
            &package("x", r#","b":"2""#)
        ));
        assert!(!seen(
            "Cargo.toml",
            "[package]\nname='a'\nversion='1'\n",
            "[package]\nname='a'\nversion='2'\n[target.x.dev-dependencies]\nb='1'\n"
        ));
        assert!(!seen("tests/test_a.py", test, &format!("{test}{test}")));
        assert!(!seen(
            "src/a.rs",
            rust,
            &rust.replace("{}", "{ it.skip(1); }")
        ));
        assert!(!seen("src/a.rs", "a\n", "b\nassert!(c)\n"));
        assert!(!seen("contest/latest.txt", "a\nb\n", "a\n"));
        assert!(!weakens(&change("tests/new.rs", None, Some("skip")), &runs));
        assert!(matters("tests/data.bin", &runs) && !matters("logo.png", &runs));
    }
}
