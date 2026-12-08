//! Versioned SQLite schema migrations for `WorkflowStore`.
//!
//! # Role in SON
//! Creates and upgrades the relational schema for workflows, DAG steps, append-only monotonic
//! event logs, workflow-scoped HMAC approvals, and execution checkpoints inside `son_workflows.db`.
//!
//! # Persistence Invariants
//! - Each migration runs inside a single SQLite transaction and records its version in
//!   `schema_migrations` so partial DDL states cannot persist on crash.
//! - Child tables (`workflow_steps`, `workflow_events`, `workflow_approvals`,
//!   `workflow_checkpoints`) enforce `FOREIGN KEY ... ON DELETE CASCADE` (enabled via
//!   `PRAGMA foreign_keys = ON` in `WorkflowStore::open`).

use crate::error::WorkflowError;
use chrono::Utc;
use rusqlite::Connection;

struct Migration {
    version: i64,
    name: &'static str,
    sql: &'static str,
}

// Ordered list of idempotent SQLite schema migrations; append new versions rather than editing v1.
const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    name: "initial_v4_workflow_schema",
    sql: r#"
        CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            applied_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS workflows (
            workflow_id TEXT PRIMARY KEY,
            objective TEXT NOT NULL,
            state TEXT NOT NULL,
            correlation_id TEXT NOT NULL,
            user_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            planner_model TEXT,
            plan_version TEXT,
            plan_json TEXT,
            summary TEXT,
            error_message TEXT,
            revision INTEGER NOT NULL DEFAULT 0,
            boot_id TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            started_at TEXT,
            completed_at TEXT
        );

        CREATE INDEX IF NOT EXISTS idx_workflows_state ON workflows(state);
        CREATE INDEX IF NOT EXISTS idx_workflows_updated ON workflows(updated_at DESC);

        CREATE TABLE IF NOT EXISTS workflow_steps (
            workflow_id TEXT NOT NULL,
            step_id TEXT NOT NULL,
            seq_order INTEGER NOT NULL,
            title TEXT NOT NULL,
            description TEXT NOT NULL,
            tool_name TEXT NOT NULL,
            arguments_json TEXT NOT NULL,
            args_hash TEXT NOT NULL,
            dependencies_json TEXT NOT NULL,
            expected_result TEXT NOT NULL,
            risk_tier TEXT NOT NULL,
            requires_approval INTEGER NOT NULL,
            retry_eligible INTEGER NOT NULL,
            idempotent INTEGER NOT NULL,
            max_retries INTEGER NOT NULL,
            retry_count INTEGER NOT NULL DEFAULT 0,
            timeout_seconds REAL NOT NULL,
            required INTEGER NOT NULL DEFAULT 1,
            completion_condition_json TEXT NOT NULL,
            status TEXT NOT NULL,
            started_at TEXT,
            completed_at TEXT,
            duration_ms REAL,
            output_json TEXT,
            error_message TEXT,
            failure_kind TEXT,
            verified INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (workflow_id, step_id),
            FOREIGN KEY (workflow_id) REFERENCES workflows(workflow_id) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_steps_workflow_seq ON workflow_steps(workflow_id, seq_order);

        CREATE TABLE IF NOT EXISTS workflow_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            workflow_id TEXT NOT NULL,
            seq INTEGER NOT NULL,
            event_type TEXT NOT NULL,
            step_id TEXT,
            actor TEXT NOT NULL,
            correlation_id TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            created_at TEXT NOT NULL,
            UNIQUE (workflow_id, seq),
            FOREIGN KEY (workflow_id) REFERENCES workflows(workflow_id) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_events_workflow_seq ON workflow_events(workflow_id, seq ASC);

        CREATE TABLE IF NOT EXISTS workflow_approvals (
            approval_id TEXT PRIMARY KEY,
            workflow_id TEXT NOT NULL,
            step_id TEXT NOT NULL,
            tool_name TEXT NOT NULL,
            args_hash TEXT NOT NULL,
            user_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            risk_tier TEXT NOT NULL,
            status TEXT NOT NULL,
            hmac_binding TEXT NOT NULL,
            boot_id TEXT NOT NULL,
            requested_at TEXT NOT NULL,
            expires_at REAL NOT NULL,
            resolved_at TEXT,
            resolved_by TEXT,
            consumed_at TEXT,
            reason TEXT,
            FOREIGN KEY (workflow_id) REFERENCES workflows(workflow_id) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_approvals_wf_status ON workflow_approvals(workflow_id, status);

        CREATE TABLE IF NOT EXISTS workflow_checkpoints (
            checkpoint_id TEXT PRIMARY KEY,
            workflow_id TEXT NOT NULL,
            last_event_seq INTEGER NOT NULL,
            state TEXT NOT NULL,
            completed_steps_json TEXT NOT NULL,
            in_flight_steps_json TEXT NOT NULL,
            context_json TEXT NOT NULL,
            boot_id TEXT NOT NULL,
            created_at TEXT NOT NULL,
            FOREIGN KEY (workflow_id) REFERENCES workflows(workflow_id) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_checkpoints_wf_created ON workflow_checkpoints(workflow_id, created_at DESC);
    "#,
},
Migration {
    version: 2,
    name: "v6_workflow_leases",
    sql: r#"
        CREATE TABLE IF NOT EXISTS workflow_leases (
            workflow_id TEXT PRIMARY KEY,
            holder_id TEXT NOT NULL,
            boot_id TEXT NOT NULL,
            lease_expires_at REAL NOT NULL,
            heartbeat_at TEXT NOT NULL,
            FOREIGN KEY (workflow_id) REFERENCES workflows(workflow_id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_wf_leases_expires ON workflow_leases(lease_expires_at);
    "#,
}];

/// Apply any pending SQLite migrations transactionally against `conn`.
pub fn run_migrations(conn: &mut Connection) -> Result<(), WorkflowError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            applied_at TEXT NOT NULL
        );",
    )?;

    for m in MIGRATIONS {
        let already: i64 = conn.query_row(
            "SELECT COUNT(*) FROM schema_migrations WHERE version = ?1",
            [m.version],
            |row| row.get(0),
        )?;
        if already == 0 {
            let tx = conn.transaction()?;
            tx.execute_batch(m.sql)?;
            tx.execute(
                "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
                rusqlite::params![m.version, m.name, Utc::now().to_rfc3339()],
            )?;
            tx.commit()?;
        }
    }
    Ok(())
}

/// Return the highest applied migration version, or `0` if none have run.
pub fn schema_version(conn: &Connection) -> Result<i64, WorkflowError> {
    let ver: Option<i64> =
        conn.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
            r.get(0)
        })?;
    Ok(ver.unwrap_or(0))
}
