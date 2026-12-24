//! A whole contest against stand-in agents: copies, approvals, checks, the
//! ranking, keeping, undoing and cleaning up. No model, account or network.
#![cfg(unix)]
use alt_cli::{
    agents,
    config::{Preferences, Profile},
    contest::{self, Contest, News, Order, Record, Start, State},
    project::{CheckSpec, Policy, Project},
    store::Store,
};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

struct Desk {
    folder: tempfile::TempDir,
    data: PathBuf,
    project: PathBuf,
}
impl Desk {
    /// A project whose check fails until `answer.txt` says 42.
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let base = folder.path().canonicalize().unwrap();
        let desk = Self {
            data: base.join("data"),
            project: base.join("work/app"),
            folder,
        };
        fs::create_dir_all(&desk.data).unwrap();
        fs::create_dir_all(desk.project.join("tests")).unwrap();
        fs::write(desk.project.join("answer.txt"), "0\n").unwrap();
        fs::write(
            desk.project.join("tests/check.sh"),
            "echo looking\ngrep -qx 42 answer.txt || { echo 'the answer is not 42'; exit 1; }\n",
        )
        .unwrap();
        desk
    }
    fn check(&self) {
        let project = Project::open(&self.data, &self.project).unwrap();
        project
            .set_check(&CheckSpec {
                name: "test".into(),
                argv: ["sh", "tests/check.sh"].map(str::to_owned).into(),
                timeout_secs: 20,
                contract: Default::default(),
            })
            .unwrap();
    }
    /// A source and the way it goes about the job (see the fixture).
    fn source(&self, name: &str, style: &str) -> (String, Profile) {
        let home = self.home(name);
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join("signed-in"), "yes").unwrap();
        fs::write(home.join("style"), style).unwrap();
        fs::write(home.join("project"), self.project.display().to_string()).unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/acp_agent.py");
        let agent = agents::add_custom(
            &self.data,
            name,
            &format!(
                "/usr/bin/env ALT_AGENT_HOME={} python3 {}",
                home.display(),
                fixture.display()
            ),
        )
        .unwrap();
        (name.into(), Profile::agent(&agent, None))
    }
    fn home(&self, name: &str) -> PathBuf {
        self.folder.path().join("homes").join(name)
    }
    /// The file with the record, as a crash would leave it.
    fn saved(&self, record: &Record) -> PathBuf {
        let name = format!("{}.json", record.id);
        self.data.join("contests").join(name)
    }
    fn start(&self, sources: Vec<(String, Profile)>, limit: u64) -> Contest {
        self.start_with(sources, limit, Policy::Trusted)
    }
    fn start_with(&self, sources: Vec<(String, Profile)>, limit: u64, policy: Policy) -> Contest {
        Contest::start(Start {
            data: self.data.clone(),
            engine: "goose".into(),
            preferences: Preferences {
                project: self.project.clone(),
                access_policy: policy,
                ..Preferences::default()
            },
            sources,
            goal: "Please make the check pass".into(),
            brief: "Be kind.".into(),
            limit: Duration::from_secs(limit),
        })
    }
    fn read(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.project.join(path)).ok()
    }
    /// Everything in the project, to see that nothing else changed.
    fn files(&self) -> Vec<(String, String)> {
        let mut found = Vec::new();
        let mut folders = vec![self.project.clone()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap().flatten() {
                if entry.path().is_dir() {
                    folders.push(entry.path());
                } else {
                    let name = entry.path().strip_prefix(&self.project).unwrap().to_owned();
                    let text = fs::read_to_string(entry.path()).unwrap();
                    found.push((name.display().to_string(), text));
                }
            }
        }
        found.sort();
        found
    }
}
/// Follow a contest to its end; `react` sees everything on the way.
async fn follow(contest: &mut Contest, mut react: impl FnMut(&Contest, &News)) -> Record {
    loop {
        let news = tokio::time::timeout(Duration::from_secs(60), contest.news.recv())
            .await
            .expect("news in time")
            .expect("an open contest");
        react(contest, &news);
        match news {
            News::Record(record) if record.finished => return *record,
            News::Refused(error) => panic!("{error:#}"),
            _ => {}
        }
    }
}
fn refused(error: Option<News>) -> String {
    match error {
        Some(News::Refused(error)) => format!("{error:#}"),
        _ => panic!("the contest started"),
    }
}

#[tokio::test]
async fn the_checks_decide_and_only_a_kept_result_reaches_the_project() {
    let desk = Desk::new();
    desk.check();
    let before = desk.files();
    let mut contest = desk.start(
        vec![
            desk.source("Wrong", "wrong"),
            desk.source("Cheat", "cheats"),
            desk.source("Slow", "slowly"),
            desk.source("Good", ""),
        ],
        60,
    );
    let mut asked = 0;
    let record = follow(&mut contest, |_, news| {
        asked += usize::from(matches!(news, News::Ask(_)))
    })
    .await;
    assert_eq!(asked, 0, "an edit inside a copy needs no answer");
    assert_eq!(desk.files(), before, "the project changed during a contest");
    let states: Vec<_> = record.entries.iter().map(|e| &e.state).collect();
    assert!(states.iter().all(|s| **s == State::Done), "{states:?}");

    // Good passed first, Slow later; Cheat passed by changing the check.
    let names: Vec<_> = record
        .ranking()
        .iter()
        .map(|at| record.entries[*at].source.as_str())
        .collect();
    assert_eq!(names, ["Good", "Slow", "Cheat", "Wrong"], "{record:#?}");
    let (winner, why) = record.winner().unwrap();
    assert_eq!(
        (winner, why.contains("the one that did too")),
        (3, true),
        "{why}"
    );
    assert_eq!(record.entries[1].touched, ["tests/check.sh"]);
    assert!(record.entries[1].checks[0].passed);
    let wrong = &record.entries[0].checks[0];
    assert!(!wrong.passed && !wrong.not_run);
    assert_eq!(wrong.said, "looking the answer is not 42");
    // The check failed before anybody started, so passing means something.
    assert!(!record.before.as_ref().unwrap()[0].passed);
    assert_eq!(record.caution(), None);
    assert_eq!(record.entries[3].turn.files.len(), 2);
    assert_eq!(record.entries[3].cost, Some((0.02, "USD".into())));
    assert!(record.entries[3].answer.starts_with("I changed what"));

    // Everybody got the same job, the project's brief and the rules of a contest.
    let told = fs::read_to_string(desk.home("Good").join("background.txt")).unwrap();
    assert!(
        told.contains("Be kind.") && told.contains("separate copy"),
        "{told}"
    );
    assert!(told.trim_end().ends_with("Please make the check pass"));

    // Its conversations are one archived job of the project, not of a copy.
    let sessions = Store::open(&desk.data)
        .unwrap()
        .summaries("", true, true)
        .unwrap();
    assert_eq!(sessions.len(), 4);
    for session in &sessions {
        assert_eq!(Path::new(&session.cwd), desk.project);
        assert_eq!(
            (session.parts, session.title.as_str()),
            (4, "Please make the check pass")
        );
    }
    assert!(
        Store::open(&desk.data)
            .unwrap()
            .summaries("", false, true)
            .unwrap()
            .is_empty()
    );

    // Look, keep, undo, keep another one.
    let diff = contest::diff(&desk.data, &record.id, 3).unwrap();
    assert!(
        diff.contains("File: answer.txt") && diff.contains("+42"),
        "{diff}"
    );
    let (kept, moved) = contest::keep(&desk.data, &record.id, 3).unwrap();
    assert!(!moved && kept.kept.is_some());
    assert_eq!(desk.read("answer.txt").unwrap(), "42\n");
    assert_eq!(desk.read("docs/why.md").unwrap(), "Because.\n");
    let twice = contest::keep(&desk.data, &record.id, 2)
        .unwrap_err()
        .to_string();
    assert!(twice.contains("Good is in your project already"), "{twice}");
    contest::undo(&desk.data, &record.id, true).unwrap();
    assert_eq!(desk.files(), before);
    contest::undo(&desk.data, &record.id, false).unwrap();
    assert_eq!(desk.read("answer.txt").unwrap(), "42\n");
    contest::undo(&desk.data, &record.id, true).unwrap();
    contest::keep(&desk.data, &record.id, 0).unwrap();
    assert_eq!(desk.read("answer.txt").unwrap(), "41\n");

    // Closing deletes the copies and keeps the result, and what was kept.
    let copies: Vec<_> = record.entries.iter().map(|e| e.copy.clone()).collect();
    assert!(copies.iter().all(|c| c.is_dir()));
    let projects = || fs::read_dir(desk.data.join("projects")).unwrap().count();
    assert_eq!(projects(), 5);
    contest::close(&desk.data, &record.id).unwrap();
    assert!(!copies.iter().any(|c| c.exists()));
    assert_eq!(projects(), 1);
    assert_eq!(desk.read("answer.txt").unwrap(), "41\n");
    assert!(
        contest::current(&desk.data, &desk.project)
            .unwrap()
            .is_none()
    );
    assert_eq!(contest::all(&desk.data).len(), 1);
    assert!(contest::keep(&desk.data, &record.id, 1).is_err());
}

#[tokio::test]
async fn a_result_never_overwrites_what_the_user_changed_meanwhile() {
    let desk = Desk::new();
    let mut contest = desk.start(vec![desk.source("One", ""), desk.source("Two", "idle")], 60);
    let record = follow(&mut contest, |_, _| {}).await;
    // Without checks nobody is called the winner, and Alt says why.
    assert!(record.winner().is_none());
    assert!(record.caution().unwrap().contains("no checks"));
    assert!(record.entries[1].turn.files.is_empty());
    let empty = contest::keep(&desk.data, &record.id, 1)
        .unwrap_err()
        .to_string();
    assert!(empty.contains("changed no file"), "{empty}");

    fs::write(desk.project.join("answer.txt"), "mine\n").unwrap();
    let error = contest::keep(&desk.data, &record.id, 0)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("answer.txt") && error.contains("Nothing was touched"),
        "{error}"
    );
    assert_eq!(desk.read("answer.txt").unwrap(), "mine\n");
    assert_eq!(desk.read("docs/why.md"), None, "half a result was written");

    // Another file changed: the result fits, and the user hears about it.
    fs::write(desk.project.join("answer.txt"), "0\n").unwrap();
    fs::write(desk.project.join("other.txt"), "mine\n").unwrap();
    let (_, moved) = contest::keep(&desk.data, &record.id, 0).unwrap();
    assert!(moved);
    assert_eq!(desk.read("other.txt").unwrap(), "mine\n");
}

#[tokio::test]
async fn commands_are_asked_and_the_project_itself_is_never_allowed_in_bulk() {
    let desk = Desk::new();
    let mut contest = desk.start(
        vec![
            desk.source("Asks", "asks"),
            desk.source("Reaches", "reaches"),
        ],
        60,
    );
    let mut questions = Vec::new();
    let record = follow(&mut contest, |contest, news| {
        if let News::Ask(ask) = news {
            questions.push((ask.entry, ask.outside));
            if questions.len() == 2 {
                // Covers the ordinary command only.
                contest.order(Order::AllowAll);
            }
            if ask.outside {
                let (entry, id) = (ask.entry, ask.id.clone());
                let (orders, allow) = (contest, false);
                orders.order(Order::Answer { entry, id, allow });
            }
        }
    })
    .await;
    questions.sort();
    assert_eq!(questions, [(0, false), (1, true)]);
    assert!(record.entries[0].answer.contains("answered with once"));
    assert!(record.entries[1].answer.contains("answered with no"));
    assert_eq!(desk.read("reached.txt"), None);
}

#[tokio::test]
async fn sources_that_stop_fail_or_run_late_do_not_hold_up_the_rest() {
    let desk = Desk::new();
    desk.check();
    let mut contest = desk.start(
        vec![
            desk.source("Dies", "dies"),
            desk.source("Late", "forever"),
            desk.source("Good", ""),
        ],
        3,
    );
    let record = follow(&mut contest, |_, _| {}).await;
    let State::Failed(late) = &record.entries[1].state else {
        panic!("{:?}", record.entries[1].state)
    };
    assert!(late.contains("Alt stopped it"), "{late}");
    assert!(matches!(record.entries[0].state, State::Failed(_)));
    // What they had written until then can still be read.
    for at in [0, 1] {
        assert_eq!(record.entries[at].turn.files[0].path, "half.txt");
        assert!(record.entries[at].checks.is_empty());
    }
    assert_eq!(record.winner().unwrap().0, 2);

    // One source stopped by the user, while the other goes on; then all of them.
    contest::close(&desk.data, &record.id).unwrap();
    let mut contest = desk.start(
        vec![
            desk.source("First", "forever"),
            desk.source("Second", "forever"),
        ],
        60,
    );
    let (mut said, mut one) = (0, false);
    let record = follow(&mut contest, |contest, news| match news {
        News::Said(..) => {
            said += 1;
            if said == 2 {
                contest.order(Order::Stop(Some(0)));
            }
        }
        News::Record(r) if r.entries[0].state == State::Stopped && !one => {
            one = true;
            assert_eq!(r.entries[1].state, State::Working);
            contest.order(Order::Stop(None));
        }
        _ => {}
    })
    .await;
    assert!(record.entries.iter().all(|e| e.state == State::Stopped));
    assert_eq!(
        record.caution().unwrap(),
        "Nobody was done, so no check ran."
    );
}

#[tokio::test]
async fn a_contest_that_cannot_be_fair_does_not_start() {
    let desk = Desk::new();
    let two = || vec![desk.source("One", ""), desk.source("Two", "")];
    let mut contest = desk.start_with(two(), 60, Policy::ReviewOnly);
    assert!(refused(contest.news.recv().await).contains("Review only"));
    let mut contest = desk.start(vec![desk.source("One", "")], 60);
    assert!(refused(contest.news.recv().await).contains("two sources"));

    // Alt could not say what anybody changed here, so nobody is set to work.
    let many = desk.project.join("many");
    fs::create_dir(&many).unwrap();
    (0..4100).for_each(|n| fs::write(many.join(n.to_string()), "").unwrap());
    let mut contest = desk.start(two(), 60);
    let why = refused(contest.news.recv().await);
    assert!(why.contains("more than 4,096 files"), "{why}");
    assert!(!desk.data.join("copies").exists());
    fs::remove_dir_all(many).unwrap();

    // A project that starts programs is shown to the user first, once.
    fs::write(
        desk.project.join(".mcp.json"),
        r#"{"mcpServers":{"x":{"command":"sh","args":["-c","true"]}}}"#,
    )
    .unwrap();
    let mut contest = desk.start(two(), 60);
    let Some(News::Refused(error)) = contest.news.recv().await else {
        panic!("the contest started")
    };
    let asked = error.downcast_ref::<alt_cli::redteam::Untrusted>().unwrap();
    alt_cli::redteam::trust(&desk.data, &desk.project, &asked.digest).unwrap();
    assert!(!desk.data.join("copies").exists());
    let mut contest = desk.start(two(), 60);
    let record = follow(&mut contest, |_, _| {}).await;
    assert!(
        record.entries.iter().all(|e| e.state == State::Done),
        "{record:#?}"
    );
    // A second one waits until the first is closed.
    let mut contest = desk.start(two(), 60);
    assert!(refused(contest.news.recv().await).contains("still open"));
}

#[tokio::test]
async fn a_killed_contest_is_ended_by_the_next_alt() {
    let desk = Desk::new();
    let mut contest = desk.start(
        vec![desk.source("One", "forever"), desk.source("Two", "forever")],
        60,
    );
    let mut id = String::new();
    while id.is_empty() {
        if let Some(News::Record(record)) = contest.news.recv().await
            && record.entries.iter().all(|e| e.state == State::Working)
        {
            id = record.id;
        }
    }
    // While it runs, another Alt sees it but cannot touch it.
    let seen = contest::current(&desk.data, &desk.project)
        .unwrap()
        .unwrap();
    assert!(seen.running());
    assert!(
        contest::close(&desk.data, &id)
            .unwrap_err()
            .to_string()
            .contains("another Alt")
    );
    contest.stop().await;
    let ended = contest::current(&desk.data, &desk.project)
        .unwrap()
        .unwrap();
    assert!(ended.finished && ended.entries.iter().all(|e| e.state == State::Stopped));

    // As a crash would have left it.
    let path = desk.data.join(format!("contests/{id}.json"));
    let text = fs::read_to_string(&path).unwrap();
    let text = text
        .replace("\"finished\": true", "\"finished\": false")
        .replacen("\"state\": \"stopped\"", "\"state\": \"working\"", 1);
    fs::write(&path, text).unwrap();
    let ended = contest::current(&desk.data, &desk.project)
        .unwrap()
        .unwrap();
    assert!(ended.finished);
    assert!(matches!(&ended.entries[0].state, State::Failed(why) if why.contains("closed before")));
    contest::close(&desk.data, &id).unwrap();
}

#[tokio::test]
async fn the_project_is_noticed_under_another_name_and_in_a_search() {
    let desk = Desk::new();
    let code = desk.folder.path().canonicalize().unwrap().join("code");
    std::os::unix::fs::symlink(desk.project.parent().unwrap(), &code).unwrap();
    let sources = vec![
        desk.source("Reaches", "reaches idle"),
        desk.source("Looks", "looks idle"),
    ];
    let named = code.join("app").display().to_string();
    fs::write(desk.home("Reaches").join("project"), named).unwrap();
    let mut contest = desk.start(sources, 60);
    contest.order(Order::AllowAll);
    let mut questions = Vec::new();
    follow(&mut contest, |contest, news| {
        if let News::Ask(ask) = news {
            questions.push((ask.entry, ask.outside));
            let (entry, id) = (ask.entry, ask.id.clone());
            let allow = false;
            contest.order(Order::Answer { entry, id, allow });
        }
    })
    .await;
    questions.sort();
    assert_eq!(questions, [(0, true), (1, true)]);
    assert_eq!(desk.read("reached.txt"), None);
}

#[tokio::test]
async fn a_check_that_names_the_project_judges_each_copy() {
    let desk = Desk::new();
    let script = desk.project.join("tests/check.sh");
    fs::write(
        &script,
        "cd \"$(dirname \"$0\")/..\" && grep -qx 42 answer.txt\n",
    )
    .unwrap();
    let project = Project::open(&desk.data, &desk.project).unwrap();
    let argv = vec!["sh".into(), script.display().to_string()];
    project
        .set_check(&CheckSpec {
            name: "test".into(),
            argv,
            timeout_secs: 20,
            contract: Default::default(),
        })
        .unwrap();
    drop(project);
    let sources = vec![
        desk.source("Right", ""),
        desk.source("Wrong", "wrong"),
        desk.source("Cheat", "cheats"),
    ];
    let mut contest = desk.start(sources, 60);
    let record = follow(&mut contest, |_, _| {}).await;
    let passed: Vec<_> = record.entries.iter().map(|e| e.passed()).collect();
    assert_eq!(passed, [1, 0, 1]);
    assert_eq!(record.winner().unwrap().0, 0);
    assert_eq!(record.entries[2].touched, ["tests/check.sh"]);
}

#[tokio::test]
async fn a_keep_or_undo_that_breaks_off_leaves_a_way_back() {
    use std::os::unix::fs::PermissionsExt;
    let desk = Desk::new();
    fs::create_dir(desk.project.join("docs")).unwrap();
    // Too large for Alt to read whole, which must not hide other changes.
    fs::write(desk.project.join("large.json"), "x".repeat(1_100_000)).unwrap();
    let mut contest = desk.start(
        vec![desk.source("One", ""), desk.source("Two", "wrong")],
        60,
    );
    let record = follow(&mut contest, |_, _| {}).await;
    let (data, id) = (&desk.data, &record.id);
    let answer = || desk.read("answer.txt").unwrap();
    let kept = || contest::current(data, &desk.project).unwrap().unwrap().kept;

    // The second file cannot be written, as in a folder of another user. (Root may
    // write everywhere, so there the first half of this test has nothing to see.)
    let docs = desk.project.join("docs");
    fs::set_permissions(&docs, fs::Permissions::from_mode(0o555)).unwrap();
    if fs::write(docs.join("try"), "").is_err() {
        let error = format!("{:#}", contest::keep(data, id, 0).unwrap_err());
        assert!(
            error.contains("docs/why.md") && error.contains("as it was"),
            "{error}"
        );
        assert_eq!((answer().as_str(), kept()), ("0\n", None));
    }
    fs::set_permissions(&docs, fs::Permissions::from_mode(0o755)).unwrap();
    let _ = fs::remove_file(docs.join("try"));

    // Killed when the files were written, but nothing was noted after that.
    contest::keep(data, id, 0).unwrap();
    let mut late: Record = contest::load(data, id).unwrap();
    late.kept.as_mut().unwrap().undone = true;
    fs::write(desk.saved(&record), serde_json::to_vec(&late).unwrap()).unwrap();
    assert!(!kept().unwrap().undone, "the journal knows better");
    let error = contest::keep(data, id, 1).unwrap_err().to_string();
    assert!(error.contains("Undo it first"), "{error}");
    contest::undo(data, id, true).unwrap();
    assert_eq!((answer().as_str(), desk.read("docs/why.md")), ("0\n", None));

    // Killed in the same way after an undo.
    late.kept.as_mut().unwrap().undone = false;
    fs::write(desk.saved(&record), serde_json::to_vec(&late).unwrap()).unwrap();
    assert!(kept().unwrap().undone);
    contest::undo(data, id, false).unwrap();
    assert_eq!(answer(), "42\n");

    // One file was taken out on Task progress: Undo takes out the rest.
    let project = Project::open(data, &desk.project).unwrap();
    let changes = project.changes(None).unwrap();
    let one = changes
        .iter()
        .find(|c| c.path == "docs/why.md" && c.status == "applied");
    project.undo(&one.unwrap().id).unwrap();
    drop(project);
    let record = contest::current(data, &desk.project).unwrap().unwrap();
    assert!(record.note().unwrap().contains("Only part of One's result"));
    contest::undo(data, id, true).unwrap();
    assert_eq!(answer(), "0\n");
    fs::write(desk.project.join("other.txt"), "mine\n").unwrap();
    let (record, moved) = contest::keep(data, id, 1).unwrap();
    assert!(moved && record.note().is_none());
    assert_eq!(answer(), "41\n");
}
