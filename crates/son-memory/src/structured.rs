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
}

/// Row from the `facts` table representing a persisted user or system fact.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FactRecord {
    pub id: i64,
    pub fact: String,
    pub category: String,
    pub confidence: f64,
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
            "PRAGMA journal_mode = WAL;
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
            CREATE INDEX IF NOT EXISTS idx_facts_category ON facts (category);
            CREATE INDEX IF NOT EXISTS idx_episodic_timestamp ON episodic_events (timestamp);
            CREATE INDEX IF NOT EXISTS idx_episodic_type ON episodic_events (event_type);
            CREATE INDEX IF NOT EXISTS idx_whatsapp_contacts_name ON whatsapp_contacts(display_name);",
        )?;
        Ok(())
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
            "INSERT OR REPLACE INTO facts (fact, category, confidence, created_at) VALUES (?1, ?2, ?3, ?4)",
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
                "INSERT OR REPLACE INTO facts (fact, category, confidence, created_at) VALUES (?1, ?2, ?3, ?4)",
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

    /// Queries recent facts (optionally filtered by category), ordered newest first.
    pub fn get_facts(
        &self,
        category: Option<&str>,
        limit: usize,
    ) -> Result<Vec<FactRecord>, MemoryError> {
        let conn = self.conn.lock();
        let mut out = Vec::new();
        let lim = limit.max(1) as i64;
        if let Some(cat) = category {
            let mut stmt = conn.prepare_cached(
                "SELECT id, fact, category, confidence, created_at FROM facts WHERE category = ?1 ORDER BY id DESC LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![cat, lim], map_fact_row)?;
            for row in rows {
                out.push(row?);
            }
        } else {
            let mut stmt = conn.prepare_cached(
                "SELECT id, fact, category, confidence, created_at FROM facts ORDER BY id DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![lim], map_fact_row)?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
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

fn map_fact_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<FactRecord> {
    Ok(FactRecord {
        id: row.get(0)?,
        fact: row.get(1)?,
        category: row
            .get::<_, Option<String>>(2)?
            .unwrap_or_else(|| "general".to_string()),
        confidence: row.get::<_, Option<f64>>(3)?.unwrap_or(1.0),
        created_at: row.get(4)?,
    })
}
