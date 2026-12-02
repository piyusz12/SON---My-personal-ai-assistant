use chrono::Local;
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum MemoryError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FactRecord {
    pub id: i64,
    pub fact: String,
    pub category: String,
    pub confidence: f64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EpisodicEventRecord {
    pub id: i64,
    pub event_type: String,
    pub details: Value,
    pub timestamp: String,
}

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

/// L2 SQLite structured persistence compatible with existing `memory/son_structured.db`.
#[derive(Debug)]
pub struct StructuredMemory {
    db_path: PathBuf,
    lock: Mutex<()>,
}

impl StructuredMemory {
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self, MemoryError> {
        let path = db_path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let instance = Self {
            db_path: path,
            lock: Mutex::new(()),
        };
        instance.init_schema()?;
        Ok(instance)
    }

    fn connect(&self) -> Result<Connection, MemoryError> {
        let conn = Connection::open(&self.db_path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = 10000;",
        )?;
        Ok(conn)
    }

    fn init_schema(&self) -> Result<(), MemoryError> {
        let _guard = self.lock.lock();
        let conn = self.connect()?;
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
        let _guard = self.lock.lock();
        let conn = self.connect()?;
        let val_str = match value {
            Value::String(s) => s.clone(),
            other => serde_json::to_string(other).unwrap_or_else(|_| other.to_string()),
        };
        let now = Local::now().to_rfc3339();
        conn.execute(
            "INSERT OR REPLACE INTO user_preferences (key, value, updated_at) VALUES (?1, ?2, ?3)",
            params![key, val_str, now],
        )?;
        Ok(())
    }

    pub fn get_preference(&self, key: &str) -> Result<Option<Value>, MemoryError> {
        let _guard = self.lock.lock();
        let conn = self.connect()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM user_preferences WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(raw.map(|s| serde_json::from_str(&s).unwrap_or(Value::String(s))))
    }

    pub fn store_fact(
        &self,
        fact: &str,
        category: &str,
        confidence: f64,
    ) -> Result<(), MemoryError> {
        let _guard = self.lock.lock();
        let conn = self.connect()?;
        let now = Local::now().to_rfc3339();
        conn.execute(
            "INSERT OR REPLACE INTO facts (fact, category, confidence, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![fact.trim(), category, confidence, now],
        )?;
        Ok(())
    }

    pub fn get_facts(
        &self,
        category: Option<&str>,
        limit: usize,
    ) -> Result<Vec<FactRecord>, MemoryError> {
        let _guard = self.lock.lock();
        let conn = self.connect()?;
        let mut out = Vec::new();
        let lim = limit.max(1) as i64;
        if let Some(cat) = category {
            let mut stmt = conn.prepare(
                "SELECT id, fact, category, confidence, created_at FROM facts WHERE category = ?1 ORDER BY id DESC LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![cat, lim], map_fact_row)?;
            for row in rows {
                out.push(row?);
            }
        } else {
            let mut stmt = conn.prepare(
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
        let _guard = self.lock.lock();
        let conn = self.connect()?;
        let count = conn.execute("DELETE FROM facts WHERE id = ?1", params![fact_id])?;
        Ok(count > 0)
    }

    pub fn log_episodic_event(&self, event_type: &str, details: &Value) -> Result<(), MemoryError> {
        let _guard = self.lock.lock();
        let conn = self.connect()?;
        let now = Local::now().to_rfc3339();
        let details_str = serde_json::to_string(details).unwrap_or_else(|_| "{}".to_string());
        conn.execute(
            "INSERT INTO episodic_events (event_type, details, timestamp) VALUES (?1, ?2, ?3)",
            params![event_type, details_str, now],
        )?;
        Ok(())
    }

    pub fn table_counts(&self) -> Result<(i64, i64, i64, i64), MemoryError> {
        let _guard = self.lock.lock();
        let conn = self.connect()?;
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
        let _guard = self.lock.lock();
        let conn = self.connect()?;
        let aliases = serde_json::to_string(&contact.aliases).unwrap_or_else(|_| "[]".to_string());
        conn.execute(
            "INSERT OR REPLACE INTO whatsapp_contacts
             (id, display_name, phone_number, aliases_json, notes, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                contact.id,
                contact.display_name,
                contact.phone_number,
                aliases,
                contact.notes,
                contact.created_at,
                contact.updated_at
            ],
        )?;
        Ok(())
    }

    pub fn list_whatsapp_contacts(&self) -> Result<Vec<WhatsAppContactRecord>, MemoryError> {
        let _guard = self.lock.lock();
        let conn = self.connect()?;
        let mut stmt = conn.prepare(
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
