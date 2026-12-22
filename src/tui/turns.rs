//! The card under an answer: what the turn changed, with review, undo and redo.
use super::app::*;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

impl App {
    pub(super) fn manage_turn(&mut self, action: &str, state: Value) -> Result<()> {
        let id = state["turn"].as_str().unwrap_or_default().to_owned();
        match action {
            "turn-review" => {
                let turn = self.turns.get(&id).context("That turn is not on screen")?;
                let title = format!("{} · {} file(s)", turn.source, turn.files.len());
                self.launch_project("Reading this turn's changes", move |p, _| {
                    Ok(JobResult::Notice(title, p.turn_diff(&id)?))
                })
            }
            "turn-file" => {
                let path = state["path"].as_str().unwrap_or_default().to_owned();
                self.launch_project("Reading this file's changes", move |p, _| {
                    let diff = p.turn_diff(&id)?;
                    let start = format!("File: {path}\n");
                    let own = diff
                        .split_inclusive('\n')
                        .skip_while(|l| *l != start)
                        .enumerate()
                        .take_while(|(n, l)| *n == 0 || !l.starts_with("File: "))
                        .map(|(_, l)| l)
                        .collect();
                    Ok(JobResult::Notice(path, own))
                })
            }
            "turn-undo" | "turn-redo" => {
                ensure!(
                    !self.busy && !self.connecting,
                    "Stop the current task before changing files back"
                );
                let undo = action == "turn-undo";
                let root = self.root.clone();
                let session = self.session.as_ref().map(|s| s.id.clone());
                self.launch_project(
                    if undo {
                        "Undoing this turn"
                    } else {
                        "Redoing this turn"
                    },
                    move |p, _| {
                        let count = if undo {
                            p.undo_turn(&id)?
                        } else {
                            p.redo_turn(&id)?
                        };
                        if let Some(session) = session {
                            crate::store::Store::open(&root)?.append(
                                &session,
                                &json!({"type":"changes_undone","turn":id,"undone":undo}),
                            )?;
                        }
                        Ok(JobResult::Manager(
                            "turn-settled".into(),
                            json!({"turn":id,"undone":undo,"count":count}),
                        ))
                    },
                )
            }
            "turn-settled" => {
                let undone = state["undone"] == true;
                let turn = self
                    .turns
                    .get_mut(&id)
                    .context("That turn is not on screen")?;
                turn.undone = undone;
                let names: Vec<_> = turn.files.iter().take(20).map(|f| f.path.clone()).collect();
                self.turn_note = Some(format!(
                    "[The user {} your changes to: {}. Read a file again before editing it.]",
                    if undone { "undid" } else { "restored" },
                    names.join(", ")
                ));
                self.notify(format!(
                    "{} {} file(s). {}",
                    if undone { "Restored" } else { "Put back" },
                    state["count"],
                    if undone {
                        "Redo is on the same line."
                    } else {
                        "Run checks again to verify them."
                    }
                ));
                self.refresh_task_with_notice(false)
            }
            _ => anyhow::bail!("Unknown turn action {action}"),
        }
    }

    /// The newest turn that changed files, for the keyboard and the palette.
    pub fn latest_turn(&self) -> Option<&crate::turns::Turn> {
        self.messages
            .iter()
            .rev()
            .filter(|m| m.role == "Changes")
            .find_map(|m| self.turns.get(&m.text))
            .filter(|t| !t.files.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{turns::Turn, workspace::Update};

    #[test]
    fn a_project_without_undo_is_mentioned_once() {
        let data = tempfile::tempdir().unwrap();
        let mut app = App::load(data.path().into(), "goose".into(), None).unwrap();
        let turn = |problem: &str| {
            Update::Changes(Turn {
                source: "Claude".into(),
                problem: Some(problem.into()),
                ..Turn::default()
            })
        };
        app.workspace_update(turn("too many files")).unwrap();
        app.workspace_update(turn("too many files")).unwrap();
        assert_eq!(app.messages.len(), 1);
        app.workspace_update(turn("storage is full")).unwrap();
        assert_eq!(app.messages.len(), 2);
        assert!(app.latest_turn().is_none());
    }
}
