//! What each source was used for lately, read from the saved conversations.
//! Counts are Alt's own; money is only what an agent or service reported.
use anyhow::Result;
use std::collections::BTreeMap;

pub const DAYS: usize = 7;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Usage {
    /// Messages per day, oldest first; the last one is today.
    pub messages: [u32; DAYS],
    /// Messages that ended in an error.
    pub failed: u32,
    pub cost: f64,
    pub cost_today: f64,
    pub currency: String,
}
impl Usage {
    pub fn today(&self) -> u32 {
        self.messages[DAYS - 1]
    }
    pub fn week(&self) -> u32 {
        self.messages.iter().sum()
    }
    /// One bar per day, scaled to the busiest day of any source.
    pub fn bars(&self, most: u32) -> String {
        const LEVELS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
        self.messages
            .iter()
            .map(|n| match (*n, most) {
                (0, _) | (_, 0) => '·',
                (n, most) => LEVELS[((n * 8).div_ceil(most) as usize).clamp(1, 8) - 1],
            })
            .collect()
    }
}

impl crate::store::Store {
    pub fn usage(&self) -> Result<BTreeMap<String, Usage>> {
        let mut out: BTreeMap<String, Usage> = BTreeMap::new();
        // The text test is cheap and skips most rows before any JSON is parsed.
        let mut stmt = self.connection().prepare(
            "SELECT s.profile_name,
                CAST(julianday('now','localtime','start of day') - julianday(e.created_at,'localtime','start of day') AS INTEGER),
                json_extract(e.payload,'$.type'), count(*)
             FROM events e JOIN sessions s ON s.id = e.session_id
             WHERE e.created_at >= datetime('now','-8 days')
               AND (instr(e.payload,'\"type\":\"user\"') OR instr(e.payload,'\"type\":\"error\"'))
               AND json_extract(e.payload,'$.type') IN ('user','error')
             GROUP BY 1, 2, 3",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, u32>(3)?,
            ))
        })?;
        for row in rows {
            let (name, ago, kind, count) = row?;
            let Some(slot) = day(ago) else { continue };
            let usage = out.entry(name).or_default();
            if kind == "user" {
                usage.messages[slot] += count;
            } else {
                usage.failed += count;
            }
        }
        // Agents report a running total per conversation, so count its steps.
        let mut stmt = self.connection().prepare(
            "SELECT s.profile_name, e.session_id,
                CAST(julianday('now','localtime','start of day') - julianday(e.created_at,'localtime','start of day') AS INTEGER),
                json_extract(e.payload,'$.data.update.cost.amount'),
                json_extract(e.payload,'$.data.update.cost.currency')
             FROM events e JOIN sessions s ON s.id = e.session_id
             WHERE instr(e.payload,'usage_update')
               AND json_extract(e.payload,'$.data.update.sessionUpdate') = 'usage_update'
               AND json_extract(e.payload,'$.data.update.cost.amount') IS NOT NULL
               AND e.session_id IN
                 (SELECT DISTINCT session_id FROM events WHERE created_at >= datetime('now','-8 days'))
             ORDER BY e.session_id, e.seq",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, f64>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?;
        let mut last = (String::new(), 0.0);
        for row in rows {
            let (name, session, ago, total, currency) = row?;
            if last.0 != session {
                last = (session, 0.0);
            }
            // A total that drops means the agent started counting again.
            let step = if total >= last.1 {
                total - last.1
            } else {
                total
            };
            last.1 = total;
            let Some(slot) = day(ago) else { continue };
            let usage = out.entry(name).or_default();
            usage.cost += step;
            if slot == DAYS - 1 {
                usage.cost_today += step;
            }
            usage.currency = currency.unwrap_or_else(|| "USD".into());
        }
        Ok(out)
    }
}

fn day(ago: i64) -> Option<usize> {
    (DAYS - 1).checked_sub(usize::try_from(ago.max(0)).ok()?)
}

/// The whole week as text, for the screen and for `alt usage`.
pub fn table(usage: &BTreeMap<String, Usage>) -> String {
    use unicode_width::UnicodeWidthStr;
    if usage.is_empty() {
        return "Nothing sent in the last 7 days.".into();
    }
    let most = usage
        .values()
        .flat_map(|u| u.messages)
        .max()
        .unwrap_or_default();
    let mut rows: Vec<_> = usage.iter().collect();
    rows.sort_by_key(|(_, u)| std::cmp::Reverse(u.week()));
    let mut out = format!(
        "{:<22} {:<7} {:>5} {:>6}   cost\n",
        "source", "7 days", "today", "week"
    );
    for (name, u) in rows {
        let mut short: String = name.chars().collect();
        while short.width() > 22 {
            short.pop();
        }
        out.push_str(&format!(
            "{short}{} {} {:>5} {:>6}   {}{}\n",
            " ".repeat(22 - short.width()),
            u.bars(most),
            u.today(),
            u.week(),
            if u.currency.is_empty() {
                "not reported".into()
            } else {
                format!("{:.2} {}", u.cost, u.currency)
            },
            match u.failed {
                0 => String::new(),
                n => format!(" · {n} failed"),
            }
        ));
    }
    out.push_str(
        "\nMessages are counted by Alt from saved conversations, council and relay included. Cost is what the source itself reported: on a subscription it is usually an estimate of the API price, not a charge. Your vendor's own page is the authority.",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::Profile,
        store::{Session, Store},
    };
    use serde_json::json;

    #[test]
    fn messages_and_running_costs_are_counted_per_source_and_day() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).unwrap();
        let agent = crate::agents::add_custom(root.path(), "a", "/bin/true").unwrap();
        for (id, name) in [("1", "Claude"), ("2", "Claude"), ("3", "NVIDIA")] {
            store
                .create(&Session {
                    id: id.into(),
                    engine_id: id.into(),
                    cwd: "/".into(),
                    profile_name: name.into(),
                    profile: Profile::agent(&agent, None),
                })
                .unwrap();
        }
        let cost = |total: f64| json!({"type":"update","data":{"update":{"sessionUpdate":"usage_update","used":1,"size":2,"cost":{"amount":total,"currency":"USD"}}}});
        let say = |id: &str, event| store.append(id, &event).unwrap();
        say(
            "1",
            json!({"type":"user","text":"hello, \"type\":\"error\""}),
        );
        say("1", cost(0.10));
        say("1", cost(0.25));
        store
            .connection()
            .execute("UPDATE events SET created_at=datetime('now','-3 days')", [])
            .unwrap();
        say("1", json!({"type":"user","text":"again"}));
        say("1", cost(0.40));
        say("2", json!({"type":"user","text":"x"}));
        say("2", cost(1.0));
        say("3", json!({"type":"user","text":"x"}));
        say("3", json!({"type":"error","text":"429"}));
        let usage = store.usage().unwrap();
        let claude = &usage["Claude"];
        assert_eq!(
            (claude.today(), claude.week(), claude.messages[3]),
            (2, 3, 1)
        );
        assert!((claude.cost - 1.40).abs() < 1e-9, "{}", claude.cost);
        assert!((claude.cost_today - 1.15).abs() < 1e-9);
        assert_eq!((usage["NVIDIA"].week(), usage["NVIDIA"].failed), (1, 1));
        let table = table(&usage);
        assert!(table.contains("1.40 USD") && table.contains("not reported · 1 failed"));
        assert_eq!(claude.bars(2), "···▄··█");
    }
}
