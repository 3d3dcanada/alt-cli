//! Words someone typed are never lost: a message that was not sent or not
//! answered, a form something else interrupted, and the composer when Alt ends.
use super::app::*;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
struct Saved {
    /// The window it belongs to; its text is taken over once that has ended.
    pid: u32,
    project: PathBuf,
    text: String,
}

/// Where this window keeps its composer, and what is written there now.
pub struct Draft {
    file: PathBuf,
    written: String,
}
impl Draft {
    pub fn new(root: &Path) -> Self {
        Self {
            file: root
                .join("drafts")
                .join(format!("{}.json", uuid::Uuid::new_v4())),
            written: String::new(),
        }
    }
}

fn alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        let Ok(pid) = i32::try_from(pid) else {
            return false;
        };
        nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None)
            != Err(nix::errno::Errno::ESRCH)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

impl App {
    /// Put an unsent submitted message back, keeping anything typed since,
    /// so neither is lost and the message appears exactly once.
    pub(super) fn restore_pending(&mut self) {
        if let Some(prompt) = self.pending_prompt.take() {
            self.give_back(prompt);
        }
    }
    pub(super) fn give_back(&mut self, prompt: String) {
        let typed = self.composer.text.trim().to_owned();
        if typed.is_empty() {
            self.composer.replace(prompt);
        } else if typed != prompt.trim() {
            self.composer.replace(format!("{prompt}\n\n{typed}"));
        }
    }
    /// Offer a message to start from. Text already typed stays below it; an
    /// earlier offer nobody edited makes room.
    pub(super) fn offer(&mut self, text: &str) {
        if self.offered.as_deref() == Some(&self.composer.text) {
            self.composer.clear();
        }
        let fresh = self.composer.text.trim().is_empty();
        self.give_back(text.into());
        self.offered = fresh.then(|| self.composer.text.clone());
    }
    /// The connection failed before anything came back for the last message.
    /// Call this before the turn is marked as over.
    pub(super) fn return_unanswered(&mut self) {
        // A relay writes its own messages; they are not the user's.
        if !self.busy || self.turn_tools > 0 || self.relay_working() {
            return;
        }
        // Thoughts are no answer.
        if let Some(last) = self
            .messages
            .iter()
            .rfind(|m| !matches!(m.role, "Notice" | "Thinking"))
            && last.role == "You"
        {
            self.give_back(last.text.clone());
        }
    }
    /// Everything that got no answer goes back, the earlier message on top.
    pub(super) fn return_messages(&mut self) {
        if !self.relay_working() {
            self.restore_pending();
        }
        self.return_unanswered();
    }
    /// A message waits for a connection that is no longer being made.
    pub(super) fn settle_pending(&mut self) {
        let opening = self.connecting || self.job.as_ref().is_some_and(|job| job.opening);
        if self.pending_prompt.is_some() && !opening && !self.connected {
            self.restore_pending();
        }
    }

    /// Show a dialog that nobody asked for just now. An open form comes back
    /// when it is closed.
    pub(super) fn interrupt(&mut self, dialog: Dialog) {
        if let Some(open) = self.dialog.take() {
            self.set_form_aside(open);
        }
        self.dialog = Some(dialog);
    }
    pub(super) fn set_form_aside(&mut self, open: Dialog) {
        if matches!(
            open,
            Dialog::Input { .. } | Dialog::Connection(_) | Dialog::PickModel { .. }
        ) {
            self.recovery_dialog = Some(Box::new(open));
        }
    }
    pub(super) fn open_form_has_text(&self) -> bool {
        match &self.dialog {
            Some(Dialog::Input { editor, .. }) => editor.edited(),
            Some(Dialog::Connection(form)) => form.fields.iter().any(|f| f.edited()),
            _ => false,
        }
    }
    /// Close a message or question, and return to the form behind it.
    pub(super) fn close_dialog(&mut self) {
        self.dialog = self.recovery_dialog.take().map(|form| *form);
    }

    /// Keep the composer on disk while it changes, so that a crash, a closed
    /// terminal or a power cut costs at most a few seconds of typing.
    pub fn save_draft(&mut self) -> Result<()> {
        let mut text = self.pending_prompt.clone().unwrap_or_default();
        if !self.composer.text.trim().is_empty() {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(&self.composer.text);
        }
        if text == self.draft.written {
            return Ok(());
        }
        if text.is_empty() {
            if let Err(error) = std::fs::remove_file(&self.draft.file)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                return Err(error.into());
            }
        } else {
            crate::config::atomic_write(
                &self.draft.file,
                &serde_json::to_vec(&Saved {
                    pid: std::process::id(),
                    project: self.preferences.project.clone(),
                    text: text.clone(),
                })?,
            )?;
        }
        self.draft.written = text;
        Ok(())
    }
    /// Take over what earlier windows on this project left unsent.
    pub(super) fn load_drafts(&mut self) {
        let Ok(folder) = std::fs::read_dir(self.root.join("drafts")) else {
            return;
        };
        for path in folder.flatten().map(|e| e.path()).take(200) {
            let read = || -> Result<Saved> {
                ensure!(path.metadata()?.len() <= 4 * 1024 * 1024, "Too large");
                Ok(serde_json::from_slice(&std::fs::read(&path)?)?)
            };
            let Ok(saved) = read() else { continue };
            if saved.project == self.preferences.project && !alive(saved.pid) {
                self.give_back(saved.text);
                // This window's own file replaces it before it is removed.
                if self.save_draft().is_ok() {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
        if !self.composer.text.is_empty() {
            self.notify("Your unsent message from last time is back in Conversation.");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{engine::Event, tui::input::Editor, workspace::Update};

    fn app() -> (App, tempfile::TempDir, tempfile::TempDir) {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let mut app = App::load(data.path().into(), "goose".into(), None).unwrap();
        app.choose_project(project.path()).unwrap();
        app.dialog = None;
        (app, data, project)
    }

    #[test]
    fn a_connection_that_breaks_gives_an_unanswered_message_back() {
        for update in [
            Update::Error("the server closed the connection".into()),
            Update::Event(Event::Disconnected("the program ended".into())),
            Update::Closed,
        ] {
            let (mut app, ..) = app();
            app.connected = true;
            app.busy = true;
            app.add_message("You", "Explain the parser");
            app.composer.replace("and the lexer");
            app.workspace_update(update).unwrap();
            assert_eq!(app.composer.text, "Explain the parser\n\nand the lexer");
            assert!(!app.busy);
        }
        // Once something was done for it, sending it all again could do it twice.
        let (mut app, ..) = app();
        app.connected = true;
        app.busy = true;
        app.add_message("You", "Rename the file");
        app.turn_tools = 1;
        app.workspace_update(Update::Closed).unwrap();
        assert_eq!(app.composer.text, "");
    }

    #[test]
    fn a_new_conversation_and_starters_keep_what_was_typed() {
        let (mut app, ..) = app();
        app.composer.replace("half a thought");
        app.new_conversation().unwrap();
        assert_eq!(app.composer.text, "half a thought");
        app.offer("Fix the bug where …");
        assert_eq!(app.composer.text, "Fix the bug where …\n\nhalf a thought");
        app.composer.clear();
        app.offer("First starter");
        app.offer("Second starter");
        assert_eq!(app.composer.text, "Second starter");
        app.pending_prompt = Some("waiting for a connection".into());
        app.composer.clear();
        app.new_conversation().unwrap();
        assert_eq!(app.composer.text, "waiting for a connection");
    }

    #[tokio::test]
    async fn a_connection_that_cannot_start_leaves_the_message_in_the_composer() {
        let (mut app, ..) = app();
        app.launch_job("Saving user work", |cancel, _| async move {
            crate::models::cancelled(&cancel).await;
            Ok(JobResult::Saved("done".into()))
        })
        .unwrap();
        app.config.default_profile = "gone".into();
        app.config.profiles.clear();
        app.session = Some(crate::store::Session {
            id: "x".into(),
            engine_id: "x".into(),
            cwd: app.preferences.project.display().to_string(),
            profile_name: "Fixture".into(),
            profile: crate::config::Profile::agent(
                &crate::agents::find(&app.root, "claude-acp").unwrap(),
                None,
            ),
        });
        app.composer.replace("please keep me");
        assert!(app.send_prompt().is_err());
        assert_eq!(app.composer.text, "please keep me");
        assert!(app.pending_prompt.is_none());
    }

    #[tokio::test]
    async fn returned_messages_keep_their_order() {
        use crate::workspace::Update;
        let error = |text: &str| Update::Error(text.into());
        for (update, menu) in [
            (error("The server hiccuped"), false),
            (error("You've hit your usage limit. Try later."), true),
            (
                Update::Event(crate::engine::Event::Disconnected("gone".into())),
                false,
            ),
        ] {
            let (mut app, ..) = app();
            app.connected = true;
            app.add_message("You", "Fix the parser");
            app.add_message("Thinking", "Let me look");
            app.busy = true;
            app.pending_prompt = Some("Then run the tests".into());
            app.workspace_update(update).unwrap();
            assert_eq!(app.composer.text, "Fix the parser\n\nThen run the tests");
            assert!(app.pending_prompt.is_none() && !app.busy);
            let asked =
                matches!(&app.dialog, Some(Dialog::Menu { title, .. }) if title.contains("limit"));
            assert_eq!(asked, menu);
        }
    }

    #[tokio::test]
    async fn a_message_written_while_a_source_works_waits_its_turn() {
        let (mut app, ..) = app();
        let ended =
            |reason: &str| crate::workspace::Update::Done(serde_json::json!({"stopReason":reason}));
        app.connected = true;
        app.busy = true;
        app.composer.replace("then run the checks");
        app.send_prompt().unwrap();
        app.composer.replace("and tell me");
        app.send_prompt().unwrap();
        assert_eq!(
            app.pending_prompt.as_deref(),
            Some("then run the checks\n\nand tell me")
        );
        assert!(app.composer.text.is_empty() && app.messages.is_empty());
        // It is on disk like any unsent text.
        app.save_draft().unwrap();
        // A stopped answer hands it back instead of sending it.
        app.workspace_update(ended("cancelled")).unwrap();
        assert_eq!(app.composer.text, "then run the checks\n\nand tell me");
        assert!(app.pending_prompt.is_none());
        // So does one whose agent does not say that it was stopped.
        app.busy = true;
        app.cancelling = true;
        app.send_prompt().unwrap();
        app.workspace_update(ended("end_turn")).unwrap();
        assert_eq!(app.composer.text, "then run the checks\n\nand tell me");
        assert!(app.pending_prompt.is_none() && !app.cancelling);
        // Taking it back does too, above what was typed since.
        app.busy = true;
        app.send_prompt().unwrap();
        app.composer.replace("new thought");
        app.manager_action("unqueue", serde_json::json!({}))
            .unwrap();
        assert_eq!(
            app.composer.text,
            "then run the checks\n\nand tell me\n\nnew thought"
        );
        // A finished answer sends it; here no source is there to take it, so it
        // is back in the box rather than gone.
        app.send_prompt().unwrap();
        assert!(app.workspace_update(ended("end_turn")).is_err());
        assert!(app.composer.text.starts_with("then run the checks"));
        assert!(app.pending_prompt.is_none());
        // A relay writes its own messages.
        app.busy = false;
        let project = app.preferences.project.clone();
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("big.png"), vec![0; crate::pictures::LIMIT + 1]).unwrap();
        app.composer.replace("look at @big.png");
        let error = app.send_prompt().unwrap_err().to_string();
        assert!(error.contains("too big"), "{error}");
        assert_eq!(app.composer.text, "look at @big.png");
    }

    #[test]
    fn an_unsent_message_survives_the_end_of_alt() {
        let (mut app, data, project) = app();
        app.composer = Editor::new("not sent yet");
        app.save_draft().unwrap();
        let files = || {
            std::fs::read_dir(data.path().join("drafts"))
                .unwrap()
                .count()
        };
        assert_eq!(files(), 1);
        // This window still runs, so another one does not take its text.
        let other = App::load(data.path().into(), "goose".into(), None).unwrap();
        assert_eq!(other.composer.text, "");
        // The window ended: a child that is gone stands in for its process.
        let mut child = std::process::Command::new("true").spawn().unwrap();
        child.wait().unwrap();
        let path = std::fs::read_dir(data.path().join("drafts"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        std::fs::write(
            &path,
            serde_json::to_vec(&Saved {
                pid: child.id(),
                project: project.path().canonicalize().unwrap(),
                text: "not sent yet".into(),
            })
            .unwrap(),
        )
        .unwrap();
        let mut next = App::load(data.path().into(), "goose".into(), None).unwrap();
        assert_eq!(next.composer.text, "not sent yet");
        assert_eq!(files(), 1, "taken over, not copied");
        next.composer.clear();
        next.save_draft().unwrap();
        assert_eq!(files(), 0, "nothing is kept once it was sent");
    }

    #[test]
    fn a_question_over_a_form_returns_to_it() {
        let (mut app, ..) = app();
        app.manager_input("Name", "", "x", serde_json::json!({}), "typed text");
        app.interrupt(Dialog::Notice {
            title: "News".into(),
            body: "Something finished".into(),
            scroll: 0,
        });
        app.close_dialog();
        assert!(
            matches!(&app.dialog, Some(Dialog::Input { editor, .. }) if editor.text == "typed text")
        );
    }
}
