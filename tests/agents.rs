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
            journal: true,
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
