//! When a source runs out part way: keep the message, offer the others.
//! Nothing is switched or sent until the user picks.
use super::app::*;
use crate::limits::Limit;

#[derive(Debug, Clone)]
pub struct Stopped {
    pub source: String,
    pub limit: Limit,
    /// The message that went unanswered.
    pub message: String,
    /// It ran tools first, so repeating the message would repeat work.
    pub partly: bool,
}

impl App {
    pub(super) fn limit_in_answer(&self) -> Option<Limit> {
        if self.turn_tools > 0 {
            return None;
        }
        let last = self
            .messages
            .iter()
            .rev()
            .find(|m| matches!(m.role, "Assistant" | "You"))?;
        (last.role == "Assistant")
            .then(|| crate::limits::in_answer(&last.text))
            .flatten()
    }

    pub(super) fn stopped_by_limit(&mut self, limit: Limit) {
        let source = self.active_name().unwrap_or_else(|| "This source".into());
        let message = self
            .messages
            .iter()
            .rev()
            .find(|m| m.role == "You")
            .map(|m| m.text.clone())
            .unwrap_or_default();
        let partly = self.turn_tools > 0;
        let relay = self.relay_working();
        if relay {
            self.relay_pause(limit.label());
        }
        let typing = !self.composer.text.trim().is_empty();
        if !relay {
            // A message that waited goes below the one that was refused.
            self.restore_pending();
        }
        // The message was not answered, so it goes back where it can be sent.
        // A relay writes its own messages; they are not the user's draft.
        if !relay {
            self.give_back(if partly {
                "Continue with the last request from where it stopped.".into()
            } else {
                message.clone()
            });
        }
        self.limits.insert(source.clone(), limit.clone());
        if relay {
            self.notify(format!(
                "{source}: {}. Give the step to another source.",
                limit.label()
            ));
            let step = self.relay.run.as_ref().map_or(0, |r| r.at);
            if self.dialog.is_none()
                && let Err(error) =
                    self.manager_action("relay-pick", serde_json::json!({"step":step}))
            {
                self.error(error);
            }
            return;
        }
        self.limit = Some(Stopped {
            source,
            limit,
            message,
            partly,
        });
        self.notify("Your message is back in the composer. Pick another source, or wait.");
        if self.dialog.is_none() && !typing {
            self.limit_menu();
        }
    }

    pub fn limit_menu(&mut self) {
        let Some(stopped) = &self.limit else {
            return;
        };
        let title = format!("{}: {}", stopped.source, stopped.limit.label());
        let when = stopped
            .limit
            .resets
            .as_ref()
            .map_or(String::new(), |r| format!(" It frees up {r}."));
        let source = stopped.source.clone();
        // Sources that can answer now come first.
        let mut names: Vec<_> = self
            .config
            .profiles
            .iter()
            .filter(|(name, _)| **name != source)
            .map(|(name, p)| (self.limits.contains_key(name), name.clone(), p.clone()))
            .collect();
        names.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        let mut items: Vec<_> = names
            .into_iter()
            .map(|(limited, name, p)| {
                (
                    format!("Continue with {name}"),
                    format!(
                        "{}{}",
                        if limited { "also at its limit · " } else { "" },
                        super::sources::kind(&p)
                    ),
                    "source-continue".to_owned(),
                    serde_json::json!({"name":name}),
                )
            })
            .collect();
        items.extend([
            (
                "Add another source…".into(),
                "A subscription, an API key or a local model".into(),
                "source-board".into(),
                serde_json::json!({}),
            ),
            (
                "Stay here".into(),
                "Keep the message and send it later".into(),
                "close".into(),
                serde_json::json!({}),
            ),
        ]);
        self.manager_menu(
            &title,
            &format!(
                "Your message was not answered and is kept.{when} The conversation goes with you."
            ),
            items,
        );
    }

    /// The refused message is in the composer; do not hand it over twice.
    pub(super) fn drop_refused_message(&mut self) {
        let Some(stopped) = self.limit.take() else {
            return;
        };
        if stopped.partly || !self.composer.text.contains(stopped.message.trim()) {
            return;
        }
        if let Some(at) = self
            .messages
            .iter()
            .rposition(|m| m.role == "You" && m.text == stopped.message)
        {
            self.messages.truncate(at);
        }
    }
}
