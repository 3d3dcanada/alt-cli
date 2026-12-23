//! Vendor agents over ACP, against a fixture that behaves like the real ones.
#![cfg(unix)]
use alt_cli::{
    agents::{self, ControlKind, SignInNeeded},
    config::{Preferences, Profile},
    engine::Event,
    project::Policy,
    store::Store,
    workspace::{Command, Handoff, Options, Update, Workspace},
};
use serde_json::Value;
use std::{path::Path, time::Duration};

struct Desk {
    root: tempfile::TempDir,
    project: tempfile::TempDir,
    home: tempfile::TempDir,
    profile: Profile,
}
impl Desk {
    fn new(signed_in: bool) -> Self {
        let root = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        std::fs::write(project.path().join("note.txt"), "hello\n").unwrap();
        if signed_in {
            std::fs::write(home.path().join("signed-in"), "yes").unwrap();
        }
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/acp_agent.py");
        // `env` keeps the test parallel: no process-wide variables.
        let agent = agents::add_custom(
            root.path(),
            "fixture",
            &format!(
                "/usr/bin/env ALT_AGENT_HOME={} python3 {}",
                home.path().display(),
                fixture.display()
            ),
        )
        .unwrap();
        Self {
            profile: Profile::agent(&agent, None),
            root,
            project,
            home,
        }
    }
    fn options(&self, policy: Policy) -> Options {
        Options {
            root: self.root.path().into(),
            requested_engine: "goose".into(),
            preferences: Preferences {
                project: self.project.path().into(),
                access_policy: policy,
                ..Preferences::default()
            },
            profile_name: "Fixture".into(),
            profile: self.profile.clone(),
            resume: None,
            sign_in: None,
            handoff: None,
            part: None,
            journal: true,
            turn: None,
        }
    }
    fn trace(&self) -> Vec<Value> {
        std::fs::read_to_string(self.home.path().join("trace.jsonl"))
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }
}
async fn next(workspace: &mut Workspace) -> Update {
    tokio::time::timeout(Duration::from_secs(30), workspace.updates.recv())
        .await
        .expect("an update in time")
        .expect("an open workspace")
}
/// Run one turn; `decide` answers permission requests.
async fn turn(
    workspace: &mut Workspace,
    text: &str,
    decide: impl Fn(&Value) -> Option<(String, bool)>,
) -> (String, Value) {
    workspace
        .send(Command::Prompt {
            written: String::new(),
            text: text.into(),
            brief: String::new(),
        })
        .unwrap();
    let mut said = String::new();
    loop {
        match next(workspace).await {
            Update::Event(Event::Update(params)) => {
                if params["update"]["sessionUpdate"] == "agent_message_chunk" {
                    said.push_str(params["update"]["content"]["text"].as_str().unwrap());
                }
            }
            Update::Event(Event::Permission { id, params }) => {
                let command = match decide(&params) {
                    Some((option, allow)) => Command::PermissionOption { id, option, allow },
                    None => Command::Permission {
                        id,
                        params,
                        allow: true,
                    },
                };
                workspace.send(command).unwrap();
            }
            Update::Done(value) => return (said, value),
            Update::Error(error) => panic!("{error}"),
            _ => {}
        }
    }
}
async fn ready(workspace: &mut Workspace) -> alt_cli::store::Session {
    loop {
        match next(workspace).await {
            Update::Ready(session) => return *session,
            Update::Error(error) => panic!("{error}"),
            _ => {}
        }
    }
}

#[tokio::test]
async fn a_signed_out_agent_offers_its_own_sign_in_and_nothing_is_sent() {
    let desk = Desk::new(false);
    let error = agents::open(
        desk.root.path(),
        desk.project.path(),
        &desk.profile,
        Policy::Guided,
        None,
        None,
    )
    .await
    .err()
    .unwrap();
    let needed = error.downcast_ref::<SignInNeeded>().unwrap();
    assert_eq!(needed.methods[0].name, "Log in with Fixture");
    assert!(needed.methods[0].terminal.is_some());
    assert!(!needed.reason.contains('{'), "{}", needed.reason);
    let mut workspace = Workspace::start(desk.options(Policy::Guided));
    loop {
        match next(&mut workspace).await {
            Update::SignIn(_) => break,
            Update::Progress(_) => {}
            other => panic!("{other:?}"),
        }
    }
    assert!(desk.trace().iter().all(|m| m["method"] != "session/prompt"));
}

#[tokio::test]
async fn guided_access_makes_the_agent_ask_and_edits_wait_for_approval() {
    let desk = Desk::new(true);
    let mut workspace = Workspace::start(desk.options(Policy::Guided));
    let session = ready(&mut workspace).await;
    let Update::Controls(controls) = next(&mut workspace).await else {
        panic!("controls follow ready")
    };
    let mode = controls
        .iter()
        .find(|c| c.kind == ControlKind::Mode)
        .unwrap();
    // The agent started in its own "auto" mode; Guided moved it to asking.
    assert_eq!(mode.current, "default");
    let note = desk.project.path().join("note.txt");
    let (said, _) = turn(&mut workspace, "edit it", |_| Some(("no".into(), false))).await;
    assert!(said.contains("Permission: no"), "{said}");
    assert_eq!(std::fs::read_to_string(&note).unwrap(), "hello\n");
    let (said, _) = turn(&mut workspace, "edit it", |_| None).await;
    // A plain approval is for this once, never the agent's "always".
    assert!(said.contains("Permission: once"), "{said}");
    assert_eq!(std::fs::read_to_string(&note).unwrap(), "hello there\n");
    // Only the user's words are sent: no operator prompt or hidden memory.
    let prompts: Vec<Value> = desk
        .trace()
        .into_iter()
        .filter(|m| m["method"] == "session/prompt")
        .collect();
    assert_eq!(
        prompts[0]["params"]["prompt"],
        serde_json::json!([{"type":"text","text":"edit it"}])
    );
    workspace.stop().await;
    let events = Store::open(desk.root.path())
        .unwrap()
        .recent_history(&session.id)
        .unwrap();
    assert!(
        events
            .iter()
            .any(|e| e["type"] == "permission_decision" && e["allow"] == false)
    );
}

#[tokio::test]
async fn review_only_refuses_changes_even_if_the_agent_asks() {
    let desk = Desk::new(true);
    let mut workspace = Workspace::start(desk.options(Policy::ReviewOnly));
    ready(&mut workspace).await;
    let (said, _) = turn(&mut workspace, "edit it", |_| {
        panic!("a refused request must not reach the user")
    })
    .await;
    assert!(said.contains("Permission: no"), "{said}");
    assert!(
        desk.trace()
            .iter()
            .any(|m| m["method"] == "session/set_mode" && m["params"]["modeId"] == "plan")
    );
}

#[tokio::test]
async fn switches_apply_live_and_a_stop_ends_the_turn() {
    let desk = Desk::new(true);
    let mut workspace = Workspace::start(desk.options(Policy::Guided));
    ready(&mut workspace).await;
    workspace
        .send(Command::Control {
            id: "model".into(),
            value: "small".into(),
        })
        .unwrap();
    let (said, _) = turn(&mut workspace, "hi", |_| None).await;
    assert!(said.contains("Answer from small"), "{said}");
    workspace
        .send(Command::Prompt {
            written: String::new(),
            text: "slow please".into(),
            brief: String::new(),
        })
        .unwrap();
    loop {
        if let Update::Event(Event::Update(p)) = next(&mut workspace).await
            && p["update"]["sessionUpdate"] == "agent_message_chunk"
        {
            break;
        }
    }
    workspace.send(Command::Cancel).unwrap();
    loop {
        if let Update::Done(value) = next(&mut workspace).await {
            assert_eq!(value["stopReason"], "cancelled");
            break;
        }
    }
}

#[tokio::test]
async fn a_conversation_moves_between_sources_and_survives_a_forgetful_agent() {
    let desk = Desk::new(true);
    let mut options = desk.options(Policy::Guided);
    options.handoff = Some(Handoff {
        from: "Other".into(),
        messages: vec![
            ("User".into(), "What is Cedar?".into()),
            ("Assistant".into(), "A fixture.".into()),
        ],
    });
    let mut workspace = Workspace::start(options);
    let session = ready(&mut workspace).await;
    let (said, _) = turn(&mut workspace, "and now?", |_| None).await;
    assert!(said.contains("carried a transcript"), "{said}");
    // It is sent once; the agent remembers after that.
    let (said, _) = turn(&mut workspace, "again", |_| None).await;
    assert!(said.contains("came alone"), "{said}");
    workspace.stop().await;

    let resume = |s: &alt_cli::store::Session| {
        let mut options = desk.options(Policy::Guided);
        options.resume = Some(s.clone());
        options
    };
    let mut workspace = Workspace::start(resume(&session));
    assert_eq!(ready(&mut workspace).await.engine_id, session.engine_id);
    let (said, _) = turn(&mut workspace, "hi", |_| None).await;
    // The agent restored its own model; Alt did not override it.
    assert!(
        said.contains("Answer from small") && said.contains("came alone"),
        "{said}"
    );
    workspace.stop().await;

    std::fs::write(desk.home.path().join("forget-sessions"), "").unwrap();
    let mut workspace = Workspace::start(resume(&session));
    let reopened = ready(&mut workspace).await;
    assert_eq!(reopened.id, session.id);
    assert_ne!(reopened.engine_id, session.engine_id);
    let (said, _) = turn(&mut workspace, "hi", |_| None).await;
    assert!(said.contains("carried a transcript"), "{said}");
    workspace.stop().await;
    let prompt = desk
        .trace()
        .into_iter()
        .rfind(|m| m["method"] == "session/prompt")
        .unwrap();
    let text = prompt["params"]["prompt"][0]["text"].as_str().unwrap();
    assert!(
        text.contains("What is Cedar?") && text.contains("and now?"),
        "{text}"
    );
}

#[tokio::test]
async fn an_expired_sign_in_mid_conversation_asks_again() {
    let desk = Desk::new(true);
    let mut workspace = Workspace::start(desk.options(Policy::Guided));
    ready(&mut workspace).await;
    workspace
        .send(Command::Prompt {
            written: String::new(),
            text: "expired".into(),
            brief: String::new(),
        })
        .unwrap();
    loop {
        match next(&mut workspace).await {
            Update::SignIn(needed) => {
                assert_eq!(needed.methods.len(), 1);
                break;
            }
            Update::Error(error) => panic!("{error}"),
            _ => {}
        }
    }
}

#[tokio::test]
async fn an_agents_own_edits_can_be_reviewed_and_undone() {
    let desk = Desk::new(true);
    let mut workspace = Workspace::start(desk.options(Policy::Trusted));
    let session = ready(&mut workspace).await;
    workspace
        .send(Command::Prompt {
            written: String::new(),
            text: "edit the note".into(),
            brief: String::new(),
        })
        .unwrap();
    let turn = loop {
        match next(&mut workspace).await {
            Update::Event(Event::Permission { id, params }) => workspace
                .send(Command::Permission {
                    id,
                    params,
                    allow: true,
                })
                .unwrap(),
            Update::Changes(turn) => break turn,
            Update::Done(_) => panic!("the change must be shown before the turn ends"),
            Update::Error(error) => panic!("{error}"),
            _ => {}
        }
    };
    assert_eq!(turn.files.len(), 1);
    assert_eq!(turn.files[0].path, "note.txt");
    assert!(!turn.against_review);
    let note = desk.project.path().join("note.txt");
    assert_eq!(std::fs::read_to_string(&note).unwrap(), "hello there\n");
    let project = alt_cli::project::Project::open(desk.root.path(), desk.project.path()).unwrap();
    project.undo_turn(&turn.id).unwrap();
    assert_eq!(std::fs::read_to_string(&note).unwrap(), "hello\n");
    let saved = Store::open(desk.root.path())
        .unwrap()
        .history(&session.id)
        .unwrap();
    assert!(saved.iter().any(|e| e["type"] == "changes"));
}

#[tokio::test]
async fn leaving_mid_turn_still_records_what_the_agent_changed() {
    let desk = Desk::new(true);
    let mut workspace = Workspace::start(desk.options(Policy::Trusted));
    let session = ready(&mut workspace).await;
    workspace
        .send(Command::Prompt {
            written: String::new(),
            text: "edit the note, then slow".into(),
            brief: String::new(),
        })
        .unwrap();
    // The agent writes without telling Alt, as an agent on Full access may.
    loop {
        if let Update::Event(Event::Update(p)) = next(&mut workspace).await
            && p["update"]["sessionUpdate"] == "agent_message_chunk"
        {
            break;
        }
    }
    let note = desk.project.path().join("note.txt");
    std::fs::write(&note, "changed behind the screen\n").unwrap();
    drop(workspace);
    alt_cli::workspace::settle_retired().await;
    let saved = Store::open(desk.root.path())
        .unwrap()
        .history(&session.id)
        .unwrap();
    let turn = saved
        .iter()
        .find(|e| e["type"] == "changes")
        .expect("the turn's changes are kept");
    let project = alt_cli::project::Project::open(desk.root.path(), desk.project.path()).unwrap();
    project
        .undo_turn(turn["data"]["id"].as_str().unwrap())
        .unwrap();
    assert_eq!(std::fs::read_to_string(&note).unwrap(), "hello\n");
}

#[tokio::test]
async fn a_transcript_goes_along_until_a_source_has_answered_it() {
    let desk = Desk::new(true);
    let mut options = desk.options(Policy::Guided);
    options.handoff = Some(Handoff {
        from: "Other".into(),
        messages: vec![("User".into(), "What is Cedar?".into())],
    });
    let mut workspace = Workspace::start(options);
    let session = ready(&mut workspace).await;
    // This source fails before it answers, so it never read the transcript.
    workspace
        .send(Command::Prompt {
            written: String::new(),
            text: "expired".into(),
            brief: String::new(),
        })
        .unwrap();
    while !matches!(next(&mut workspace).await, Update::SignIn(_)) {}
    workspace.stop().await;
    std::fs::write(desk.home.path().join("signed-in"), "yes").unwrap();
    let mut options = desk.options(Policy::Guided);
    options.resume = Some(session);
    let mut workspace = Workspace::start(options);
    ready(&mut workspace).await;
    let (said, _) = turn(&mut workspace, "and now?", |_| None).await;
    assert!(said.contains("carried a transcript"), "{said}");
    let (said, _) = turn(&mut workspace, "again", |_| None).await;
    assert!(said.contains("came alone"), "{said}");
}

#[test]
fn a_transcript_with_one_huge_message_still_says_something() {
    let huge = "é".repeat(5000);
    let text = agents::handoff(&[("User".into(), huge)], "Other", 2000);
    assert!(text.contains("éé") && text.len() < 2400, "{}", text.len());
}

/// `alt run` and `alt plain` with a vendor's agent.
mod commands {
    use super::*;
    use std::{
        io::{Read, Write},
        process::{Command as Program, Stdio},
        time::Instant,
    };

    fn alt(desk: &Desk) -> Program {
        let mut config = alt_cli::config::Config::default();
        config
            .upsert("Fixture".into(), desk.profile.clone())
            .unwrap();
        config.default_profile = "Fixture".into();
        config.save(desk.root.path()).unwrap();
        let mut program = Program::new(env!("CARGO_BIN_EXE_alt"));
        program
            .arg("--data-dir")
            .arg(desk.root.path())
            .current_dir(desk.project.path());
        program
    }
    fn note(desk: &Desk) -> String {
        std::fs::read_to_string(desk.project.path().join("note.txt")).unwrap()
    }

    #[test]
    fn review_only_refuses_an_agents_edit_whatever_was_opted_in() {
        for (access, expected) in [("review-only", "hello\n"), ("trusted", "hello there\n")] {
            let desk = Desk::new(true);
            let output = alt(&desk)
                .args(["--access", access, "run", "edit the note"])
                .args(["--allow-tools", "--allow-terminal"])
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            assert_eq!(note(&desk), expected, "{access}: {output:?}");
        }
    }

    #[test]
    fn plain_mode_ends_when_asked_to_while_it_waits_for_a_line() {
        let desk = Desk::new(true);
        let mut child = alt(&desk)
            .arg("plain")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = child.stdout.take().unwrap();
        let mut seen = String::new();
        while !seen.contains("You>") {
            let mut chunk = [0u8; 256];
            let n = out.read(&mut chunk).unwrap();
            assert!(n > 0, "{seen}");
            seen.push_str(&String::from_utf8_lossy(&chunk[..n]));
        }
        let started = Instant::now();
        nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(child.id() as i32),
            nix::sys::signal::Signal::SIGTERM,
        )
        .unwrap();
        while child.try_wait().unwrap().is_none() {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "Alt waited for a line that never came"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn a_turn_whose_reader_left_is_stopped_and_recorded() {
        let desk = Desk::new(true);
        let mut child = alt(&desk)
            .args(["--access", "trusted", "run", "slow please", "--json"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Read a little, then leave, as `head -1` does.
        let mut out = child.stdout.take().unwrap();
        out.read_exact(&mut [0u8; 8]).unwrap();
        drop(out);
        let started = Instant::now();
        let output = child.wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(started.elapsed() < Duration::from_secs(20), "{said}");
        assert!(!said.contains("panicked"), "{said}");
        let store = Store::open(desk.root.path()).unwrap();
        let (session, ..) = &store.list().unwrap()[0];
        let saved = store.history(session).unwrap();
        assert!(saved.iter().any(|e| e["type"] == "turn_end"), "{saved:?}");
    }

    #[test]
    fn a_listing_cut_short_by_its_reader_ends_quietly() {
        let desk = Desk::new(true);
        let mut child = alt(&desk)
            .arg("agents")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stdout.take());
        let output = child.wait_with_output().unwrap();
        assert!(
            !String::from_utf8_lossy(&output.stderr).contains("panicked"),
            "{output:?}"
        );
        std::io::stderr().flush().unwrap();
    }
}
