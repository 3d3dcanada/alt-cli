use crate::config::Profile;
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub struct Store(Connection);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub engine_id: String,
    pub cwd: String,
    pub profile_name: String,
    pub profile: Profile,
}

#[derive(Debug, Clone)]
pub struct SessionSummary {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub model: String,
    /// The saved connection it was held with.
    pub source: String,
    pub updated: String,
    pub archived: bool,
    /// What this conversation did in a job of several: "plan", "review"…
    pub part: String,
    /// The newest conversation of its job.
    pub latest: bool,
    /// How many conversations the job has.
    pub parts: usize,
}

/// A conversation that belongs to a job of several: a relay's steps, a council's
/// members, or one conversation that moved on to another source.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Part {
    /// Any conversation of the same job, or an ID made up for it.
    pub of: String,
    /// The job in the user's words. Without one it keeps the job's title.
    pub title: Option<String>,
    pub name: String,
}

/// The first words of a message, as a title.
fn title(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(80)
        .collect()
}

/// Switching a new database to WAL reports "locked" at once, ignoring the busy
/// timeout, when another workspace is opening it too. It is quick, so wait.
fn enter_wal(db: &Connection) -> Result<()> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let mode = db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get::<_, String>(0));
        match mode {
            Ok(_) => return Ok(()),
            Err(rusqlite::Error::SqliteFailure(error, _))
                if matches!(
                    error.code,
                    rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
                ) && std::time::Instant::now() < deadline =>
            {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(error) => return Err(error.into()),
        }
    }
}

impl Store {
    pub fn open(root: &Path) -> Result<Self> {
        crate::config::private_dir(root)?;
        crate::schema::compatible(&root.join("sessions.db"), 1)?;
        let mut db = Connection::open(root.join("sessions.db"))?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        // Every streamed chunk is one append. With WAL, `synchronous=NORMAL`
        // stays consistent after a crash and only skips the per-commit fsync
        // (measured 550 ms mean per append on a busy disk, so a long reply
        // lagged minutes behind the model); a power loss can drop the newest
        // events, never corrupt older ones. Edits keep their own journal.
        enter_wal(&db)?;
        db.execute_batch("PRAGMA synchronous=NORMAL;")?;
        crate::schema::migrate(&mut db,&root.join("sessions.db"),1,concat!("
            CREATE TABLE IF NOT EXISTS sessions (
                id TEXT PRIMARY KEY, engine_id TEXT NOT NULL, cwd TEXT NOT NULL,
                profile_name TEXT NOT NULL, profile TEXT NOT NULL,
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);
            CREATE TABLE IF NOT EXISTS events (
                seq INTEGER PRIMARY KEY, session_id TEXT NOT NULL,
                payload TEXT NOT NULL, created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);
            CREATE INDEX IF NOT EXISTS events_by_session ON events(session_id, seq);", "CREATE TABLE IF NOT EXISTS session_details (
            session_id TEXT PRIMARY KEY, title TEXT NOT NULL DEFAULT '', archived INTEGER NOT NULL DEFAULT 0,
            updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);
            CREATE TABLE IF NOT EXISTS project_briefs (cwd TEXT PRIMARY KEY, body TEXT NOT NULL,
            updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP);"))?;
        // Beside the versioned schema on purpose: an older Alt ignores this table,
        // but would refuse to open a database with a newer version number.
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS session_parts (session_id TEXT PRIMARY KEY,
            job TEXT NOT NULL, part TEXT NOT NULL DEFAULT '');",
        )?;
        Ok(Self(db))
    }

    /// Take the write lock up front. A transaction that starts by reading and
    /// then writes fails at once when another workspace wrote in between; one
    /// that starts by writing waits its turn under the busy timeout.
    fn write(&self) -> rusqlite::Result<rusqlite::Transaction<'_>> {
        rusqlite::Transaction::new_unchecked(&self.0, rusqlite::TransactionBehavior::Immediate)
    }

    pub(crate) fn connection(&self) -> &Connection {
        &self.0
    }

    pub fn create(&self, session: &Session) -> Result<()> {
        let tx = self.write()?;
        tx.execute("INSERT INTO sessions(id, engine_id, cwd, profile_name, profile) VALUES (?1,?2,?3,?4,?5)",
            params![session.id, session.engine_id, session.cwd, session.profile_name, serde_json::to_string(&session.profile)?])?;
        tx.execute(
            "INSERT INTO session_details(session_id) VALUES (?1)",
            [&session.id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn get(&self, id: &str) -> Result<Session> {
        let (id, engine_id, cwd, profile_name, profile): (String, String, String, String, String) =
            self.0
                .query_row(
                    "SELECT id, engine_id, cwd, profile_name, profile FROM sessions WHERE id=?1",
                    [id],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                        ))
                    },
                )
                .context("Saved session not found")?;
        Ok(Session {
            id,
            engine_id,
            cwd,
            profile_name,
            profile: serde_json::from_str(&profile)?,
        })
    }

    pub fn list(&self) -> Result<Vec<(String, String, String)>> {
        let mut stmt = self.0.prepare(
            "SELECT id, profile_name, cwd FROM sessions ORDER BY created_at DESC, rowid DESC",
        )?;
        Ok(stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Explicitly updates only allocation on an existing model selection. Keep
    /// the durable session and the audit event in the same transaction.
    pub fn update_allocation(&self, id: &str, profile: Profile) -> Result<Session> {
        profile.validate()?;
        let mut session = self.get(id)?;
        let before = session.profile.clone();
        let mut identity = profile.clone();
        identity.context_tokens = before.context_tokens;
        identity.max_turns = before.max_turns;
        identity.inference = before.inference.clone();
        ensure!(
            serde_json::to_value(&identity)? == serde_json::to_value(&before)?,
            "Allocation recovery cannot change the saved model, provider, endpoint or authentication binding"
        );
        let tx = self.write()?;
        tx.execute(
            "UPDATE sessions SET profile=?1 WHERE id=?2",
            params![serde_json::to_string(&profile)?, id],
        )?;
        let event = serde_json::json!({"type":"allocation_changed","before":{"context_tokens":before.context_tokens,"max_turns":before.max_turns,"inference":before.inference},"after":{"context_tokens":profile.context_tokens,"max_turns":profile.max_turns,"inference":profile.inference},"model_unchanged":true,"scope":"Explicit saved allocation update; next connection records a new allowance"});
        tx.execute(
            "INSERT INTO events(session_id,payload) VALUES(?1,?2)",
            params![id, serde_json::to_string(&event)?],
        )?;
        tx.commit()?;
        session.profile = profile;
        Ok(session)
    }

    /// The folder a conversation belongs to, when the one it was held in goes away.
    pub fn move_to(&self, id: &str, cwd: &Path) -> Result<()> {
        self.0.execute(
            "UPDATE sessions SET cwd=?2 WHERE id=?1",
            params![id, cwd.to_string_lossy()],
        )?;
        Ok(())
    }

    /// The vendor's agent opened a new session for a saved conversation.
    pub fn rebind_engine(&self, id: &str, engine_id: &str) -> Result<()> {
        let changed = self.0.execute(
            "UPDATE sessions SET engine_id=?1 WHERE id=?2",
            params![engine_id, id],
        )?;
        ensure!(changed == 1, "Saved session not found");
        Ok(())
    }

    pub fn append(&self, id: &str, event: &serde_json::Value) -> Result<()> {
        let tx = self.write()?;
        ensure!(
            tx.query_row("SELECT count(*) FROM sessions WHERE id=?1", [id], |r| r
                .get::<_, i64>(0))?
                == 1,
            "Cannot append to an unknown session"
        );
        tx.execute(
            "INSERT INTO events(session_id, payload) VALUES (?1,?2)",
            params![id, serde_json::to_string(event)?],
        )?;
        if event["type"] == "user" {
            let title = title(event["text"].as_str().unwrap_or("New conversation"));
            tx.execute("INSERT INTO session_details(session_id,title) VALUES (?1,?2)
                ON CONFLICT(session_id) DO UPDATE SET title=CASE WHEN title='' THEN excluded.title ELSE title END, updated_at=CURRENT_TIMESTAMP", params![id,title])?;
        } else if event["type"] == "turn_end" || event["type"] == "error" {
            tx.execute(
                "UPDATE session_details SET updated_at=CURRENT_TIMESTAMP WHERE session_id=?1",
                [id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Say which job a conversation belongs to, and take over the job's title.
    pub fn join(&self, id: &str, part: &Part) -> Result<()> {
        use rusqlite::OptionalExtension;
        let tx = self.write()?;
        let job: String = tx
            .query_row(
                "SELECT job FROM session_parts WHERE session_id=?1",
                [&part.of],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_else(|| part.of.clone());
        tx.execute(
            "INSERT OR REPLACE INTO session_parts(session_id,job,part) VALUES (?1,?2,?3)",
            params![id, job, part.name],
        )?;
        let known: Option<String> = match &part.title {
            Some(words) => Some(title(words)),
            None => tx
                .query_row(
                    "SELECT d.title FROM session_details d
                    LEFT JOIN session_parts p ON p.session_id=d.session_id
                    WHERE d.title<>'' AND (d.session_id=?1 OR p.job=?2)
                    ORDER BY d.session_id=?1 DESC, d.updated_at DESC LIMIT 1",
                    [&part.of, &job],
                    |r| r.get(0),
                )
                .optional()?,
        };
        if let Some(known) = known {
            tx.execute(
                "UPDATE session_details SET title=?2 WHERE session_id=?1 AND title=''",
                params![id, known],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Saved conversations, newest first. Of a job with several, only the newest
    /// one that matches, unless `every` is set.
    pub fn summaries(
        &self,
        filter: &str,
        archived: bool,
        every: bool,
    ) -> Result<Vec<SessionSummary>> {
        let mut stmt = self.0.prepare(
            "WITH saved AS (
                SELECT s.id AS id, s.rowid AS place, COALESCE(NULLIF(d.title,''),'New conversation') AS title,
                    s.cwd AS cwd, COALESCE(json_extract(s.profile,'$.model'),s.profile_name) AS model,
                    s.profile_name AS source, COALESCE(d.updated_at,s.created_at) AS updated,
                    COALESCE(d.archived,0) AS archived, COALESCE(p.part,'') AS part,
                    COALESCE(p.job,s.id) AS job
                FROM sessions s LEFT JOIN session_details d ON d.session_id=s.id
                    LEFT JOIN session_parts p ON p.session_id=s.id
                WHERE COALESCE(d.archived,0)=?1
                    AND (?2='' OR instr(lower(COALESCE(d.title,'') || ' ' || s.cwd || ' ' || s.profile),lower(?2)) > 0)),
            ranked AS (
                SELECT *, ROW_NUMBER() OVER (PARTITION BY job ORDER BY updated DESC, place DESC) AS age,
                    COUNT(*) OVER (PARTITION BY job) AS parts FROM saved)
            SELECT id,title,cwd,model,source,updated,archived,part,age=1,parts FROM ranked
            WHERE ?3 OR age=1 ORDER BY updated DESC, place DESC LIMIT 500",
        )?;
        Ok(stmt
            .query_map(params![archived, filter, every], |r| {
                Ok(SessionSummary {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    cwd: r.get(2)?,
                    model: r.get(3)?,
                    source: r.get(4)?,
                    updated: r.get(5)?,
                    archived: r.get(6)?,
                    part: r.get(7)?,
                    latest: r.get(8)?,
                    parts: r.get(9)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn rename(&self, id: &str, title: &str) -> Result<()> {
        self.get(id)?;
        ensure!(
            !title.trim().is_empty() && title.chars().count() <= 120,
            "Use a title between 1 and 120 characters"
        );
        self.0.execute(
            "INSERT INTO session_details(session_id,title) VALUES (?1,?2)
            ON CONFLICT(session_id) DO UPDATE SET title=excluded.title",
            params![id, title.trim()],
        )?;
        Ok(())
    }

    pub fn archive(&self, id: &str, archived: bool) -> Result<()> {
        self.get(id)?;
        self.0.execute(
            "INSERT INTO session_details(session_id,archived) VALUES (?1,?2)
            ON CONFLICT(session_id) DO UPDATE SET archived=excluded.archived",
            params![id, archived],
        )?;
        Ok(())
    }

    /// Archive or restore every conversation of the job this one belongs to.
    pub fn archive_job(&self, id: &str, archived: bool) -> Result<()> {
        let all: Vec<String> = self
            .0
            .prepare(
                "WITH mine AS (SELECT COALESCE((SELECT job FROM session_parts WHERE session_id=?1),?1) AS job)
                SELECT s.id FROM sessions s LEFT JOIN session_parts p ON p.session_id=s.id, mine
                WHERE COALESCE(p.job,s.id)=mine.job",
            )?
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        ensure!(!all.is_empty(), "Saved session not found");
        for id in all {
            self.archive(&id, archived)?;
        }
        Ok(())
    }

    pub fn brief(&self, cwd: &Path) -> Result<String> {
        use rusqlite::OptionalExtension;
        Ok(self
            .0
            .query_row(
                "SELECT body FROM project_briefs WHERE cwd=?1",
                [cwd.to_string_lossy().as_ref()],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_default())
    }

    pub fn save_brief(&self, cwd: &Path, body: &str) -> Result<()> {
        ensure!(
            body.len() <= 16_000,
            "Keep the project brief under 16 KB so it leaves room for your conversation"
        );
        self.0.execute(
            "INSERT INTO project_briefs(cwd,body) VALUES (?1,?2)
            ON CONFLICT(cwd) DO UPDATE SET body=excluded.body,updated_at=CURRENT_TIMESTAMP",
            params![cwd.to_string_lossy(), body],
        )?;
        Ok(())
    }

    pub fn export_files(&self, root: &Path, id: &str) -> Result<std::path::PathBuf> {
        use std::io::Write;
        let session = self.get(id)?;
        let directory =
            root.join("exports")
                .join(format!("{}-{}", id, uuid::Uuid::new_v4().simple()));
        crate::config::private_dir(&directory)?;
        let mut raw = std::fs::File::create(directory.join("events.jsonl"))?;
        let mut report = std::fs::File::create(directory.join("conversation.md"))?;
        writeln!(
            raw,
            "{}",
            serde_json::json!({"type":"session","session":session})
        )?;
        writeln!(
            report,
            "# Alt conversation\n\nProject: {}\n\nModel: {}\n",
            session.cwd, session.profile.model
        )?;
        self.visit_history(id, |event| {
            writeln!(raw, "{event}")?;
            match event["type"].as_str() {
                Some("user") => writeln!(
                    report,
                    "\n\n## You\n\n{}\n\n## Assistant\n",
                    event["text"].as_str().unwrap_or("")
                )?,
                Some("update") => {
                    if let Some(text) = crate::engine::update_text(&event["data"]) {
                        write!(report, "{text}")?;
                    }
                }
                Some("error") => {
                    writeln!(report, "\nError: {}", event["text"].as_str().unwrap_or(""))?
                }
                _ => {}
            }
            Ok(())
        })?;
        raw.sync_all()?;
        report.sync_all()?;
        Ok(directory)
    }

    pub fn history(&self, id: &str) -> Result<Vec<serde_json::Value>> {
        let mut events = Vec::new();
        self.visit_history(id, |event| {
            events.push(event);
            Ok(())
        })?;
        Ok(events)
    }

    /// A bounded tail for interactive recovery. Complete evidence stays in SQLite
    /// and remains available through the streaming export.
    pub fn recent_history(&self, id: &str) -> Result<Vec<serde_json::Value>> {
        self.get(id)?;
        let mut stmt = self.0.prepare(
            "SELECT payload FROM events WHERE session_id=?1 ORDER BY seq DESC LIMIT 600",
        )?;
        let mut events = Vec::new();
        let mut bytes = 0;
        for row in stmt.query_map([id], |row| row.get::<_, String>(0))? {
            let row = row?;
            bytes += row.len();
            if bytes > 4 * 1024 * 1024 {
                break;
            }
            events.push(serde_json::from_str(&row)?);
        }
        events.reverse();
        Ok(events)
    }

    /// Stream rows so displaying/exporting long sessions need not load the full
    /// evidence database into memory.
    pub fn visit_history(
        &self,
        id: &str,
        mut visit: impl FnMut(serde_json::Value) -> Result<()>,
    ) -> Result<()> {
        self.get(id)?;
        let mut stmt = self
            .0
            .prepare("SELECT payload FROM events WHERE session_id=?1 ORDER BY seq")?;
        let rows = stmt.query_map([id], |row| row.get::<_, String>(0))?;
        for row in rows {
            visit(serde_json::from_str(&row?)?)?;
        }
        Ok(())
    }
}

const HISTORY_LINE_LIMIT: usize = 16 * 1024 * 1024;

impl Store {
    /// User-selected archived conversations only; write a compressed recovery
    /// archive before deleting any rows. A transaction protects concurrent updates.
    pub fn retain_archived(
        &mut self,
        root: &Path,
        days: u64,
        apply: bool,
    ) -> Result<serde_json::Value> {
        use std::io::Write;
        ensure!(days >= 1, "Keep at least one day of conversation history");
        let tx = self
            .0
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let rows:Vec<(String,String)>=tx.prepare("SELECT s.id,d.title FROM sessions s JOIN session_details d ON d.session_id=s.id WHERE d.archived=1 AND d.updated_at < datetime('now',?1) ORDER BY d.updated_at")?.query_map([format!("-{days} days")],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        let mut archived = Vec::new();
        for (id, title) in &rows {
            if !apply {
                continue;
            }
            let session: Session = tx.query_row(
                "SELECT id,engine_id,cwd,profile_name,profile FROM sessions WHERE id=?1",
                [id],
                |r| {
                    let raw: String = r.get(4)?;
                    Ok(Session {
                        id: r.get(0)?,
                        engine_id: r.get(1)?,
                        cwd: r.get(2)?,
                        profile_name: r.get(3)?,
                        profile: serde_json::from_str(&raw).map_err(|e| {
                            rusqlite::Error::FromSqlConversionFailure(
                                4,
                                rusqlite::types::Type::Text,
                                Box::new(e),
                            )
                        })?,
                    })
                },
            )?;
            let folder = root.join("history-archives");
            crate::config::private_dir(&folder)?;
            let temp = tempfile::NamedTempFile::new_in(&folder)?;
            let mut output = flate2::write::GzEncoder::new(temp, flate2::Compression::default());
            let header =
                serde_json::json!({"format":1,"session":session,"title":title}).to_string();
            ensure!(
                header.len() < HISTORY_LINE_LIMIT,
                "Conversation metadata exceeds the restorable archive limit; original retained"
            );
            writeln!(output, "{header}")?;
            let mut statement =
                tx.prepare("SELECT payload FROM events WHERE session_id=?1 ORDER BY seq")?;
            let mut bytes = header.len() + 1;
            for row in statement.query_map([id], |r| r.get::<_, String>(0))? {
                let line = row?;
                ensure!(
                    line.len() < HISTORY_LINE_LIMIT,
                    "Conversation event exceeds the restorable archive limit; original retained"
                );
                bytes += line.len() + 1;
                ensure!(
                    bytes <= 512 * 1024 * 1024,
                    "Conversation exceeds archive limit; export it explicitly before retention"
                );
                writeln!(output, "{line}")?;
            }
            let temp = output.finish()?;
            temp.as_file().sync_all()?;
            let path = folder.join(format!(
                "{}-{}.jsonl.gz",
                crate::project::digest(id.as_bytes()),
                uuid::Uuid::new_v4()
            ));
            temp.persist_noclobber(&path).map_err(|e| e.error)?;
            std::fs::File::open(&folder)?.sync_all()?;
            archived.push(path);
        }
        if apply {
            for (id, _) in &rows {
                tx.execute("DELETE FROM events WHERE session_id=?1", [id])?;
                tx.execute("DELETE FROM session_details WHERE session_id=?1", [id])?;
                tx.execute("DELETE FROM session_parts WHERE session_id=?1", [id])?;
                tx.execute("DELETE FROM sessions WHERE id=?1", [id])?;
            }
        }
        tx.commit()?;
        let compacted = apply
            && self
                .0
                .execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;")
                .is_ok();
        Ok(
            serde_json::json!({"applied":apply,"keep_days":days,"conversations":rows,"recovery_archives":archived,"database_compacted":compacted,"preserved":"Unarchived and recent conversations, project briefs/checkpoints and model files"}),
        )
    }
    pub fn restore_history(&mut self, path: &Path) -> Result<String> {
        use std::io::{BufRead, Read};
        let mut reader =
            std::io::BufReader::new(flate2::read::GzDecoder::new(std::fs::File::open(path)?));
        let read_line = |reader: &mut std::io::BufReader<
            flate2::read::GzDecoder<std::fs::File>,
        >|
         -> Result<String> {
            let mut line = String::new();
            reader
                .take(HISTORY_LINE_LIMIT as u64 + 1)
                .read_line(&mut line)?;
            ensure!(
                line.len() <= HISTORY_LINE_LIMIT,
                "Conversation archive line too large"
            );
            Ok(line)
        };
        let first_line = read_line(&mut reader)?;
        let mut bytes = first_line.len();
        let header: serde_json::Value = serde_json::from_str(&first_line)?;
        ensure!(header["format"] == 1, "Unsupported conversation archive");
        let session: Session = serde_json::from_value(header["session"].clone())?;
        let tx = self.0.transaction()?;
        let exists: u64 = tx.query_row(
            "SELECT count(*) FROM sessions WHERE id=?1",
            [&session.id],
            |r| r.get(0),
        )?;
        ensure!(
            exists == 0,
            "Conversation already exists; restore never overwrites history"
        );
        tx.execute(
            "INSERT INTO sessions(id,engine_id,cwd,profile_name,profile) VALUES(?1,?2,?3,?4,?5)",
            params![
                session.id,
                session.engine_id,
                session.cwd,
                session.profile_name,
                serde_json::to_string(&session.profile)?
            ],
        )?;
        tx.execute(
            "INSERT INTO session_details(session_id,title,archived) VALUES(?1,?2,1)",
            params![session.id, header["title"].as_str().unwrap_or("")],
        )?;
        loop {
            let line = read_line(&mut reader)?;
            if line.is_empty() {
                break;
            }
            bytes += line.len();
            ensure!(bytes <= 512 * 1024 * 1024, "Conversation archive too large");
            let value: serde_json::Value = serde_json::from_str(&line)?;
            tx.execute(
                "INSERT INTO events(session_id,payload) VALUES(?1,?2)",
                params![session.id, value.to_string()],
            )?;
        }
        tx.commit()?;
        Ok(session.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_of_several_conversations_is_listed_once() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let agent = crate::agents::find(dir.path(), "claude").unwrap();
        let start = |id: &str, part: Option<Part>| {
            store
                .create(&Session {
                    id: id.into(),
                    engine_id: "e".into(),
                    cwd: "/tmp".into(),
                    profile_name: id.into(),
                    profile: Profile::agent(&agent, None),
                })
                .unwrap();
            if let Some(part) = part {
                store.join(id, &part).unwrap();
            }
        };
        let say = |id: &str, text: &str| {
            store
                .append(id, &serde_json::json!({"type":"user","text":text}))
                .unwrap()
        };
        let list = |every| -> Vec<(String, String, String, usize)> {
            let rows = store.summaries("", false, every).unwrap();
            assert_eq!(rows.iter().filter(|r| r.latest).count(), 2);
            rows.into_iter()
                .map(|r| (r.id, r.title, r.part, r.parts))
                .collect()
        };
        let row = |id: &str, title: &str, part: &str, parts| {
            (id.to_owned(), title.to_owned(), part.to_owned(), parts)
        };
        start("alone", None);
        say("alone", "What is this?");
        // A conversation, a relay that carries it on, and a move to another source.
        start("talk", None);
        say("talk", "Add search");
        let step = |of: &str, title: Option<&str>, name: &str| {
            Some(Part {
                of: of.into(),
                title: title.map(str::to_owned),
                name: name.into(),
            })
        };
        start("plan", step("talk", Some("Add a filter"), "plan"));
        say("plan", "Plan this, and change nothing yet: Add a filter");
        start("moved", step("plan", None, ""));
        assert_eq!(
            list(false),
            [
                row("moved", "Add a filter", "", 3),
                row("alone", "What is this?", "", 1)
            ]
        );
        assert_eq!(
            list(true),
            [
                row("moved", "Add a filter", "", 3),
                row("plan", "Add a filter", "plan", 3),
                row("talk", "Add search", "", 3),
                row("alone", "What is this?", "", 1),
            ]
        );
        // A search finds an earlier part by its own words.
        let found = store.summaries("add search", false, false).unwrap();
        assert_eq!(found[0].id, "talk");
        // Putting the job away takes every part along.
        store.archive_job("moved", true).unwrap();
        let ids = |archived| -> Vec<String> {
            let rows = store.summaries("", archived, true).unwrap();
            rows.into_iter().map(|r| r.id).collect()
        };
        assert_eq!(ids(false), ["alone"]);
        assert_eq!(ids(true).len(), 3);
        store.archive_job("talk", false).unwrap();
        assert_eq!(ids(false).len(), 4);
        // An older Alt can still open it.
        let version: i64 = store
            .0
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, 1);
    }

    #[test]
    fn appends_skip_the_per_commit_fsync() {
        let dir = tempfile::tempdir().unwrap();
        let store = super::Store::open(dir.path()).unwrap();
        let sync: i64 = store
            .0
            .pragma_query_value(None, "synchronous", |r| r.get(0))
            .unwrap();
        assert_eq!(sync, 1, "NORMAL: one fsync per append made streaming lag");
    }
}

#[cfg(test)]
mod concurrency {
    use super::*;
    #[test]
    fn several_workspaces_can_record_at_the_same_time() {
        let dir = tempfile::tempdir().unwrap();
        let agent = crate::agents::find(dir.path(), "claude").unwrap();
        std::thread::scope(|scope| {
            for worker in 0..4 {
                let (root, agent) = (dir.path(), &agent);
                scope.spawn(move || {
                    for turn in 0..8 {
                        // Opening and closing is part of the race.
                        let store = Store::open(root).unwrap();
                        let id = format!("{worker}-{turn}");
                        store
                            .create(&Session {
                                id: id.clone(),
                                engine_id: id.clone(),
                                cwd: "/".into(),
                                profile_name: "p".into(),
                                profile: Profile::agent(agent, None),
                            })
                            .unwrap();
                        for n in 0..10 {
                            let event = serde_json::json!({"type":"user","text":n.to_string()});
                            store.append(&id, &event).unwrap();
                        }
                    }
                });
            }
        });
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.list().unwrap().len(), 32);
        assert_eq!(store.recent_history("3-7").unwrap().len(), 10);
    }
}
