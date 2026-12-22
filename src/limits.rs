//! Recognising that a source has run out: a plan's window, a key's credit, or a
//! provider's rate limit. Vendors word this differently and some say it as an
//! ordinary answer, so short replies are matched only on unmistakable phrases.
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// A subscription's allowance is used up until it resets.
    Plan,
    /// An API account has no credit or quota left.
    Credit,
    /// Too many requests for now.
    Rate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limit {
    pub kind: Kind,
    /// When it frees up, in the vendor's words or as a waiting time.
    pub resets: Option<String>,
}
impl Limit {
    pub fn label(&self) -> &'static str {
        match self.kind {
            Kind::Plan => "plan limit reached",
            Kind::Credit => "out of credit",
            Kind::Rate => "rate limited",
        }
    }
}

const PLAN: [&str; 9] = [
    "usage limit reached",
    "hit your usage limit",
    "hit your limit",
    "reached your usage limit",
    "reached your limit",
    "hit your session limit",
    "hit your weekly limit",
    "weekly limit reached",
    "5-hour limit reached",
];
const CREDIT: [&str; 8] = [
    "insufficient_quota",
    "exceeded your current quota",
    "credit balance is too low",
    "insufficient credits",
    "insufficient balance",
    "402 payment required",
    "billing hard limit",
    "out of credits",
];
const RATE: [&str; 6] = [
    "rate limit",
    "rate_limit",
    "too many requests",
    "resource_exhausted",
    "resource has been exhausted",
    "quota exceeded",
];

fn matches(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| text.contains(p))
}

/// Read a failed turn's error.
pub fn in_error(error: &str) -> Option<Limit> {
    let text = error.to_lowercase();
    // Alt's own finite allowance has its own recovery.
    if text.contains("allowance") {
        return None;
    }
    let kind = if matches(&text, &PLAN) {
        Kind::Plan
    } else if matches(&text, &CREDIT) {
        Kind::Credit
    } else if matches(&text, &RATE) || text.contains("status: 429") {
        Kind::Rate
    } else {
        return None;
    };
    Some(Limit {
        kind,
        resets: resets(error),
    })
}

/// Read a whole answer that may really be the vendor's limit notice.
pub fn in_answer(answer: &str) -> Option<Limit> {
    let text = answer.trim().to_lowercase();
    let short = text.len() < 300 && text.lines().count() <= 4;
    (short && (matches(&text, &PLAN) || matches(&text, &CREDIT[..3])))
        .then(|| in_error(answer))
        .flatten()
}

fn resets(text: &str) -> Option<String> {
    // Some send "limit reached|1735689600".
    if let Some(stamp) = text
        .split('|')
        .skip(1)
        .filter_map(|t| t.trim().get(..10)?.parse::<u64>().ok())
        .next()
    {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        let minutes = stamp.checked_sub(now)?.div_ceil(60);
        return Some(if minutes < 90 {
            format!("in {minutes} min")
        } else {
            format!("in about {} h", minutes.div_ceil(60))
        });
    }
    // ASCII lowercase keeps byte positions.
    let lower = text.to_ascii_lowercase();
    let (at, word) = ["resets ", "try again ", "retry after "]
        .iter()
        .find_map(|w| lower.find(w).map(|i| (i, *w)))?;
    let rest = &text[at + word.len()..];
    let end = rest
        .find(|c: char| matches!(c, '\n' | '"' | ',' | ';' | '|'))
        .unwrap_or(rest.len());
    let mut said: String = rest[..end].chars().take(48).collect();
    if let Some(stop) = said.find(". ") {
        said.truncate(stop);
    }
    let said = said.trim().trim_end_matches('.').to_owned();
    (!said.is_empty()).then_some(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vendor_wordings_are_told_apart() {
        for (text, kind, when) in [
            (
                "You've hit your limit · resets 3pm (America/Toronto)",
                Kind::Plan,
                Some("3pm (America/Toronto)"),
            ),
            (
                "You've hit your usage limit. Upgrade to Pro or try again in 2 hours 5 minutes.",
                Kind::Plan,
                Some("in 2 hours 5 minutes"),
            ),
            (
                "Model request failed. Your conversation and source were saved. Credits exhausted: insufficient credits",
                Kind::Credit,
                None,
            ),
            (
                "Your credit balance is too low to access the API",
                Kind::Credit,
                None,
            ),
            (
                "Request failed with status: 429 Too Many Requests",
                Kind::Rate,
                None,
            ),
            (
                "RESOURCE_EXHAUSTED: Resource has been exhausted (e.g. check quota).",
                Kind::Rate,
                None,
            ),
        ] {
            let found = in_error(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(
                (found.kind, found.resets.as_deref()),
                (kind, when),
                "{text}"
            );
        }
        let soon = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 3500;
        let found = in_error(&format!("Claude AI usage limit reached|{soon}")).unwrap();
        assert_eq!(found.resets.as_deref(), Some("in 59 min"));
    }

    #[test]
    fn ordinary_failures_and_answers_are_not_limits() {
        for text in [
            "Connection refused",
            "Model call allowance exhausted. Choose Allowance to add a finite allowance",
            "Request failed with status: 400 Bad Request",
            "",
        ] {
            assert_eq!(in_error(text), None, "{text}");
        }
        assert!(in_answer("You've hit your limit · resets 3pm").is_some());
        // An answer about rate limiting is an answer.
        assert_eq!(
            in_answer("The server uses a rate limit of 10 requests."),
            None
        );
        let essay = format!(
            "{} usage limit reached {}",
            "word ".repeat(60),
            "word ".repeat(60)
        );
        assert_eq!(in_answer(&essay), None);
    }
}
