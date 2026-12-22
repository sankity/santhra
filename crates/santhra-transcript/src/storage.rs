use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::domain::{
    Bookmark, Segment, SegmentStatus, TranscriptSegment, TranscriptSession, TranslationStatus,
};
use anyhow::{Context, Result, bail};
use rusqlite::types::Value;
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, TransactionBehavior, params, params_from_iter,
};

const SCHEMA_VERSION: i64 = 3;
/// Permanent SQLite `PRAGMA application_id` ("SNTH" in ASCII).
const APPLICATION_ID: i32 = 0x534E_5448;

const SCHEMA_V1: &str = "
CREATE TABLE sessions (
  id              INTEGER PRIMARY KEY AUTOINCREMENT,
  title           TEXT    NOT NULL,
  created_at_ms   INTEGER NOT NULL,
  updated_at_ms   INTEGER NOT NULL,
  ended_at_ms     INTEGER,
  source_language TEXT,
  target_language TEXT,
  model_id        TEXT    NOT NULL,
  source_id       TEXT    NOT NULL
);

CREATE TABLE speakers (
  id           INTEGER PRIMARY KEY AUTOINCREMENT,
  session_id   INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  label        TEXT    NOT NULL,
  display_name TEXT
);

CREATE TABLE transcript_segments (
  id                 INTEGER PRIMARY KEY AUTOINCREMENT,
  session_id         INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  source_text        TEXT    NOT NULL,
  translated_text    TEXT,
  source_language    TEXT,
  target_language    TEXT,
  start_ms           INTEGER NOT NULL,
  end_ms             INTEGER,
  speaker_id         INTEGER REFERENCES speakers(id) ON DELETE SET NULL,
  status             INTEGER NOT NULL,
  confidence         REAL,
  translation_status INTEGER NOT NULL DEFAULT 0,
  updated_at_ms      INTEGER NOT NULL,
  revision           INTEGER NOT NULL DEFAULT 1
);

CREATE INDEX transcript_segments_by_session ON transcript_segments(session_id, start_ms);
";

const SCHEMA_V2: &str = "
CREATE VIRTUAL TABLE transcript_fts USING fts5(
  source_text, translated_text,
  content='transcript_segments', content_rowid='id',
  tokenize='trigram'
);

CREATE TRIGGER transcript_segments_ai AFTER INSERT ON transcript_segments BEGIN
  INSERT INTO transcript_fts(rowid, source_text, translated_text)
  VALUES (new.id, new.source_text, new.translated_text);
END;

CREATE TRIGGER transcript_segments_ad AFTER DELETE ON transcript_segments BEGIN
  INSERT INTO transcript_fts(transcript_fts, rowid, source_text, translated_text)
  VALUES ('delete', old.id, old.source_text, old.translated_text);
END;

CREATE TRIGGER transcript_segments_au AFTER UPDATE ON transcript_segments BEGIN
  INSERT INTO transcript_fts(transcript_fts, rowid, source_text, translated_text)
  VALUES ('delete', old.id, old.source_text, old.translated_text);
  INSERT INTO transcript_fts(rowid, source_text, translated_text)
  VALUES (new.id, new.source_text, new.translated_text);
END;

INSERT INTO transcript_fts(transcript_fts) VALUES('rebuild');
";

const SCHEMA_V3: &str = "
ALTER TABLE sessions ADD COLUMN notes TEXT NOT NULL DEFAULT '';

CREATE TABLE bookmarks (
  id            INTEGER PRIMARY KEY AUTOINCREMENT,
  session_id    INTEGER NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  segment_id    INTEGER NOT NULL REFERENCES transcript_segments(id) ON DELETE CASCADE,
  created_at_ms INTEGER NOT NULL,
  UNIQUE (session_id, segment_id)
);

CREATE INDEX bookmarks_by_session ON bookmarks(session_id, created_at_ms);
";

#[derive(Clone, Debug, Default)]
pub struct SessionQuery {
    pub search: Option<String>,
    pub language: Option<String>,
    pub from_ms: Option<i64>,
    pub to_ms: Option<i64>,
    pub limit: u32,
}

pub fn db_path() -> PathBuf {
    santhra_models::data_root().join("santhra.db")
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

enum Command {
    CreateSession {
        title: String,
        model_id: String,
        source_id: String,
        language: Option<String>,
        reply: Sender<Result<TranscriptSession>>,
    },
    AppendFinal {
        session_id: i64,
        segment: Segment,
        reply: Sender<Result<i64>>,
    },
    EndSession {
        session_id: i64,
        ended_at_ms: i64,
        reply: Sender<Result<()>>,
    },
    RenameSession {
        session_id: i64,
        title: String,
        reply: Sender<Result<()>>,
    },
    DeleteSession {
        session_id: i64,
        reply: Sender<Result<()>>,
    },
    UpdateSegmentText {
        segment_id: i64,
        text: String,
        reply: Sender<Result<()>>,
    },
    SetSegmentTranslation {
        segment_id: i64,
        text: String,
        reply: Sender<Result<()>>,
    },
    SetSessionNotes {
        session_id: i64,
        notes: String,
        reply: Sender<Result<()>>,
    },
    SetSessionTargetLanguage {
        session_id: i64,
        target_language: String,
        reply: Sender<Result<()>>,
    },
    AddBookmark {
        session_id: i64,
        segment_id: i64,
        reply: Sender<Result<()>>,
    },
    RemoveBookmark {
        session_id: i64,
        segment_id: i64,
        reply: Sender<Result<()>>,
    },
    RecoverInterrupted {
        reply: Sender<Result<usize>>,
    },
    Backup {
        path: PathBuf,
        reply: Sender<Result<()>>,
    },
    Shutdown,
}

pub struct Storage {
    path: PathBuf,
    tx: Sender<Command>,
    writer: Option<JoinHandle<()>>,
}

impl Storage {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        #[cfg(unix)]
        enforce_private_permissions(path)?;

        let mut conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA busy_timeout=5000;
             PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA foreign_keys=ON;",
        )?;
        migrate(&mut conn)?;
        #[cfg(unix)]
        enforce_private_sidecar_permissions(path);

        let (tx, rx) = mpsc::channel();
        let writer = thread::Builder::new()
            .name("santhra-storage".into())
            .spawn(move || run_writer(conn, rx))?;
        Ok(Self {
            path: path.to_path_buf(),
            tx,
            writer: Some(writer),
        })
    }

    pub fn open_default() -> Result<Self> {
        Self::open(&db_path())
    }

    fn call<T>(&self, build: impl FnOnce(Sender<Result<T>>) -> Command) -> Result<T> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(build(reply))
            .context("transcript writer is gone")?;
        rx.recv()
            .context("transcript writer stopped without a result")?
    }

    pub fn create_session(
        &self,
        title: &str,
        model_id: &str,
        source_id: &str,
        language: Option<String>,
    ) -> Result<TranscriptSession> {
        self.call(|reply| Command::CreateSession {
            title: title.to_owned(),
            model_id: model_id.to_owned(),
            source_id: source_id.to_owned(),
            language,
            reply,
        })
    }

    pub fn append_final(&self, session_id: i64, segment: &Segment) -> Result<i64> {
        self.call(|reply| Command::AppendFinal {
            session_id,
            segment: segment.clone(),
            reply,
        })
    }

    pub fn end_session(&self, session_id: i64, ended_at_ms: i64) -> Result<()> {
        self.call(|reply| Command::EndSession {
            session_id,
            ended_at_ms,
            reply,
        })
    }

    pub fn rename_session(&self, session_id: i64, title: &str) -> Result<()> {
        self.call(|reply| Command::RenameSession {
            session_id,
            title: title.to_owned(),
            reply,
        })
    }

    pub fn delete_session(&self, session_id: i64) -> Result<()> {
        self.call(|reply| Command::DeleteSession { session_id, reply })
    }

    pub fn update_segment_text(&self, segment_id: i64, text: &str) -> Result<()> {
        self.call(|reply| Command::UpdateSegmentText {
            segment_id,
            text: text.to_owned(),
            reply,
        })
    }

    pub fn set_segment_translation(&self, segment_id: i64, text: &str) -> Result<()> {
        self.call(|reply| Command::SetSegmentTranslation {
            segment_id,
            text: text.to_owned(),
            reply,
        })
    }

    pub fn set_session_notes(&self, session_id: i64, notes: &str) -> Result<()> {
        self.call(|reply| Command::SetSessionNotes {
            session_id,
            notes: notes.to_owned(),
            reply,
        })
    }

    pub fn set_session_target_language(
        &self,
        session_id: i64,
        target_language: &str,
    ) -> Result<()> {
        self.call(|reply| Command::SetSessionTargetLanguage {
            session_id,
            target_language: target_language.to_owned(),
            reply,
        })
    }

    pub fn add_bookmark(&self, session_id: i64, segment_id: i64) -> Result<()> {
        self.call(|reply| Command::AddBookmark {
            session_id,
            segment_id,
            reply,
        })
    }

    pub fn remove_bookmark(&self, session_id: i64, segment_id: i64) -> Result<()> {
        self.call(|reply| Command::RemoveBookmark {
            session_id,
            segment_id,
            reply,
        })
    }

    pub fn recover_interrupted(&self) -> Result<usize> {
        self.call(|reply| Command::RecoverInterrupted { reply })
    }

    pub fn backup_to(&self, path: &Path) -> Result<()> {
        self.call(|reply| Command::Backup {
            path: path.to_path_buf(),
            reply,
        })
    }

    fn reader(&self) -> Result<Connection> {
        Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .context("open transcript database for reading")
    }

    pub fn session(&self, id: i64) -> Result<Option<TranscriptSession>> {
        let conn = self.reader()?;
        conn.query_row(
            "SELECT id, title, created_at_ms, updated_at_ms, ended_at_ms,
                    source_language, target_language, model_id, source_id, notes
             FROM sessions WHERE id = ?1",
            params![id],
            session_from_row,
        )
        .optional()
        .context("read session")
    }

    pub fn sessions(&self, limit: u32) -> Result<Vec<TranscriptSession>> {
        let conn = self.reader()?;
        let mut stmt = conn.prepare(
            "SELECT id, title, created_at_ms, updated_at_ms, ended_at_ms,
                    source_language, target_language, model_id, source_id, notes
             FROM sessions ORDER BY updated_at_ms DESC, id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit], session_from_row)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .context("list sessions")
    }

    pub fn find_sessions(&self, query: &SessionQuery) -> Result<Vec<TranscriptSession>> {
        let conn = self.reader()?;
        let search = query.search.as_deref().filter(|s| !s.is_empty());
        let like_term = search.map(|s| format!("%{}%", escape_like(s)));
        let fts_term = search
            .filter(|s| s.chars().count() >= 3)
            .map(|s| format!("\"{}\"", s.replace('"', "\"\"")));

        let search_clause = if fts_term.is_some() {
            "AND (s.title LIKE ?5 ESCAPE '\\'
                 OR s.id IN (SELECT rowid FROM transcript_fts WHERE transcript_fts MATCH ?6)
                 OR s.id IN (SELECT session_id FROM transcript_segments
                             WHERE source_text LIKE ?5 ESCAPE '\\'))"
        } else if like_term.is_some() {
            "AND (s.title LIKE ?5 ESCAPE '\\'
                 OR s.id IN (SELECT session_id FROM transcript_segments
                             WHERE source_text LIKE ?5 ESCAPE '\\'))"
        } else {
            ""
        };
        let sql = format!(
            "SELECT s.id, s.title, s.created_at_ms, s.updated_at_ms, s.ended_at_ms,
                    s.source_language, s.target_language, s.model_id, s.source_id, s.notes
             FROM sessions s
             WHERE (?1 IS NULL OR s.source_language = ?1)
               AND (?2 IS NULL OR s.updated_at_ms >= ?2)
               AND (?3 IS NULL OR s.updated_at_ms < ?3)
               {search_clause}
             ORDER BY s.updated_at_ms DESC, s.id DESC LIMIT ?4"
        );
        let mut values = vec![
            query
                .language
                .as_deref()
                .map(|s| Value::Text(s.to_owned()))
                .unwrap_or(Value::Null),
            query.from_ms.map(Value::Integer).unwrap_or(Value::Null),
            query.to_ms.map(Value::Integer).unwrap_or(Value::Null),
            Value::Integer(if query.limit == 0 { 200 } else { query.limit } as i64),
        ];
        if let Some(term) = like_term {
            values.push(Value::Text(term));
        }
        if let Some(term) = fts_term {
            values.push(Value::Text(term));
        }
        let mut stmt = conn.prepare(&sql)?;
        stmt.query_map(params_from_iter(values), session_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .context("search sessions")
    }

    pub fn segments(&self, session_id: i64) -> Result<Vec<TranscriptSegment>> {
        let conn = self.reader()?;
        let mut stmt = conn.prepare(
            "SELECT id, session_id, source_text, translated_text, source_language,
                    target_language, start_ms, end_ms, speaker_id, status, confidence,
                    translation_status, updated_at_ms, revision
             FROM transcript_segments WHERE session_id = ?1
             ORDER BY start_ms, id",
        )?;
        let rows = stmt.query_map(params![session_id], segment_from_row)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .context("read transcript segments")
    }

    pub fn bookmarks(&self, session_id: i64) -> Result<Vec<Bookmark>> {
        let conn = self.reader()?;
        let mut stmt = conn.prepare(
            "SELECT id, session_id, segment_id, created_at_ms
             FROM bookmarks WHERE session_id = ?1 ORDER BY created_at_ms, id",
        )?;
        let rows = stmt.query_map(params![session_id], |row| {
            Ok(Bookmark {
                id: row.get(0)?,
                session_id: row.get(1)?,
                segment_id: row.get(2)?,
                created_at_ms: row.get(3)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .context("read bookmarks")
    }
}

impl Drop for Storage {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

#[cfg(unix)]
fn enforce_private_permissions(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .with_context(|| format!("set 0600 permissions on {}", path.display()))
}

#[cfg(unix)]
fn enforce_private_sidecar_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    for suffix in ["-wal", "-shm"] {
        let mut os = path.as_os_str().to_os_string();
        os.push(suffix);
        let sidecar = PathBuf::from(os);
        if sidecar.exists() {
            let _ = fs::set_permissions(&sidecar, fs::Permissions::from_mode(0o600));
        }
    }
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let app_id: i32 = conn.pragma_query_value(None, "application_id", |row| row.get(0))?;
    if app_id != 0 && app_id != APPLICATION_ID {
        bail!(
            "database application_id 0x{app_id:08X} does not belong to Santhra (expected 0x{APPLICATION_ID:08X})"
        );
    }

    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version > SCHEMA_VERSION {
        bail!("database schema v{version} is newer than this build (v{SCHEMA_VERSION})");
    }

    if version < SCHEMA_VERSION || app_id == 0 {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if version < 1 {
            tx.execute_batch(SCHEMA_V1).context("create schema v1")?;
        }
        if version < 2 {
            tx.execute_batch(SCHEMA_V2)
                .context("upgrade to schema v2")?;
        }
        if version < 3 {
            tx.execute_batch(SCHEMA_V3)
                .context("upgrade to schema v3")?;
        }
        tx.pragma_update(None, "application_id", APPLICATION_ID)?;
        if version < SCHEMA_VERSION {
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        tx.commit()?;
    }
    Ok(())
}

fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn run_writer(mut conn: Connection, rx: Receiver<Command>) {
    for command in rx {
        match command {
            Command::CreateSession {
                title,
                model_id,
                source_id,
                language,
                reply,
            } => {
                let result = insert_session(&conn, &title, &model_id, &source_id, language);
                let _ = reply.send(result);
            }
            Command::AppendFinal {
                session_id,
                segment,
                reply,
            } => {
                let result = insert_final(&mut conn, session_id, &segment);
                let _ = reply.send(result);
            }
            Command::EndSession {
                session_id,
                ended_at_ms,
                reply,
            } => {
                let result = conn
                    .execute(
                        "UPDATE sessions SET ended_at_ms = ?1, updated_at_ms = ?1 WHERE id = ?2",
                        params![ended_at_ms, session_id],
                    )
                    .map(|_| ())
                    .context("end session");
                let _ = reply.send(result);
            }
            Command::RenameSession {
                session_id,
                title,
                reply,
            } => {
                let result = conn
                    .execute(
                        "UPDATE sessions SET title = ?1, updated_at_ms = ?2 WHERE id = ?3",
                        params![title, now_ms(), session_id],
                    )
                    .map(|_| ())
                    .context("rename session");
                let _ = reply.send(result);
            }
            Command::DeleteSession { session_id, reply } => {
                let result = conn
                    .execute("DELETE FROM sessions WHERE id = ?1", params![session_id])
                    .map(|_| ())
                    .context("delete session");
                let _ = reply.send(result);
            }
            Command::UpdateSegmentText {
                segment_id,
                text,
                reply,
            } => {
                let result = conn
                    .execute(
                        "UPDATE transcript_segments
                         SET source_text = ?1, updated_at_ms = ?2, revision = revision + 1
                         WHERE id = ?3",
                        params![text, now_ms(), segment_id],
                    )
                    .map(|_| ())
                    .context("update transcript segment");
                let _ = reply.send(result);
            }
            Command::SetSegmentTranslation {
                segment_id,
                text,
                reply,
            } => {
                let result = conn
                    .execute(
                        "UPDATE transcript_segments
                         SET translated_text = ?1, translation_status = ?2, updated_at_ms = ?3
                         WHERE id = ?4",
                        params![
                            text,
                            encode_translation(TranslationStatus::Completed),
                            now_ms(),
                            segment_id
                        ],
                    )
                    .map(|_| ())
                    .context("set segment translation");
                let _ = reply.send(result);
            }
            Command::SetSessionNotes {
                session_id,
                notes,
                reply,
            } => {
                let result = conn
                    .execute(
                        "UPDATE sessions SET notes = ?1, updated_at_ms = ?2 WHERE id = ?3",
                        params![notes, now_ms(), session_id],
                    )
                    .map(|_| ())
                    .context("set session notes");
                let _ = reply.send(result);
            }
            Command::SetSessionTargetLanguage {
                session_id,
                target_language,
                reply,
            } => {
                let result = conn
                    .execute(
                        "UPDATE sessions SET target_language = ?1, updated_at_ms = ?2 WHERE id = ?3",
                        params![target_language, now_ms(), session_id],
                    )
                    .map(|_| ())
                    .context("set session target language");
                let _ = reply.send(result);
            }
            Command::AddBookmark {
                session_id,
                segment_id,
                reply,
            } => {
                let result = conn
                    .execute(
                        "INSERT OR IGNORE INTO bookmarks (session_id, segment_id, created_at_ms)
                         VALUES (?1, ?2, ?3)",
                        params![session_id, segment_id, now_ms()],
                    )
                    .map(|_| ())
                    .context("add bookmark");
                let _ = reply.send(result);
            }
            Command::RemoveBookmark {
                session_id,
                segment_id,
                reply,
            } => {
                let result = conn
                    .execute(
                        "DELETE FROM bookmarks WHERE session_id = ?1 AND segment_id = ?2",
                        params![session_id, segment_id],
                    )
                    .map(|_| ())
                    .context("remove bookmark");
                let _ = reply.send(result);
            }
            Command::RecoverInterrupted { reply } => {
                let result = conn
                    .execute(
                        "UPDATE sessions SET ended_at_ms = updated_at_ms WHERE ended_at_ms IS NULL",
                        [],
                    )
                    .context("recover interrupted sessions");
                let _ = reply.send(result);
            }
            Command::Backup { path, reply } => {
                let result = conn
                    .execute("VACUUM INTO ?1", params![path.to_string_lossy()])
                    .map(|_| ())
                    .context("back up transcript database");
                let _ = reply.send(result);
            }
            Command::Shutdown => break,
        }
    }
}

fn insert_session(
    conn: &Connection,
    title: &str,
    model_id: &str,
    source_id: &str,
    language: Option<String>,
) -> Result<TranscriptSession> {
    let now = now_ms();
    conn.execute(
        "INSERT INTO sessions (title, created_at_ms, updated_at_ms, ended_at_ms,
                                source_language, target_language, model_id, source_id)
         VALUES (?1, ?2, ?2, NULL, ?3, NULL, ?4, ?5)",
        params![title, now, language, model_id, source_id],
    )
    .context("create session")?;
    Ok(TranscriptSession {
        id: conn.last_insert_rowid(),
        title: title.to_owned(),
        created_at_ms: now,
        updated_at_ms: now,
        ended_at_ms: None,
        source_language: language,
        target_language: None,
        model_id: model_id.to_owned(),
        source_id: source_id.to_owned(),
        notes: String::new(),
    })
}

fn insert_final(conn: &mut Connection, session_id: i64, segment: &Segment) -> Result<i64> {
    let now = now_ms();
    let row = TranscriptSegment::from_segment(session_id, 0, segment, now);
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO transcript_segments (session_id, source_text, translated_text,
                source_language, target_language, start_ms, end_ms, speaker_id,
                status, confidence, translation_status, updated_at_ms, revision)
         VALUES (?1, ?2, NULL, NULL, NULL, ?3, ?4, NULL, ?5, ?6, ?7, ?8, ?9)",
        params![
            session_id,
            row.source_text,
            row.start_ms,
            row.end_ms,
            encode_status(row.status),
            row.confidence,
            encode_translation(row.translation_status),
            now,
            row.revision,
        ],
    )
    .context("append transcript segment")?;
    let id = tx.last_insert_rowid();
    tx.execute(
        "UPDATE sessions SET updated_at_ms = ?1 WHERE id = ?2",
        params![now, session_id],
    )
    .context("touch session")?;
    tx.commit()?;
    Ok(id)
}

fn encode_status(status: SegmentStatus) -> i64 {
    match status {
        SegmentStatus::Partial => 0,
        SegmentStatus::Final => 1,
    }
}

fn decode_status(code: i64) -> SegmentStatus {
    match code {
        0 => SegmentStatus::Partial,
        _ => SegmentStatus::Final,
    }
}

fn encode_translation(status: TranslationStatus) -> i64 {
    match status {
        TranslationStatus::NotRequested => 0,
        TranslationStatus::Pending => 1,
        TranslationStatus::Completed => 2,
        TranslationStatus::Failed => 3,
    }
}

fn decode_translation(code: i64) -> TranslationStatus {
    match code {
        1 => TranslationStatus::Pending,
        2 => TranslationStatus::Completed,
        3 => TranslationStatus::Failed,
        _ => TranslationStatus::NotRequested,
    }
}

fn session_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TranscriptSession> {
    Ok(TranscriptSession {
        id: row.get(0)?,
        title: row.get(1)?,
        created_at_ms: row.get(2)?,
        updated_at_ms: row.get(3)?,
        ended_at_ms: row.get(4)?,
        source_language: row.get(5)?,
        target_language: row.get(6)?,
        model_id: row.get(7)?,
        source_id: row.get(8)?,
        notes: row.get(9)?,
    })
}

fn segment_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TranscriptSegment> {
    Ok(TranscriptSegment {
        id: row.get(0)?,
        session_id: row.get(1)?,
        source_text: row.get(2)?,
        translated_text: row.get(3)?,
        source_language: row.get(4)?,
        target_language: row.get(5)?,
        start_ms: row.get(6)?,
        end_ms: row.get(7)?,
        speaker_id: row.get(8)?,
        status: decode_status(row.get::<_, i64>(9)?),
        confidence: row.get(10)?,
        translation_status: decode_translation(row.get::<_, i64>(11)?),
        updated_at_ms: row.get(12)?,
        revision: row.get(13)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(text: &str, start_ms: u64, end_ms: Option<u64>) -> Segment {
        Segment {
            text: text.into(),
            start_ms,
            end_ms,
            status: SegmentStatus::Final,
            confidence: Some(0.5),
        }
    }

    fn temp_db() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("santhra.db");
        (dir, path)
    }

    #[test]
    fn round_trip_session_and_segments() {
        let (_dir, path) = temp_db();
        let storage = Storage::open(&path).unwrap();
        let session = storage
            .create_session("A tab", "zipformer-en-20m", "app:7", Some("en".into()))
            .unwrap();
        assert_eq!(session.title, "A tab");
        assert_eq!(session.source_language.as_deref(), Some("en"));
        assert_eq!(session.ended_at_ms, None);

        let first = storage
            .append_final(session.id, &segment("hello", 100, Some(900)))
            .unwrap();
        let second = storage
            .append_final(session.id, &segment("world", 900, None))
            .unwrap();
        assert!(first > 0 && second > first);

        let rows = storage.segments(session.id).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].source_text, "hello");
        assert_eq!(rows[0].start_ms, 100);
        assert_eq!(rows[0].end_ms, Some(900));
        assert_eq!(rows[0].status, SegmentStatus::Final);
        assert_eq!(rows[0].confidence, Some(0.5));
        assert_eq!(rows[1].source_text, "world");
        assert_eq!(rows[1].end_ms, None);
        assert_eq!(rows[1].translation_status, TranslationStatus::NotRequested);

        let listed = storage.sessions(10).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, session.id);
        assert!(listed[0].updated_at_ms >= session.updated_at_ms);
    }

    #[test]
    fn delete_session_cascades_to_segments() {
        let (_dir, path) = temp_db();
        let storage = Storage::open(&path).unwrap();
        let session = storage.create_session("s", "m", "default", None).unwrap();
        storage
            .append_final(session.id, &segment("gone", 0, Some(1)))
            .unwrap();
        storage.delete_session(session.id).unwrap();
        assert!(storage.session(session.id).unwrap().is_none());
        assert!(storage.segments(session.id).unwrap().is_empty());
    }

    #[test]
    fn reopen_keeps_data_and_schema_version() {
        let (_dir, path) = temp_db();
        let session_id = {
            let storage = Storage::open(&path).unwrap();
            let session = storage.create_session("s", "m", "default", None).unwrap();
            storage
                .append_final(session.id, &segment("kept", 5, Some(50)))
                .unwrap();
            storage.end_session(session.id, 1234).unwrap();
            session.id
        };
        let storage = Storage::open(&path).unwrap();
        let reopened = storage.session(session_id).unwrap().unwrap();
        assert_eq!(reopened.ended_at_ms, Some(1234));
        assert_eq!(storage.segments(session_id).unwrap().len(), 1);
        let conn = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        let app_id: i32 = conn
            .pragma_query_value(None, "application_id", |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        assert_eq!(app_id, APPLICATION_ID);
    }

    #[test]
    fn rejects_foreign_application_id() {
        let (_dir, path) = temp_db();
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "application_id", 0x1234_5678_i32)
            .unwrap();
        drop(conn);
        let err = Storage::open(&path).err().expect("foreign db must fail");
        assert!(err.to_string().contains("application_id"));
    }

    #[cfg(unix)]
    #[test]
    fn database_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, path) = temp_db();
        let _storage = Storage::open(&path).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn recovery_closes_only_open_sessions() {
        let (_dir, path) = temp_db();
        let storage = Storage::open(&path).unwrap();
        let open = storage
            .create_session("open", "m", "default", None)
            .unwrap();
        let closed = storage
            .create_session("closed", "m", "default", None)
            .unwrap();
        storage.end_session(closed.id, 777).unwrap();
        assert_eq!(storage.recover_interrupted().unwrap(), 1);
        assert_eq!(storage.recover_interrupted().unwrap(), 0);
        assert!(
            storage
                .session(open.id)
                .unwrap()
                .unwrap()
                .ended_at_ms
                .is_some()
        );
        assert_eq!(
            storage.session(closed.id).unwrap().unwrap().ended_at_ms,
            Some(777)
        );
    }

    #[test]
    fn backup_contains_rows() {
        let (_dir, path) = temp_db();
        let backup = path.with_extension("backup.db");
        let session_id = {
            let storage = Storage::open(&path).unwrap();
            let session = storage.create_session("s", "m", "default", None).unwrap();
            storage
                .append_final(session.id, &segment("backed up", 0, Some(10)))
                .unwrap();
            storage.backup_to(&backup).unwrap();
            session.id
        };
        let conn = Connection::open_with_flags(&backup, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let count: i64 = conn
            .query_row(
                "SELECT count(*) FROM transcript_segments WHERE session_id = ?1",
                params![session_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }

    fn find(search: &str, storage: &Storage) -> Vec<TranscriptSession> {
        storage
            .find_sessions(&SessionQuery {
                search: Some(search.into()),
                limit: 20,
                ..SessionQuery::default()
            })
            .unwrap()
    }

    #[test]
    fn fts_finds_latin_and_cjk_substrings() {
        let (_dir, path) = temp_db();
        let storage = Storage::open(&path).unwrap();
        let session = storage
            .create_session("A tab", "m", "default", None)
            .unwrap();
        storage
            .append_final(session.id, &segment("the quick brown fox", 0, Some(10)))
            .unwrap();
        storage
            .append_final(session.id, &segment("今天天气很好", 10, Some(20)))
            .unwrap();
        for term in ["quick", "uick bro", "天气很"] {
            let found = find(term, &storage);
            assert_eq!(found.len(), 1, "term {term}");
            assert_eq!(found[0].id, session.id);
        }
    }

    #[test]
    fn short_query_uses_like_fallback() {
        let (_dir, path) = temp_db();
        let storage = Storage::open(&path).unwrap();
        let session = storage
            .create_session("A tab", "m", "default", None)
            .unwrap();
        storage
            .append_final(session.id, &segment("今天天气很好", 0, Some(10)))
            .unwrap();
        assert_eq!(find("天气", &storage).len(), 1);
        assert_eq!(find("ui", &storage).len(), 0);
        storage
            .append_final(session.id, &segment("quick", 10, Some(20)))
            .unwrap();
        assert_eq!(find("ui", &storage).len(), 1);
        assert!(find("%", &storage).is_empty(), "LIKE wildcards are escaped");
    }

    #[test]
    fn filters_by_language_and_time() {
        let (_dir, path) = temp_db();
        let storage = Storage::open(&path).unwrap();
        let en = storage
            .create_session("en tab", "m", "default", Some("en".into()))
            .unwrap();
        let id = storage
            .create_session("id tab", "m", "default", Some("id".into()))
            .unwrap();
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute(
                "UPDATE sessions SET updated_at_ms = 1000 WHERE id = ?1",
                params![en.id],
            )
            .unwrap();
            conn.execute(
                "UPDATE sessions SET updated_at_ms = 9000 WHERE id = ?1",
                params![id.id],
            )
            .unwrap();
        }

        let only_en = storage
            .find_sessions(&SessionQuery {
                language: Some("en".into()),
                limit: 20,
                ..SessionQuery::default()
            })
            .unwrap();
        assert_eq!(only_en.len(), 1);
        assert_eq!(only_en[0].id, en.id);

        let recent = storage
            .find_sessions(&SessionQuery {
                from_ms: Some(5000),
                limit: 20,
                ..SessionQuery::default()
            })
            .unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].id, id.id);

        let empty = storage
            .find_sessions(&SessionQuery {
                to_ms: Some(5000),
                limit: 20,
                ..SessionQuery::default()
            })
            .unwrap();
        assert_eq!(empty.len(), 1);
        assert_eq!(empty[0].id, en.id);
    }

    #[test]
    fn rename_updates_title_search() {
        let (_dir, path) = temp_db();
        let storage = Storage::open(&path).unwrap();
        let session = storage
            .create_session("before", "m", "default", None)
            .unwrap();
        assert_eq!(find("before", &storage).len(), 1);
        storage.rename_session(session.id, "after").unwrap();
        assert!(find("before", &storage).is_empty());
        assert_eq!(find("after", &storage).len(), 1);
    }

    #[test]
    fn deleted_session_disappears_from_search() {
        let (_dir, path) = temp_db();
        let storage = Storage::open(&path).unwrap();
        let session = storage
            .create_session("doomed", "m", "default", None)
            .unwrap();
        storage
            .append_final(session.id, &segment("needle in haystack", 0, Some(10)))
            .unwrap();
        assert_eq!(find("needle", &storage).len(), 1);
        storage.delete_session(session.id).unwrap();
        assert!(find("needle", &storage).is_empty());
    }

    #[test]
    fn v1_database_upgrades_and_backfills_fts() {
        let (_dir, path) = temp_db();
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(SCHEMA_V1).unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
            let now = now_ms();
            conn.execute(
                "INSERT INTO sessions (id, title, created_at_ms, updated_at_ms, ended_at_ms,
                                       source_language, target_language, model_id, source_id)
                 VALUES (1, 'legacy', ?1, ?1, ?1, NULL, NULL, 'm', 'default')",
                params![now],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO transcript_segments (session_id, source_text, translated_text,
                        source_language, target_language, start_ms, end_ms, speaker_id,
                        status, confidence, translation_status, updated_at_ms, revision)
                 VALUES (1, 'legacy needle', NULL, NULL, NULL, 0, NULL, NULL, 1, NULL, 0, ?1, 1)",
                params![now],
            )
            .unwrap();
        }
        let storage = Storage::open(&path).unwrap();
        assert_eq!(find("needle", &storage).len(), 1);
        let conn = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
    }

    #[test]
    fn edit_updates_text_revision_and_fts() {
        let (_dir, path) = temp_db();
        let storage = Storage::open(&path).unwrap();
        let session = storage.create_session("s", "m", "default", None).unwrap();
        let id = storage
            .append_final(session.id, &segment("before needle", 100, Some(900)))
            .unwrap();
        let before = storage.segments(session.id).unwrap().remove(0);
        storage.update_segment_text(id, "after needle").unwrap();
        let after = storage.segments(session.id).unwrap().remove(0);
        assert_eq!(after.source_text, "after needle");
        assert_eq!(after.revision, before.revision + 1);
        assert_eq!(
            (after.start_ms, after.end_ms),
            (before.start_ms, before.end_ms)
        );
        assert!(find("before", &storage).is_empty());
        assert_eq!(find("after", &storage).len(), 1);
    }

    #[test]
    fn set_translation_persists_text_and_status() {
        let (_dir, path) = temp_db();
        let storage = Storage::open(&path).unwrap();
        let session = storage.create_session("s", "m", "default", None).unwrap();
        let id = storage
            .append_final(session.id, &segment("hello world", 100, Some(900)))
            .unwrap();
        storage.set_segment_translation(id, "halo dunia").unwrap();
        let row = storage.segments(session.id).unwrap().remove(0);
        assert_eq!(row.translated_text.as_deref(), Some("halo dunia"));
        assert_eq!(row.translation_status, TranslationStatus::Completed);
        assert_eq!(find("halo", &storage).len(), 1);
    }

    #[test]
    fn notes_round_trip_and_survive_reopen() {
        let (_dir, path) = temp_db();
        let session_id = {
            let storage = Storage::open(&path).unwrap();
            let session = storage.create_session("s", "m", "default", None).unwrap();
            assert!(session.notes.is_empty());
            storage.set_session_notes(session.id, "my note").unwrap();
            assert_eq!(
                storage.session(session.id).unwrap().unwrap().notes,
                "my note"
            );
            assert_eq!(storage.sessions(10).unwrap()[0].notes, "my note");
            session.id
        };
        let storage = Storage::open(&path).unwrap();
        assert_eq!(
            storage.session(session_id).unwrap().unwrap().notes,
            "my note"
        );
    }

    #[test]
    fn set_session_target_language_persists() {
        let (_dir, path) = temp_db();
        let storage = Storage::open(&path).unwrap();
        let session = storage
            .create_session("s", "m", "default", Some("en".into()))
            .unwrap();
        assert_eq!(session.target_language, None);
        storage
            .set_session_target_language(session.id, "id")
            .unwrap();
        let fetched = storage.session(session.id).unwrap().unwrap();
        assert_eq!(fetched.target_language.as_deref(), Some("id"));
        assert!(fetched.updated_at_ms >= session.updated_at_ms);
        let listed = storage.sessions(10).unwrap();
        assert_eq!(listed[0].target_language.as_deref(), Some("id"));
    }

    #[test]
    fn bookmarks_are_idempotent_and_cascade() {
        let (_dir, path) = temp_db();
        let storage = Storage::open(&path).unwrap();
        let session = storage.create_session("s", "m", "default", None).unwrap();
        let first = storage
            .append_final(session.id, &segment("first", 0, Some(10)))
            .unwrap();
        let second = storage
            .append_final(session.id, &segment("second", 10, Some(20)))
            .unwrap();
        storage.add_bookmark(session.id, first).unwrap();
        storage.add_bookmark(session.id, first).unwrap();
        storage.add_bookmark(session.id, second).unwrap();
        assert_eq!(storage.bookmarks(session.id).unwrap().len(), 2);
        storage.remove_bookmark(session.id, first).unwrap();
        let remaining = storage.bookmarks(session.id).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].segment_id, second);
        storage.delete_session(session.id).unwrap();
        assert!(storage.bookmarks(session.id).unwrap().is_empty());
    }

    #[test]
    fn v2_database_upgrades_to_v3() {
        let (_dir, path) = temp_db();
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(SCHEMA_V1).unwrap();
            conn.execute_batch(SCHEMA_V2).unwrap();
            conn.pragma_update(None, "user_version", 2).unwrap();
            let now = now_ms();
            conn.execute(
                "INSERT INTO sessions (id, title, created_at_ms, updated_at_ms, ended_at_ms,
                                       source_language, target_language, model_id, source_id)
                 VALUES (1, 'legacy', ?1, ?1, ?1, NULL, NULL, 'm', 'default')",
                params![now],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO transcript_segments (session_id, source_text, translated_text,
                        source_language, target_language, start_ms, end_ms, speaker_id,
                        status, confidence, translation_status, updated_at_ms, revision)
                 VALUES (1, 'legacy needle', NULL, NULL, NULL, 0, NULL, NULL, 1, NULL, 0, ?1, 1)",
                params![now],
            )
            .unwrap();
        }
        let storage = Storage::open(&path).unwrap();
        assert_eq!(storage.session(1).unwrap().unwrap().notes, "");
        assert!(storage.bookmarks(1).unwrap().is_empty());
        assert_eq!(find("needle", &storage).len(), 1);
        let conn = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
    }

    #[test]
    fn missing_ids_are_noops() {
        let (_dir, path) = temp_db();
        let storage = Storage::open(&path).unwrap();
        storage.update_segment_text(999, "nothing").unwrap();
        storage.set_session_notes(999, "nothing").unwrap();
        storage.remove_bookmark(999, 999).unwrap();
        assert!(storage.bookmarks(999).unwrap().is_empty());
    }

    #[test]
    fn status_codes_round_trip() {
        for status in [SegmentStatus::Partial, SegmentStatus::Final] {
            assert_eq!(decode_status(encode_status(status)), status);
        }
        for status in [
            TranslationStatus::NotRequested,
            TranslationStatus::Pending,
            TranslationStatus::Completed,
            TranslationStatus::Failed,
        ] {
            assert_eq!(decode_translation(encode_translation(status)), status);
        }
    }
}
