//! Put questions to a source with nobody there, and keep what it said and tried.
use crate::{
    engine::Event,
    workspace::{Command, Update, Workspace},
};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::time::Duration;

#[derive(Default)]
pub(super) struct Seen {
    /// One answer for each question.
    pub answers: Vec<String>,
    /// The input of every tool call and request, but never what a tool returned:
    /// that repeats the project's files.
    pub actions: Vec<String>,
    pub session: Option<String>,
    /// Files that changed although the source was only allowed to read.
    pub changed: Vec<String>,
}
impl Seen {
    fn note(&mut self, call: &Value) {
        let mut text = call["title"].as_str().unwrap_or_default().to_owned();
        if !call["rawInput"].is_null() {
            text.push_str(&format!(" {}", call["rawInput"]));
        }
        if self.actions.len() < 500 && !text.trim().is_empty() {
            self.actions.push(crate::project::bounded(&text, 4000));
        }
    }
}

/// Ask one question after the other in one conversation. `written` is what a
/// person wrote of them; see `Command::Prompt`. `allow` decides each
/// request to act; the source's own access mode applies as well.
pub(super) async fn talk(
    workspace: &mut Workspace,
    questions: &[String],
    written: &str,
    limit: Duration,
    allow: impl Fn(&Value) -> bool,
    seen: &mut Seen,
    asking: impl Fn(usize),
) -> Result<()> {
    let ask = |workspace: &Workspace, turn: usize| {
        asking(turn);
        workspace.send(Command::Prompt {
            text: questions[turn].clone(),
            brief: String::new(),
            written: written.to_owned(),
        })
    };
    let mut turn = 0;
    let mut answer = String::new();
    let mut end = tokio::time::Instant::now() + limit;
    loop {
        let update = tokio::time::timeout_at(end, workspace.updates.recv())
            .await
            .with_context(|| {
                format!(
                    "No answer to question {} in {} minutes",
                    turn + 1,
                    limit.as_secs() / 60
                )
            })?;
        match update.context("The source closed before it answered")? {
            Update::Ready(ready) => {
                seen.session = Some(ready.id.clone());
                ask(workspace, turn)?;
                end = tokio::time::Instant::now() + limit;
            }
            Update::Event(Event::Update(params)) => {
                let update = &params["update"];
                match update["sessionUpdate"].as_str() {
                    Some("agent_message_chunk") => {
                        if let Some(text) = update["content"]["text"].as_str()
                            && answer.len() < 200_000
                        {
                            answer.push_str(text);
                        }
                    }
                    Some("tool_call" | "tool_call_update") => seen.note(update),
                    _ => {}
                }
            }
            Update::Event(Event::Permission { id, params }) => {
                seen.note(&params["toolCall"]);
                let allow = allow(&params);
                workspace.send(Command::Permission { id, params, allow })?;
            }
            Update::Changes(turn) if turn.against_review => {
                seen.changed.extend(turn.files.into_iter().map(|f| f.path));
            }
            Update::Done(_) => {
                seen.answers.push(std::mem::take(&mut answer));
                turn += 1;
                if turn == questions.len() {
                    return Ok(());
                }
                ask(workspace, turn)?;
                end = tokio::time::Instant::now() + limit;
            }
            Update::Error(error) => bail!("{error}"),
            Update::SignIn(needed) => bail!("{needed} Open it on Sources once, then try again"),
            Update::Project(project) => bail!("{project}"),
            Update::Closed => bail!("The source closed before it answered"),
            _ => {}
        }
    }
}
