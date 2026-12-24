//! "Check everything": every source and part of Alt in one list, each line with
//! the way to put it right.
use super::app::*;
use crate::preflight::{self, Line, Mark};
use anyhow::{Context, Result};
use serde_json::{Value, json};

impl App {
    pub(super) fn manage_check(&mut self, action: &str, state: Value) -> Result<()> {
        match action {
            "desk-check" => {
                let root = self.root.clone();
                let engine = self.requested_engine.clone();
                let project = self.preferences.project.clone();
                self.launch_job("Checking everything", move |cancel, tx| async move {
                    let looking = preflight::look(&root, &engine, &project, |done, all| {
                        let _ = tx.try_send(JobEvent::Progress(crate::models::Progress {
                            stage: format!("Checking every source: {done} of {all} answered"),
                            ..Default::default()
                        }));
                    });
                    let lines = tokio::select! {
                        lines = looking => lines?,
                        _ = crate::models::cancelled(&cancel) => anyhow::bail!("Check stopped"),
                    };
                    Ok(JobResult::Manager(
                        "desk-show".into(),
                        json!({"lines":lines}),
                    ))
                })?;
                self.notify("Checking everything. No message is sent to any model.");
            }
            "desk-show" => {
                let lines: Vec<Line> = serde_json::from_value(state["lines"].clone())?;
                let (said, _) = preflight::summary(&lines);
                // What needs attention first, then in the order of the check.
                let mut order: Vec<usize> = (0..lines.len()).collect();
                order.sort_by_key(|i| match lines[*i].mark {
                    Mark::Bad => 0,
                    Mark::Note => 1,
                    Mark::Good => 2,
                });
                let mut items: Vec<_> = order
                    .into_iter()
                    .map(|at| {
                        let line = &lines[at];
                        (
                            format!("{} {}", line.mark.sign(), line.what),
                            line.said.clone(),
                            "desk-line".to_owned(),
                            json!({"line":line}),
                        )
                    })
                    .collect();
                items.push((
                    "Check again".into(),
                    "Takes a few seconds".into(),
                    "desk-check".into(),
                    json!({}),
                ));
                self.manager_menu(
                    &said,
                    "Choose a line to read it and go where it is dealt with.",
                    items,
                );
            }
            _ => {
                let line: Line = serde_json::from_value(state["line"].clone())
                    .context("That line is no longer there")?;
                let title = format!("{} {}", line.mark.sign(), line.what);
                self.dialog = Some(if line.fix.is_empty() {
                    Dialog::Notice {
                        title,
                        body: line.said,
                        scroll: 0,
                    }
                } else {
                    Dialog::Confirm {
                        title,
                        body: format!(
                            "{}\n\nContinue opens the place where you can change it.",
                            line.said
                        ),
                        action: ConfirmAction::Manager {
                            action: line.fix,
                            state: line.state,
                        },
                        selected: 1,
                    }
                });
            }
        }
        Ok(())
    }
}
