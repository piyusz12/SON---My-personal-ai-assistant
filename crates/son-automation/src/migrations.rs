//! SQLite schema migrations and pragmas for `AutomationStore`.
//!
//! # Role in SON
//! Initializes and upgrades the tables backing persistent background routines (`routines`,
//! `routine_runs`, `routine_events`, `trigger_dedup_keys`, `queued_triggers`,
//! `event_source_health`, `notifications`, and `automation_settings`).
//!
//! # Persistence Invariants
//! - Enables WAL mode, `PRAGMA foreign_keys = ON`, `busy_timeout = 5000`, and bounded cache/mmap
//!   settings before applying missing migrations inside explicit transactions.
//! - Deleting a routine cascades to `routine_runs` and `queued_triggers` via foreign keys.

use crate::error::AutomationError;
use chrono::Utc;
use rusqlite::Connection;

struct Migration {
    version: i64,
    name: &'static str,
    sql: &'static str,
}

// Ordered SQLite DDL migrations tracked in `schema_migrations`.
const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    name: "initial_v4_2_background_automation_schema",
    sql: r#"
        CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            applied_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS routines (
            routine_id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            description TEXT NOT NULL,
            enabled INTEGER NOT NULL,
            state TEXT NOT NULL,
            version INTEGER NOT NULL DEFAULT 1,
            user_id TEXT NOT NULL,
            trigger_json TEXT NOT NULL,
            workflow_template_json TEXT NOT NULL,
            allowed_tools_json TEXT NOT NULL,
            allowed_roots_json TEXT NOT NULL,
            autonomy_profile TEXT NOT NULL,
            approval_policy TEXT NOT NULL,
            timezone TEXT NOT NULL,
            resolved_iana_timezone TEXT NOT NULL,
            dst_behavior_note TEXT NOT NULL,
            missed_run_policy_json TEXT NOT NULL,
            overlap_policy_json TEXT NOT NULL,
            limits_json TEXT NOT NULL,
            retry_policy_json TEXT NOT NULL,
            consecutive_failures INTEGER NOT NULL DEFAULT 0,
            total_runs INTEGER NOT NULL DEFAULT 0,
            notify_on_start INTEGER NOT NULL DEFAULT 0,
            idempotent_safe INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            last_run_at TEXT,
            next_run_at TEXT
        );

        CREATE INDEX IF NOT EXISTS idx_routines_enabled ON routines(enabled, next_run_at);

        CREATE TABLE IF NOT EXISTS routine_runs (
            run_id TEXT PRIMARY KEY,
            routine_id TEXT NOT NULL,
            routine_version INTEGER NOT NULL,
            trigger_event_id TEXT NOT NULL,
            trigger_source TEXT NOT NULL,
            idempotency_key TEXT NOT NULL,
            trigger_timestamp TEXT NOT NULL,
            scheduled_timestamp TEXT,
            started_at TEXT,
            completed_at TEXT,
            workflow_id TEXT,
            state TEXT NOT NULL,
            result_summary TEXT,
            approval_state TEXT,
            approval_id TEXT,
            failure_info TEXT,
            retry_count INTEGER NOT NULL DEFAULT 0,
            recursion_depth INTEGER NOT NULL DEFAULT 0,
            resource_usage_json TEXT NOT NULL,
            correlation_id TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            FOREIGN KEY (routine_id) REFERENCES routines(routine_id) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_runs_routine_created ON routine_runs(routine_id, created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_runs_state ON routine_runs(state);

        CREATE TABLE IF NOT EXISTS routine_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            run_id TEXT NOT NULL,
            routine_id TEXT NOT NULL,
            seq INTEGER NOT NULL,
            event_type TEXT NOT NULL,
            actor TEXT NOT NULL,
            correlation_id TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            created_at TEXT NOT NULL,
            UNIQUE (run_id, seq)
        );

        CREATE INDEX IF NOT EXISTS idx_routine_events_run ON routine_events(run_id, seq ASC);
        CREATE INDEX IF NOT EXISTS idx_routine_events_routine ON routine_events(routine_id, id DESC);

        CREATE TABLE IF NOT EXISTS trigger_dedup_keys (
            idempotency_key TEXT PRIMARY KEY,
            routine_id TEXT NOT NULL,
            routine_version INTEGER NOT NULL,
            recorded_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_dedup_routine ON trigger_dedup_keys(routine_id, recorded_at DESC);

        CREATE TABLE IF NOT EXISTS queued_triggers (
            queue_id TEXT PRIMARY KEY,
            routine_id TEXT NOT NULL,
            routine_version INTEGER NOT NULL,
            trigger_event_id TEXT NOT NULL,
            trigger_source TEXT NOT NULL,
            idempotency_key TEXT NOT NULL,
            scheduled_for_utc TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            recursion_depth INTEGER NOT NULL DEFAULT 0,
            enqueued_at TEXT NOT NULL,
            FOREIGN KEY (routine_id) REFERENCES routines(routine_id) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_queued_triggers_order ON queued_triggers(enqueued_at ASC);

        CREATE TABLE IF NOT EXISTS event_source_health (
            source_id TEXT PRIMARY KEY,
            routine_id TEXT,
            source_kind TEXT NOT NULL,
            healthy INTEGER NOT NULL,
            status TEXT NOT NULL,
            detail TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS notifications (
            notification_id TEXT PRIMARY KEY,
            routine_id TEXT,
            run_id TEXT,
            category TEXT NOT NULL,
            title TEXT NOT NULL,
            message TEXT NOT NULL,
            severity TEXT NOT NULL,
            acknowledged INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_notifications_created ON notifications(created_at DESC);

        CREATE TABLE IF NOT EXISTS automation_settings (
            key TEXT PRIMARY KEY,
            value_json TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
    "#,
}];

/// Configure SQLite performance/safety pragmas and apply any unapplied automation migrations.
pub fn apply_migrations(conn: &mut Connection) -> Result<(), AutomationError> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = 10000;
         PRAGMA busy_timeout = 5000;
         PRAGMA mmap_size = 67108864;",
    )?;

    conn.execute(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            applied_at TEXT NOT NULL
        )",
        [],
    )?;

    for m in MIGRATIONS {
        let already: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = ?1",
            [m.version],
            |r| r.get(0),
        )?;
        if already > 0 {
            continue;
        }
        let tx = conn.transaction()?;
        tx.execute_batch(m.sql)?;
        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
            rusqlite::params![m.version, m.name, Utc::now().to_rfc3339()],
        )?;
        tx.commit()?;
    }

    Ok(())
}
