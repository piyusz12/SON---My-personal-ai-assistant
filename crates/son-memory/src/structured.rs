//! L2 SQLite structured persistence (`StructuredMemory`) for `memory/son_structured.db`.
//!
//! Role in SON: Stores user preferences, deduplicated facts, episodic events, conversation
//! summaries, enrolled faces/people, and WhatsApp contacts for `MemoryManager`, `son-ipc`,
//! and `son-tools`.
//! Invariants:
//! - Configured in SQLite WAL mode with `busy_timeout = 5000`, `synchronous = NORMAL`, and
//!   a 64 MiB mmap window (`PRAGMA mmap_size`).
//! - All SQLite queries serialize through `conn: Mutex<Connection>` using `prepare_cached`.
//! - Supports non-destructive health checks (`PRAGMA quick_check(1)`) and consistent
//!   snapshots (`VACUUM INTO`).

use chrono::Local;
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Errors produced by `StructuredMemory` and `VectorStore` operations.
#[derive(Debug, Error)]
pub enum MemoryError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Validation error: {0}")]
    Validation(String),
}

/// Row from the `facts` table representing a persisted user or system fact with V6.0 provenance & lifecycle fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FactRecord {
    pub id: i64,
    pub fact: String,
    pub category: String,
    pub confidence: f64,
    pub created_at: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub excluded: bool,
    #[serde(default = "default_decay")]
    pub decay_score: f64,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub last_accessed_at: Option<String>,
    #[serde(default)]
    pub access_count: i64,
    #[serde(default = "default_origin")]
    pub origin: String,
    #[serde(default = "default_confirm")]
    pub confirmation_status: String,
    #[serde(default = "default_sens")]
    pub sensitivity: String,
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub goal_id: Option<String>,
}

fn default_decay() -> f64 {
    1.0
}
fn default_origin() -> String {
    "user_stated".to_string()
}
fn default_confirm() -> String {
    "confirmed".to_string()
}
fn default_sens() -> String {
    "standard".to_string()
}

/// Persisted session or thread summary in `conversation_summaries`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationSummaryRecord {
    pub id: i64,
    pub session_date: String,
    pub summary: String,
    pub key_topics: Vec<String>,
    pub created_at: String,
}

/// Side-conversation metadata row.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationRecord {
    pub conversation_id: String,
    pub title: String,
    pub project_id: Option<String>,
    pub goal_id: Option<String>,
    pub summary: String,
    pub pinned: bool,
    pub archived: bool,
    pub created_at: String,
    pub updated_at: String,
}

/// Scoped turn stored inside a specific `conversation_id`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationMessageRecord {
    pub id: i64,
    pub conversation_id: String,
    pub role: String,
    pub content: String,
    pub metadata: Value,
    pub created_at: String,
}

/// Row from the `episodic_events` timeline table.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EpisodicEventRecord {
    pub id: i64,
    pub event_type: String,
    pub details: Value,
    pub timestamp: String,
}

/// Stored WhatsApp contact entry with case-insensitive display name and alias list.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhatsAppContactRecord {
    pub id: String,
    pub display_name: String,
    pub phone_number: String,
    pub aliases: Vec<String>,
    pub notes: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Snapshot of active SQLite performance and durability PRAGMAs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SqlitePragmaReport {
    pub journal_mode: String,
    pub synchronous: i64,
    pub busy_timeout_ms: i64,
    pub cache_size: i64,
    pub temp_store: i64,
    pub mmap_size: i64,
}

/// Integrity and WAL/main file size report returned by `check_health`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SqliteHealthReport {
    pub integrity_ok: bool,
    pub integrity_detail: String,
    pub wal_size_bytes: u64,
    pub db_size_bytes: u64,
}

/// L2 SQLite structured persistence compatible with existing `memory/son_structured.db`.
#[derive(Debug)]
pub struct StructuredMemory {
    #[allow(dead_code)]
    db_path: PathBuf,
    conn: Mutex<Connection>,
}

impl StructuredMemory {
    /// Opens `son_structured.db`, applies WAL/cache PRAGMAs, and ensures schema tables/indexes exist.
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self, MemoryError> {
        let path = db_path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(&path)?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = 10000;
             PRAGMA busy_timeout = 5000;
             PRAGMA wal_autocheckpoint = 1000;
             PRAGMA mmap_size = 67108864;",
        )?;
        let instance = Self {
            db_path: path,
            conn: Mutex::new(conn),
        };
        instance.init_schema()?;
        Ok(instance)
    }

    /// Creates all structured memory tables and secondary indexes idempotently.
    fn init_schema(&self) -> Result<(), MemoryError> {
        let conn = self.conn.lock();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS user_preferences (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS facts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                fact TEXT NOT NULL UNIQUE,
                category TEXT DEFAULT 'general',
                confidence REAL DEFAULT 1.0,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS enrolled_people (
                person_id TEXT PRIMARY KEY,
                display_name TEXT NOT NULL,
                embedding_json TEXT NOT NULL,
                samples_count INTEGER DEFAULT 1,
                created_at TEXT NOT NULL,
                enabled INTEGER DEFAULT 1
            );
            CREATE TABLE IF NOT EXISTS episodic_events (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                event_type TEXT NOT NULL,
                details TEXT NOT NULL,
                timestamp TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS conversation_summaries (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                session_date TEXT NOT NULL,
                summary TEXT NOT NULL,
                key_topics TEXT,
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS whatsapp_contacts (
                id TEXT PRIMARY KEY,
                display_name TEXT NOT NULL COLLATE NOCASE,
                phone_number TEXT NOT NULL,
                aliases_json TEXT NOT NULL DEFAULT '[]',
                notes TEXT DEFAULT '',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS conversations (
                conversation_id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                project_id TEXT,
                goal_id TEXT,
                summary TEXT NOT NULL DEFAULT '',
                pinned INTEGER NOT NULL DEFAULT 0,
                archived INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS conversation_messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                conversation_id TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL,
                metadata_json TEXT NOT NULL DEFAULT '{}',
                created_at TEXT NOT NULL,
                FOREIGN KEY (conversation_id) REFERENCES conversations(conversation_id) ON DELETE CASCADE
            );
            CREATE TABLE IF NOT EXISTS projects (
                project_id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                workspace_path TEXT,
                status TEXT NOT NULL DEFAULT 'active',
                priority INTEGER NOT NULL DEFAULT 2,
                summary TEXT NOT NULL DEFAULT '',
                tags_json TEXT NOT NULL DEFAULT '[]',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS goals (
                goal_id TEXT PRIMARY KEY,
                project_id TEXT,
                title TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                status TEXT NOT NULL DEFAULT 'active',
                priority INTEGER NOT NULL DEFAULT 2,
                target_date TEXT,
                progress_percent REAL NOT NULL DEFAULT 0.0,
                blocker_reason TEXT,
                next_action TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS milestones (
                milestone_id TEXT PRIMARY KEY,
                goal_id TEXT NOT NULL,
                title TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'pending',
                due_at TEXT,
                completed_at TEXT,
                created_at TEXT NOT NULL,
                FOREIGN KEY (goal_id) REFERENCES goals(goal_id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS idx_facts_category ON facts (category);
            CREATE INDEX IF NOT EXISTS idx_episodic_timestamp ON episodic_events (timestamp);
            CREATE INDEX IF NOT EXISTS idx_episodic_type ON episodic_events (event_type);
            CREATE INDEX IF NOT EXISTS idx_conv_messages_cid ON conversation_messages(conversation_id, id DESC);
            CREATE INDEX IF NOT EXISTS idx_goals_status ON goals(status, project_id);
            CREATE INDEX IF NOT EXISTS idx_milestones_goal ON milestones(goal_id);
            CREATE INDEX IF NOT EXISTS idx_whatsapp_contacts_name ON whatsapp_contacts(display_name);",
        )?;
        ensure_fact_v6_columns(&conn)?;
        ensure_v8_project_tables(&conn)?;
        Ok(())
    }

    pub(crate) fn lock_conn(&self) -> parking_lot::MutexGuard<'_, Connection> {
        self.conn.lock()
    }

    pub fn set_preference(&self, key: &str, value: &Value) -> Result<(), MemoryError> {
        let conn = self.conn.lock();
        let val_str = match value {
            Value::String(s) => s.clone(),
            other => serde_json::to_string(other).unwrap_or_else(|_| other.to_string()),
        };
        let now = Local::now().to_rfc3339();
        let mut stmt = conn.prepare_cached(
            "INSERT OR REPLACE INTO user_preferences (key, value, updated_at) VALUES (?1, ?2, ?3)",
        )?;
        stmt.execute(params![key, val_str, now])?;
        Ok(())
    }

    pub fn get_preference(&self, key: &str) -> Result<Option<Value>, MemoryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached("SELECT value FROM user_preferences WHERE key = ?1")?;
        let raw: Option<String> = stmt.query_row(params![key], |row| row.get(0)).optional()?;
        Ok(raw.map(|s| serde_json::from_str(&s).unwrap_or(Value::String(s))))
    }

    pub fn store_fact(
        &self,
        fact: &str,
        category: &str,
        confidence: f64,
    ) -> Result<(), MemoryError> {
        let conn = self.conn.lock();
        let now = Local::now().to_rfc3339();
        let mut stmt = conn.prepare_cached(
            "INSERT INTO facts (fact, category, confidence, created_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(fact) DO UPDATE SET
                 category = excluded.category,
                 confidence = excluded.confidence",
        )?;
        stmt.execute(params![fact.trim(), category, confidence, now])?;
        Ok(())
    }

    /// Inserts or updates a batch of `(fact, category, confidence)` rows inside one SQLite transaction.
    pub fn store_facts_batch(&self, items: &[(&str, &str, f64)]) -> Result<usize, MemoryError> {
        if items.is_empty() {
            return Ok(0);
        }
        let mut conn = self.conn.lock();
        let now = Local::now().to_rfc3339();
        let tx = conn.transaction()?;
        let mut count = 0usize;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO facts (fact, category, confidence, created_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(fact) DO UPDATE SET
                     category = excluded.category,
                     confidence = excluded.confidence",
            )?;
            for &(fact, category, confidence) in items {
                stmt.execute(params![fact.trim(), category, confidence, now])?;
                count += 1;
            }
        }
        tx.commit()?;
        Ok(count)
    }

    pub fn runtime_pragmas(&self) -> Result<SqlitePragmaReport, MemoryError> {
        let conn = self.conn.lock();
        Ok(SqlitePragmaReport {
            journal_mode: conn.query_row("PRAGMA journal_mode;", [], |r| r.get(0))?,
            synchronous: conn.query_row("PRAGMA synchronous;", [], |r| r.get(0))?,
            busy_timeout_ms: conn.query_row("PRAGMA busy_timeout;", [], |r| r.get(0))?,
            cache_size: conn.query_row("PRAGMA cache_size;", [], |r| r.get(0))?,
            temp_store: conn.query_row("PRAGMA temp_store;", [], |r| r.get(0))?,
            mmap_size: conn.query_row("PRAGMA mmap_size;", [], |r| r.get(0))?,
        })
    }

    /// Runs a passive WAL checkpoint without blocking concurrent readers or writers.
    pub fn checkpoint_wal(&self) -> Result<(i64, i64), MemoryError> {
        let conn = self.conn.lock();
        let (log_frames, checkpointed): (i64, i64) =
            conn.query_row("PRAGMA wal_checkpoint(PASSIVE);", [], |r| {
                Ok((r.get(1)?, r.get(2)?))
            })?;
        Ok((log_frames, checkpointed))
    }

    pub fn wal_size_bytes(&self) -> u64 {
        let mut p = self.db_path.as_os_str().to_os_string();
        p.push("-wal");
        fs::metadata(PathBuf::from(p)).map_or(0, |m| m.len())
    }

    /// Bounded integrity verification (`PRAGMA quick_check(1)`) without modifying data.
    pub fn check_health(&self) -> Result<SqliteHealthReport, MemoryError> {
        let detail: String = {
            let conn = self.conn.lock();
            conn.query_row("PRAGMA quick_check(1);", [], |r| r.get(0))?
        };
        let integrity_ok = detail.eq_ignore_ascii_case("ok");
        Ok(SqliteHealthReport {
            integrity_ok,
            integrity_detail: detail,
            wal_size_bytes: self.wal_size_bytes(),
            db_size_bytes: fs::metadata(&self.db_path).map_or(0, |m| m.len()),
        })
    }

    /// Create a consistent offline backup snapshot (`VACUUM INTO`) without mutating or deleting the live database.
    pub fn create_safe_backup(&self, backup_path: impl AsRef<Path>) -> Result<(), MemoryError> {
        let dest = backup_path.as_ref();
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let dest_str = dest.to_string_lossy().to_string();
        let conn = self.conn.lock();
        conn.execute("VACUUM INTO ?1", params![dest_str])?;
        Ok(())
    }

    /// Queries active (non-excluded, non-rejected) facts sorted by pinned DESC, decay_score DESC, id DESC.
    pub fn get_facts(
        &self,
        category: Option<&str>,
        limit: usize,
    ) -> Result<Vec<FactRecord>, MemoryError> {
        let conn = self.conn.lock();
        let mut out = Vec::new();
        let lim = limit.max(1) as i64;
        let cols = "id, fact, category, confidence, created_at, pinned, excluded, decay_score, expires_at, last_accessed_at, access_count, origin, confirmation_status, sensitivity, conversation_id, project_id, goal_id";
        if let Some(cat) = category {
            let sql = format!(
                "SELECT {cols} FROM facts
                 WHERE excluded = 0 AND confirmation_status != 'rejected' AND category = ?1
                 ORDER BY pinned DESC, decay_score DESC, id DESC LIMIT ?2"
            );
            let mut stmt = conn.prepare_cached(&sql)?;
            let rows = stmt.query_map(params![cat, lim], map_fact_row)?;
            for row in rows {
                out.push(row?);
            }
        } else {
            let sql = format!(
                "SELECT {cols} FROM facts
                 WHERE excluded = 0 AND confirmation_status != 'rejected'
                 ORDER BY pinned DESC, decay_score DESC, id DESC LIMIT ?1"
            );
            let mut stmt = conn.prepare_cached(&sql)?;
            let rows = stmt.query_map(params![lim], map_fact_row)?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    /// Queries all stored facts (including excluded/unconfirmed rows) for user Memory Management.
    pub fn get_facts_including_excluded(
        &self,
        category: Option<&str>,
        limit: usize,
    ) -> Result<Vec<FactRecord>, MemoryError> {
        let conn = self.conn.lock();
        let mut out = Vec::new();
        let lim = limit.max(1) as i64;
        let cols = "id, fact, category, confidence, created_at, pinned, excluded, decay_score, expires_at, last_accessed_at, access_count, origin, confirmation_status, sensitivity, conversation_id, project_id, goal_id";
        if let Some(cat) = category {
            let sql = format!(
                "SELECT {cols} FROM facts WHERE category = ?1 ORDER BY pinned DESC, id DESC LIMIT ?2"
            );
            let mut stmt = conn.prepare_cached(&sql)?;
            let rows = stmt.query_map(params![cat, lim], map_fact_row)?;
            for row in rows {
                out.push(row?);
            }
        } else {
            let sql = format!(
                "SELECT {cols} FROM facts ORDER BY pinned DESC, id DESC LIMIT ?1"
            );
            let mut stmt = conn.prepare_cached(&sql)?;
            let rows = stmt.query_map(params![lim], map_fact_row)?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    /// Store a fact with explicit V6.0 provenance, confirmation status, sensitivity, TTL, and scope links.
    #[allow(clippy::too_many_arguments)]
    pub fn store_fact_with_metadata(
        &self,
        fact: &str,
        category: &str,
        confidence: f64,
        pinned: bool,
        origin: &str,
        confirmation_status: &str,
        sensitivity: &str,
        expires_at: Option<&str>,
        conversation_id: Option<&str>,
        project_id: Option<&str>,
        goal_id: Option<&str>,
    ) -> Result<(), MemoryError> {
        let conn = self.conn.lock();
        let now = Local::now().to_rfc3339();
        conn.execute(
            "INSERT INTO facts (
                fact, category, confidence, created_at, pinned, excluded, decay_score,
                expires_at, last_accessed_at, access_count, origin, confirmation_status,
                sensitivity, conversation_id, project_id, goal_id
            ) VALUES (?1, ?2, ?3, ?4, ?5, 0, 1.0, ?6, ?4, 1, ?7, ?8, ?9, ?10, ?11, ?12)
            ON CONFLICT(fact) DO UPDATE SET
                category = excluded.category,
                confidence = excluded.confidence,
                pinned = MAX(facts.pinned, excluded.pinned),
                expires_at = COALESCE(excluded.expires_at, facts.expires_at),
                origin = excluded.origin,
                confirmation_status = excluded.confirmation_status,
                sensitivity = excluded.sensitivity,
                conversation_id = COALESCE(excluded.conversation_id, facts.conversation_id),
                project_id = COALESCE(excluded.project_id, facts.project_id),
                goal_id = COALESCE(excluded.goal_id, facts.goal_id)",
            params![
                fact.trim(),
                category,
                confidence,
                now,
                i64::from(pinned),
                expires_at,
                origin,
                confirmation_status,
                sensitivity,
                conversation_id,
                project_id,
                goal_id,
            ],
        )?;
        Ok(())
    }

    pub fn pin_fact(&self, fact_id: i64, pinned: bool) -> Result<bool, MemoryError> {
        let conn = self.conn.lock();
        let count = conn.execute(
            "UPDATE facts SET pinned = ?1, decay_score = CASE WHEN ?1 = 1 THEN 1.0 ELSE decay_score END WHERE id = ?2",
            params![i64::from(pinned), fact_id],
        )?;
        Ok(count > 0)
    }

    pub fn exclude_fact(&self, fact_id: i64, excluded: bool) -> Result<bool, MemoryError> {
        let conn = self.conn.lock();
        let count = conn.execute(
            "UPDATE facts SET excluded = ?1 WHERE id = ?2",
            params![i64::from(excluded), fact_id],
        )?;
        Ok(count > 0)
    }

    pub fn confirm_fact(&self, fact_id: i64, status: &str) -> Result<bool, MemoryError> {
        let norm = match status.trim().to_ascii_lowercase().as_str() {
            "confirmed" | "unconfirmed" | "rejected" => status.trim().to_ascii_lowercase(),
            _ => "confirmed".to_string(),
        };
        let conn = self.conn.lock();
        let count = conn.execute(
            "UPDATE facts SET confirmation_status = ?1 WHERE id = ?2",
            params![norm, fact_id],
        )?;
        Ok(count > 0)
    }

    /// Decay unpinned old facts and remove unpinned facts whose `expires_at` has passed.
    pub fn apply_decay_and_prune_expired(&self, decay_factor: f64) -> Result<(usize, usize), MemoryError> {
        let factor = decay_factor.clamp(0.1, 0.999);
        let now_rfc = chrono::Utc::now().to_rfc3339();
        let conn = self.conn.lock();
        let expired_deleted = conn.execute(
            "DELETE FROM facts WHERE pinned = 0 AND expires_at IS NOT NULL AND expires_at <= ?1",
            params![now_rfc],
        )?;
        let decayed = conn.execute(
            "UPDATE facts SET decay_score = MAX(0.05, decay_score * ?1) WHERE pinned = 0 AND excluded = 0",
            params![factor],
        )?;
        Ok((expired_deleted, decayed))
    }

    // ------------------------------------------------------------------------
    // Conversation Summaries CRUD
    // ------------------------------------------------------------------------

    pub fn upsert_conversation_summary(
        &self,
        session_date: &str,
        summary: &str,
        key_topics: &[String],
    ) -> Result<ConversationSummaryRecord, MemoryError> {
        let topics_json = serde_json::to_string(key_topics).unwrap_or_else(|_| "[]".to_string());
        let now = Local::now().to_rfc3339();
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO conversation_summaries (session_date, summary, key_topics, created_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![session_date, summary.trim(), topics_json, now],
        )?;
        let id = conn.last_insert_rowid();
        Ok(ConversationSummaryRecord {
            id,
            session_date: session_date.to_string(),
            summary: summary.trim().to_string(),
            key_topics: key_topics.to_vec(),
            created_at: now,
        })
    }

    pub fn list_conversation_summaries(
        &self,
        limit: usize,
    ) -> Result<Vec<ConversationSummaryRecord>, MemoryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached(
            "SELECT id, session_date, summary, key_topics, created_at
             FROM conversation_summaries ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit.clamp(1, 200) as i64], |r| {
            let topics_raw: String = r.get::<_, Option<String>>(3)?.unwrap_or_else(|| "[]".to_string());
            let topics: Vec<String> = serde_json::from_str(&topics_raw).unwrap_or_default();
            Ok(ConversationSummaryRecord {
                id: r.get(0)?,
                session_date: r.get(1)?,
                summary: r.get(2)?,
                key_topics: topics,
                created_at: r.get(4)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn delete_conversation_summary(&self, id: i64) -> Result<bool, MemoryError> {
        let conn = self.conn.lock();
        let n = conn.execute("DELETE FROM conversation_summaries WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }

    // ------------------------------------------------------------------------
    // Side Conversations & Cross-Conversation Relevance
    // ------------------------------------------------------------------------

    pub fn create_or_touch_conversation(
        &self,
        conversation_id: &str,
        title: Option<&str>,
        project_id: Option<&str>,
        goal_id: Option<&str>,
    ) -> Result<ConversationRecord, MemoryError> {
        let cid = normalize_conv_id(conversation_id);
        let now = Local::now().to_rfc3339();
        let conn = self.conn.lock();
        let existing_title: Option<String> = conn
            .query_row(
                "SELECT title FROM conversations WHERE conversation_id = ?1",
                params![cid],
                |r| r.get(0),
            )
            .optional()?;
        if existing_title.is_some() {
            conn.execute(
                "UPDATE conversations
                 SET updated_at = ?1,
                     title = COALESCE(?2, title),
                     project_id = COALESCE(?3, project_id),
                     goal_id = COALESCE(?4, goal_id)
                 WHERE conversation_id = ?5",
                params![now, title.map(str::trim).filter(|s| !s.is_empty()), project_id, goal_id, cid],
            )?;
        } else {
            let init_title = title
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("New Conversation");
            conn.execute(
                "INSERT INTO conversations (conversation_id, title, project_id, goal_id, summary, pinned, archived, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, '', 0, 0, ?5, ?5)",
                params![cid, init_title, project_id, goal_id, now],
            )?;
        }
        drop(conn);
        self.get_conversation(cid)?
            .ok_or_else(|| MemoryError::Sqlite(rusqlite::Error::QueryReturnedNoRows))
    }

    pub fn get_conversation(&self, conversation_id: &str) -> Result<Option<ConversationRecord>, MemoryError> {
        let cid = normalize_conv_id(conversation_id);
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT conversation_id, title, project_id, goal_id, summary, pinned, archived, created_at, updated_at
             FROM conversations WHERE conversation_id = ?1",
            params![cid],
            map_conversation_row,
        )
        .optional()
        .map_err(MemoryError::from)
    }

    pub fn list_conversations(
        &self,
        include_archived: bool,
        limit: usize,
    ) -> Result<Vec<ConversationRecord>, MemoryError> {
        let conn = self.conn.lock();
        let sql = if include_archived {
            "SELECT conversation_id, title, project_id, goal_id, summary, pinned, archived, created_at, updated_at
             FROM conversations ORDER BY pinned DESC, updated_at DESC LIMIT ?1"
        } else {
            "SELECT conversation_id, title, project_id, goal_id, summary, pinned, archived, created_at, updated_at
             FROM conversations WHERE archived = 0 ORDER BY pinned DESC, updated_at DESC LIMIT ?1"
        };
        let mut stmt = conn.prepare_cached(sql)?;
        let rows = stmt.query_map(params![limit.clamp(1, 200) as i64], map_conversation_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn rename_conversation(&self, conversation_id: &str, title: &str) -> Result<bool, MemoryError> {
        let cid = normalize_conv_id(conversation_id);
        let conn = self.conn.lock();
        let n = conn.execute(
            "UPDATE conversations SET title = ?1, updated_at = ?2 WHERE conversation_id = ?3",
            params![title.trim(), Local::now().to_rfc3339(), cid],
        )?;
        Ok(n > 0)
    }

    pub fn archive_conversation(&self, conversation_id: &str, archived: bool) -> Result<bool, MemoryError> {
        let cid = normalize_conv_id(conversation_id);
        let conn = self.conn.lock();
        let n = conn.execute(
            "UPDATE conversations SET archived = ?1, updated_at = ?2 WHERE conversation_id = ?3",
            params![i64::from(archived), Local::now().to_rfc3339(), cid],
        )?;
        Ok(n > 0)
    }

    pub fn delete_conversation(&self, conversation_id: &str) -> Result<bool, MemoryError> {
        let cid = normalize_conv_id(conversation_id);
        let conn = self.conn.lock();
        let n = conn.execute(
            "DELETE FROM conversations WHERE conversation_id = ?1",
            params![cid],
        )?;
        Ok(n > 0)
    }

    pub fn append_conversation_message(
        &self,
        conversation_id: &str,
        role: &str,
        content: &str,
        metadata: &Value,
    ) -> Result<(), MemoryError> {
        let cid = normalize_conv_id(conversation_id);
        self.create_or_touch_conversation(cid, None, None, None)?;
        let now = Local::now().to_rfc3339();
        let meta_str = serde_json::to_string(metadata).unwrap_or_else(|_| "{}".to_string());
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO conversation_messages (conversation_id, role, content, metadata_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![cid, role, content, meta_str, now],
        )?;
        conn.execute(
            "UPDATE conversations SET updated_at = ?1 WHERE conversation_id = ?2",
            params![now, cid],
        )?;
        Ok(())
    }

    pub fn get_conversation_messages(
        &self,
        conversation_id: &str,
        limit: usize,
    ) -> Result<Vec<ConversationMessageRecord>, MemoryError> {
        let cid = normalize_conv_id(conversation_id);
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached(
            "SELECT id, conversation_id, role, content, metadata_json, created_at
             FROM conversation_messages
             WHERE conversation_id = ?1
             ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(
            params![cid, limit.clamp(1, 500) as i64],
            |r| {
                let raw_meta: String = r.get(4)?;
                Ok(ConversationMessageRecord {
                    id: r.get(0)?,
                    conversation_id: r.get(1)?,
                    role: r.get(2)?,
                    content: r.get(3)?,
                    metadata: serde_json::from_str(&raw_meta).unwrap_or(Value::Null),
                    created_at: r.get(5)?,
                })
            },
        )?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        out.reverse();
        Ok(out)
    }

    /// Retrieve cross-conversation snippets relevant to `query` from OTHER threads inside the same profile.
    pub fn get_shared_cross_conversation_context(
        &self,
        exclude_conversation_id: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<ConversationMessageRecord>, MemoryError> {
        let terms: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() >= 4)
            .map(|w| w.to_ascii_lowercase())
            .take(5)
            .collect();
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached(
            "SELECT id, conversation_id, role, content, metadata_json, created_at
             FROM conversation_messages
             WHERE conversation_id != ?1
             ORDER BY id DESC LIMIT 100",
        )?;
        let rows = stmt.query_map(params![exclude_conversation_id], |r| {
            let raw_meta: String = r.get(4)?;
            Ok(ConversationMessageRecord {
                id: r.get(0)?,
                conversation_id: r.get(1)?,
                role: r.get(2)?,
                content: r.get(3)?,
                metadata: serde_json::from_str(&raw_meta).unwrap_or(Value::Null),
                created_at: r.get(5)?,
            })
        })?;
        let mut matches = Vec::new();
        for r in rows {
            let rec = r?;
            let lower = rec.content.to_ascii_lowercase();
            if terms.iter().any(|t| lower.contains(t)) {
                matches.push(rec);
                if matches.len() >= limit {
                    break;
                }
            }
        }
        Ok(matches)
    }

    pub fn delete_fact_by_id(&self, fact_id: i64) -> Result<bool, MemoryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached("DELETE FROM facts WHERE id = ?1")?;
        let count = stmt.execute(params![fact_id])?;
        Ok(count > 0)
    }

    /// Updates a fact's text and category cleanly (`Phase 8` editable personal memory).
    pub fn update_fact(
        &self,
        fact_id: i64,
        new_fact: &str,
        new_category: Option<&str>,
    ) -> Result<bool, MemoryError> {
        let trimmed = new_fact.trim();
        if trimmed.is_empty() {
            return Ok(false);
        }
        let conn = self.conn.lock();
        let count = if let Some(cat) = new_category.filter(|c| !c.trim().is_empty()) {
            let mut stmt =
                conn.prepare_cached("UPDATE facts SET fact = ?1, category = ?2 WHERE id = ?3")?;
            stmt.execute(params![trimmed, cat.trim(), fact_id])?
        } else {
            let mut stmt = conn.prepare_cached("UPDATE facts SET fact = ?1 WHERE id = ?2")?;
            stmt.execute(params![trimmed, fact_id])?
        };
        Ok(count > 0)
    }

    /// Deletes all facts matching `category` cleanly (`Phase 8` category wipe control).
    pub fn clear_facts_by_category(&self, category: &str) -> Result<usize, MemoryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached("DELETE FROM facts WHERE category = ?1")?;
        let count = stmt.execute(params![category.trim()])?;
        Ok(count)
    }

    /// Lists distinct categories stored in `facts`.
    pub fn list_fact_categories(&self) -> Result<Vec<String>, MemoryError> {
        let conn = self.conn.lock();
        let mut stmt =
            conn.prepare_cached("SELECT DISTINCT category FROM facts ORDER BY category ASC")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut cats = Vec::new();
        for r in rows {
            cats.push(r?);
        }
        Ok(cats)
    }

    pub fn log_episodic_event(&self, event_type: &str, details: &Value) -> Result<(), MemoryError> {
        let conn = self.conn.lock();
        let now = Local::now().to_rfc3339();
        let details_str = serde_json::to_string(details).unwrap_or_else(|_| "{}".to_string());
        let mut stmt = conn.prepare_cached(
            "INSERT INTO episodic_events (event_type, details, timestamp) VALUES (?1, ?2, ?3)",
        )?;
        stmt.execute(params![event_type, details_str, now])?;
        Ok(())
    }

    /// Returns `(preferences, facts, episodic_events, whatsapp_contacts)` row counts.
    pub fn table_counts(&self) -> Result<(i64, i64, i64, i64), MemoryError> {
        let conn = self.conn.lock();
        let prefs: i64 =
            conn.query_row("SELECT COUNT(*) FROM user_preferences", [], |r| r.get(0))?;
        let facts: i64 = conn.query_row("SELECT COUNT(*) FROM facts", [], |r| r.get(0))?;
        let events: i64 =
            conn.query_row("SELECT COUNT(*) FROM episodic_events", [], |r| r.get(0))?;
        let contacts: i64 =
            conn.query_row("SELECT COUNT(*) FROM whatsapp_contacts", [], |r| r.get(0))?;
        Ok((prefs, facts, events, contacts))
    }

    pub fn upsert_whatsapp_contact(
        &self,
        contact: &WhatsAppContactRecord,
    ) -> Result<(), MemoryError> {
        let conn = self.conn.lock();
        let aliases = serde_json::to_string(&contact.aliases).unwrap_or_else(|_| "[]".to_string());
        let mut stmt = conn.prepare_cached(
            "INSERT OR REPLACE INTO whatsapp_contacts
             (id, display_name, phone_number, aliases_json, notes, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        stmt.execute(params![
            contact.id,
            contact.display_name,
            contact.phone_number,
            aliases,
            contact.notes,
            contact.created_at,
            contact.updated_at
        ])?;
        Ok(())
    }

    pub fn list_whatsapp_contacts(&self) -> Result<Vec<WhatsAppContactRecord>, MemoryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached(
            "SELECT id, display_name, phone_number, aliases_json, notes, created_at, updated_at
             FROM whatsapp_contacts ORDER BY display_name ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let aliases_raw: String = row.get(3)?;
            let aliases = serde_json::from_str(&aliases_raw).unwrap_or_default();
            Ok(WhatsAppContactRecord {
                id: row.get(0)?,
                display_name: row.get(1)?,
                phone_number: row.get(2)?,
                aliases,
                notes: row.get::<_, Option<String>>(4)?.unwrap_or_default(),
                created_at: row.get(5)?,
                updated_at: row.get(6)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }
}

fn normalize_conv_id(conversation_id: &str) -> &str {
    let trimmed = conversation_id.trim();
    if trimmed.is_empty() {
        "conv_main"
    } else {
        trimmed
    }
}

fn map_fact_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<FactRecord> {
    Ok(FactRecord {
        id: row.get(0)?,
        fact: row.get(1)?,
        category: row
            .get::<_, Option<String>>(2)?
            .unwrap_or_else(|| "general".to_string()),
        confidence: row.get::<_, Option<f64>>(3)?.unwrap_or(1.0),
        created_at: row.get(4)?,
        pinned: row.get::<_, i64>(5).unwrap_or(0) != 0,
        excluded: row.get::<_, i64>(6).unwrap_or(0) != 0,
        decay_score: row.get::<_, Option<f64>>(7)?.unwrap_or(1.0),
        expires_at: row.get(8)?,
        last_accessed_at: row.get(9)?,
        access_count: row.get::<_, Option<i64>>(10)?.unwrap_or(0),
        origin: row
            .get::<_, Option<String>>(11)?
            .unwrap_or_else(default_origin),
        confirmation_status: row
            .get::<_, Option<String>>(12)?
            .unwrap_or_else(default_confirm),
        sensitivity: row
            .get::<_, Option<String>>(13)?
            .unwrap_or_else(default_sens),
        conversation_id: row.get(14)?,
        project_id: row.get(15)?,
        goal_id: row.get(16)?,
    })
}

fn map_conversation_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ConversationRecord> {
    Ok(ConversationRecord {
        conversation_id: row.get(0)?,
        title: row.get(1)?,
        project_id: row.get(2)?,
        goal_id: row.get(3)?,
        summary: row.get::<_, Option<String>>(4)?.unwrap_or_default(),
        pinned: row.get::<_, i64>(5).unwrap_or(0) != 0,
        archived: row.get::<_, i64>(6).unwrap_or(0) != 0,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

fn ensure_fact_v6_columns(conn: &Connection) -> Result<(), MemoryError> {
    let mut existing = BTreeSet::new();
    {
        let mut stmt = conn.prepare("PRAGMA table_info(facts)")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let name: String = r.get(1)?;
            existing.insert(name);
        }
    }
    let cols: &[(&str, &str)] = &[
        ("pinned", "INTEGER NOT NULL DEFAULT 0"),
        ("excluded", "INTEGER NOT NULL DEFAULT 0"),
        ("decay_score", "REAL NOT NULL DEFAULT 1.0"),
        ("expires_at", "TEXT"),
        ("last_accessed_at", "TEXT"),
        ("access_count", "INTEGER NOT NULL DEFAULT 0"),
        ("origin", "TEXT NOT NULL DEFAULT 'user_stated'"),
        ("confirmation_status", "TEXT NOT NULL DEFAULT 'confirmed'"),
        ("sensitivity", "TEXT NOT NULL DEFAULT 'standard'"),
        ("conversation_id", "TEXT"),
        ("project_id", "TEXT"),
        ("goal_id", "TEXT"),
    ];
    for (name, ddl) in cols {
        if !existing.contains(*name) {
            let sql = format!("ALTER TABLE facts ADD COLUMN {name} {ddl}");
            conn.execute(&sql, [])?;
        }
    }
    // Partial composite covering indexes matching `get_facts` filter + sort order, eliminating O(N) sorts at 100k scale.
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_facts_active_cat_rank
             ON facts (category, pinned DESC, decay_score DESC, id DESC)
             WHERE excluded = 0 AND confirmation_status != 'rejected';
         CREATE INDEX IF NOT EXISTS idx_facts_active_all_rank
             ON facts (pinned DESC, decay_score DESC, id DESC)
             WHERE excluded = 0 AND confirmation_status != 'rejected';",
    )?;
    Ok(())
}

/// Additive V8.0 migration introducing full Project/Task/Artifact/Decision/Progress tables
/// and `memory_scope` classification on `facts` without altering existing user data.
fn ensure_v8_project_tables(conn: &Connection) -> Result<(), MemoryError> {
    let mut proj_cols = BTreeSet::new();
    {
        let mut stmt = conn.prepare("PRAGMA table_info(projects)")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let name: String = r.get(1)?;
            proj_cols.insert(name);
        }
    }
    let proj_additions: &[(&str, &str)] = &[
        ("objective", "TEXT NOT NULL DEFAULT ''"),
        ("deadline", "TEXT"),
        ("autonomy_level", "INTEGER NOT NULL DEFAULT 1"),
        ("approval_policy", "TEXT NOT NULL DEFAULT 'ask_protected'"),
        ("profile_id", "TEXT"),
    ];
    for (name, ddl) in proj_additions {
        if !proj_cols.contains(*name) {
            let sql = format!("ALTER TABLE projects ADD COLUMN {name} {ddl}");
            conn.execute(&sql, [])?;
        }
    }

    let mut fact_cols = BTreeSet::new();
    {
        let mut stmt = conn.prepare("PRAGMA table_info(facts)")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let name: String = r.get(1)?;
            fact_cols.insert(name);
        }
    }
    if !fact_cols.contains("memory_scope") {
        conn.execute(
            "ALTER TABLE facts ADD COLUMN memory_scope TEXT NOT NULL DEFAULT 'explicit_saved'",
            [],
        )?;
    }

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS project_tasks (
            task_id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            goal_id TEXT,
            milestone_id TEXT,
            title TEXT NOT NULL,
            objective TEXT NOT NULL DEFAULT '',
            execution_plan_json TEXT NOT NULL DEFAULT '{}',
            status TEXT NOT NULL DEFAULT 'pending',
            priority INTEGER NOT NULL DEFAULT 2,
            complexity TEXT NOT NULL DEFAULT 'medium',
            depends_on_json TEXT NOT NULL DEFAULT '[]',
            tool_name TEXT,
            tool_args_json TEXT NOT NULL DEFAULT '{}',
            requires_approval INTEGER NOT NULL DEFAULT 0,
            idempotent INTEGER NOT NULL DEFAULT 1,
            verification_criteria TEXT NOT NULL DEFAULT '',
            verification_json TEXT,
            execution_history_json TEXT NOT NULL DEFAULT '[]',
            workflow_id TEXT,
            result_summary TEXT NOT NULL DEFAULT '',
            recovery_state TEXT,
            attempt_count INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY (project_id) REFERENCES projects(project_id) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS project_artifacts (
            artifact_id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            task_id TEXT,
            path TEXT NOT NULL,
            kind TEXT NOT NULL DEFAULT 'file',
            byte_size INTEGER NOT NULL DEFAULT 0,
            sha256 TEXT,
            structurally_valid INTEGER NOT NULL DEFAULT 0,
            verification_detail TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL,
            FOREIGN KEY (project_id) REFERENCES projects(project_id) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS project_decisions (
            decision_id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            title TEXT NOT NULL,
            rationale TEXT NOT NULL DEFAULT '',
            decided_by TEXT NOT NULL DEFAULT 'user',
            status TEXT NOT NULL DEFAULT 'active',
            created_at TEXT NOT NULL,
            FOREIGN KEY (project_id) REFERENCES projects(project_id) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS project_progress_events (
            event_id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            task_id TEXT,
            event_type TEXT NOT NULL,
            actor TEXT NOT NULL DEFAULT 'system',
            summary TEXT NOT NULL,
            metadata_json TEXT NOT NULL DEFAULT '{}',
            created_at TEXT NOT NULL,
            FOREIGN KEY (project_id) REFERENCES projects(project_id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_project_tasks_project ON project_tasks(project_id, status);
        CREATE INDEX IF NOT EXISTS idx_project_tasks_workflow ON project_tasks(workflow_id);
        CREATE INDEX IF NOT EXISTS idx_project_artifacts_project ON project_artifacts(project_id);
        CREATE INDEX IF NOT EXISTS idx_project_decisions_project ON project_decisions(project_id);
        CREATE INDEX IF NOT EXISTS idx_project_events_project ON project_progress_events(project_id, created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_facts_project_scope ON facts(project_id, memory_scope) WHERE excluded = 0;
        CREATE TABLE IF NOT EXISTS idempotency_ledger (
            idempotency_key TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            task_id TEXT NOT NULL,
            tool_name TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'in_flight',
            result_summary TEXT NOT NULL DEFAULT '',
            artifact_path TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_idempotency_task ON idempotency_ledger(task_id);",
    )?;
    Ok(())
}
