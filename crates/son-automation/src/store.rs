//! SQLite persistence layer (`AutomationStore`) for background routines, runs, dedup keys, and queues.
//!
//! # Role in SON
//! Owns the SQLite database connection for `son-automation`, persisting routine definitions,
//! run ledgers, monotonically sequenced per-run `routine_events`, durable idempotency dedup keys,
//! bounded overlap `queued_triggers`, event-source health, notifications, and global settings.
//!
//! # Persistence, Security & Concurrency Invariants
//! - Serializes SQLite access behind a `parking_lot::Mutex<Connection>`.
//! - Every routine insert/update/delete or global-pause toggle calls `bump_mutation()`, which
//!   advances `mutation_seq` and wakes `AutomationEngine::run_background_loop` via `Notify` so
//!   directory watchers and sleep timers reconcile immediately.
//! - `claim_idempotency_key` uses `INSERT OR IGNORE` on `PRIMARY KEY (idempotency_key)` for
//!   atomic cross-restart trigger deduplication.
//! - All persisted run summaries, failure strings, event payloads, queued payloads, health details,
//!   and notifications pass through `redact_secrets` / `redact_secrets_str`.

use crate::error::AutomationError;
use crate::migrations::apply_migrations;
use crate::model::{
    can_transition_routine_state, now_utc_rfc3339, ApprovalPolicy, AutonomyProfile,
    BackgroundRoutineRecord, EventSourceHealth, ExecutionLimits, MissedRunPolicy,
    NotificationPreferences, OverlapPolicy, QueuedTriggerRecord, RetryPolicy, RoutineEventRecord,
    RoutineNotification, RoutineRunRecord, RoutineRunState, RoutineState, TriggerDefinition,
    WorkflowTemplateSpec,
};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use son_security::audit::redact_secrets_str;
use son_security::redact_secrets;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::Notify;
use uuid::Uuid;

/// Global hard cap on pending triggers in `queued_triggers` across all routines.
pub const MAX_QUEUED_TRIGGERS_GLOBAL: usize = 128;

/// Thread-safe SQLite store and wakeup coordinator for `AutomationEngine`.
#[derive(Debug)]
pub struct AutomationStore {
    pub db_path: PathBuf,
    conn: Mutex<Connection>,
    mutation_seq: AtomicU64,
    wakeup: Arc<Notify>,
}

impl AutomationStore {
    /// Open or create the automation SQLite database and apply WAL pragmas and schema migrations.
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self, AutomationError> {
        let p = db_path.as_ref().to_path_buf();
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut conn = Connection::open(&p)?;
        apply_migrations(&mut conn)?;
        Ok(Self {
            db_path: p,
            conn: Mutex::new(conn),
            mutation_seq: AtomicU64::new(1),
            wakeup: Arc::new(Notify::new()),
        })
    }

    pub fn mutation_seq(&self) -> u64 {
        self.mutation_seq.load(Ordering::Acquire)
    }

    pub fn wakeup_handle(&self) -> Arc<Notify> {
        Arc::clone(&self.wakeup)
    }

    // Signal the background loop to reconcile FS watchers and recompute adaptive sleep duration.
    fn bump_mutation(&self) {
        self.mutation_seq.fetch_add(1, Ordering::Release);
        self.wakeup.notify_one();
    }

    /// Persist a new routine definition and wake the background scheduler.
    pub fn insert_routine(&self, rec: &BackgroundRoutineRecord) -> Result<(), AutomationError> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO routines (
                routine_id, name, description, enabled, state, version, user_id,
                trigger_json, workflow_template_json, allowed_tools_json, allowed_roots_json,
                autonomy_profile, approval_policy, timezone, resolved_iana_timezone,
                dst_behavior_note, missed_run_policy_json, overlap_policy_json,
                limits_json, retry_policy_json, consecutive_failures, total_runs,
                notify_on_start, idempotent_safe, created_at, updated_at, last_run_at, next_run_at
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                ?8, ?9, ?10, ?11,
                ?12, ?13, ?14, ?15,
                ?16, ?17, ?18,
                ?19, ?20, ?21, ?22,
                ?23, ?24, ?25, ?26, ?27, ?28
            )",
            params![
                rec.routine_id,
                rec.name,
                rec.description,
                if rec.enabled { 1 } else { 0 },
                rec.state.as_str(),
                rec.version,
                rec.user_id,
                serde_json::to_string(&rec.trigger)?,
                serde_json::to_string(&rec.workflow_template)?,
                serde_json::to_string(&rec.allowed_tools)?,
                serde_json::to_string(&rec.allowed_roots)?,
                serde_json::to_string(&rec.autonomy_profile)?,
                serde_json::to_string(&rec.approval_policy)?,
                rec.timezone,
                rec.resolved_iana_timezone,
                rec.dst_behavior_note,
                serde_json::to_string(&rec.missed_run_policy)?,
                serde_json::to_string(&rec.overlap_policy)?,
                serde_json::to_string(&rec.limits)?,
                serde_json::to_string(&rec.retry_policy)?,
                rec.consecutive_failures,
                rec.total_runs as i64,
                if rec.notify_on_start { 1 } else { 0 },
                if rec.idempotent_safe { 1 } else { 0 },
                rec.created_at,
                rec.updated_at,
                rec.last_run_at,
                rec.next_run_at,
            ],
        )?;
        tx.commit()?;
        self.bump_mutation();
        Ok(())
    }

    /// Update an existing routine record in place and wake the background scheduler.
    pub fn update_routine(&self, rec: &BackgroundRoutineRecord) -> Result<(), AutomationError> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let changed = tx.execute(
            "UPDATE routines SET
                name = ?2, description = ?3, enabled = ?4, state = ?5, version = ?6,
                trigger_json = ?7, workflow_template_json = ?8, allowed_tools_json = ?9,
                allowed_roots_json = ?10, autonomy_profile = ?11, approval_policy = ?12,
                timezone = ?13, resolved_iana_timezone = ?14, dst_behavior_note = ?15,
                missed_run_policy_json = ?16, overlap_policy_json = ?17,
                limits_json = ?18, retry_policy_json = ?19, consecutive_failures = ?20,
                total_runs = ?21, notify_on_start = ?22, idempotent_safe = ?23,
                updated_at = ?24, last_run_at = ?25, next_run_at = ?26
             WHERE routine_id = ?1",
            params![
                rec.routine_id,
                rec.name,
                rec.description,
                if rec.enabled { 1 } else { 0 },
                rec.state.as_str(),
                rec.version,
                serde_json::to_string(&rec.trigger)?,
                serde_json::to_string(&rec.workflow_template)?,
                serde_json::to_string(&rec.allowed_tools)?,
                serde_json::to_string(&rec.allowed_roots)?,
                serde_json::to_string(&rec.autonomy_profile)?,
                serde_json::to_string(&rec.approval_policy)?,
                rec.timezone,
                rec.resolved_iana_timezone,
                rec.dst_behavior_note,
                serde_json::to_string(&rec.missed_run_policy)?,
                serde_json::to_string(&rec.overlap_policy)?,
                serde_json::to_string(&rec.limits)?,
                serde_json::to_string(&rec.retry_policy)?,
                rec.consecutive_failures,
                rec.total_runs as i64,
                if rec.notify_on_start { 1 } else { 0 },
                if rec.idempotent_safe { 1 } else { 0 },
                rec.updated_at,
                rec.last_run_at,
                rec.next_run_at,
            ],
        )?;
        if changed == 0 {
            return Err(AutomationError::NotFound(rec.routine_id.clone()));
        }
        tx.commit()?;
        self.bump_mutation();
        Ok(())
    }

    /// Validate and apply a `RoutineState` transition, optionally updating `enabled` and `next_run_at`.
    pub fn transition_routine_state(
        &self,
        routine_id: &str,
        next: RoutineState,
        enabled_override: Option<bool>,
        next_run_at_override: Option<Option<String>>,
    ) -> Result<BackgroundRoutineRecord, AutomationError> {
        let mut rec = self.get_routine(routine_id)?;
        if !can_transition_routine_state(rec.state, next) {
            return Err(AutomationError::InvalidTransition {
                from: rec.state.as_str().to_string(),
                to: next.as_str().to_string(),
            });
        }
        rec.state = next;
        if let Some(en) = enabled_override {
            rec.enabled = en;
        }
        if let Some(nr) = next_run_at_override {
            rec.next_run_at = nr;
        }
        rec.updated_at = now_utc_rfc3339();
        self.update_routine(&rec)?;
        Ok(rec)
    }

    pub fn delete_routine(&self, routine_id: &str) -> Result<bool, AutomationError> {
        let conn = self.conn.lock();
        let count = conn.execute(
            "DELETE FROM routines WHERE routine_id = ?1",
            params![routine_id],
        )?;
        if count > 0 {
            self.bump_mutation();
        }
        Ok(count > 0)
    }

    pub fn get_routine(
        &self,
        routine_id: &str,
    ) -> Result<BackgroundRoutineRecord, AutomationError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT routine_id, name, description, enabled, state, version, user_id,
                    trigger_json, workflow_template_json, allowed_tools_json, allowed_roots_json,
                    autonomy_profile, approval_policy, timezone, resolved_iana_timezone,
                    dst_behavior_note, missed_run_policy_json, overlap_policy_json,
                    limits_json, retry_policy_json, consecutive_failures, total_runs,
                    notify_on_start, idempotent_safe, created_at, updated_at, last_run_at, next_run_at
             FROM routines WHERE routine_id = ?1",
        )?;
        let mut rows = stmt.query(params![routine_id])?;
        let Some(row) = rows.next()? else {
            return Err(AutomationError::NotFound(routine_id.to_string()));
        };
        parse_routine_row(row)
    }

    /// Load valid routines cleanly and report any corrupted records individually without aborting all routines.
    pub fn list_routines_safe(
        &self,
    ) -> Result<(Vec<BackgroundRoutineRecord>, Vec<String>), AutomationError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT routine_id, name, description, enabled, state, version, user_id,
                    trigger_json, workflow_template_json, allowed_tools_json, allowed_roots_json,
                    autonomy_profile, approval_policy, timezone, resolved_iana_timezone,
                    dst_behavior_note, missed_run_policy_json, overlap_policy_json,
                    limits_json, retry_policy_json, consecutive_failures, total_runs,
                    notify_on_start, idempotent_safe, created_at, updated_at, last_run_at, next_run_at
             FROM routines ORDER BY updated_at DESC",
        )?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        let mut corrupted = Vec::new();
        while let Some(row) = rows.next()? {
            match parse_routine_row(row) {
                Ok(rec) => out.push(rec),
                Err(e) => corrupted.push(e.to_string()),
            }
        }
        Ok((out, corrupted))
    }

    pub fn list_routines(&self) -> Result<Vec<BackgroundRoutineRecord>, AutomationError> {
        let (list, _corrupted) = self.list_routines_safe()?;
        Ok(list)
    }

    /// Durable idempotency claim. Returns `true` if newly claimed, `false` if already processed/deduped.
    pub fn claim_idempotency_key(
        &self,
        idempotency_key: &str,
        routine_id: &str,
        routine_version: i64,
    ) -> Result<bool, AutomationError> {
        let conn = self.conn.lock();
        let inserted = conn.execute(
            "INSERT OR IGNORE INTO trigger_dedup_keys (idempotency_key, routine_id, routine_version, recorded_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![idempotency_key, routine_id, routine_version, now_utc_rfc3339()],
        )?;
        Ok(inserted > 0)
    }

    pub fn insert_run(&self, run: &RoutineRunRecord) -> Result<(), AutomationError> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO routine_runs (
                run_id, routine_id, routine_version, trigger_event_id, trigger_source,
                idempotency_key, trigger_timestamp, scheduled_timestamp, started_at, completed_at,
                workflow_id, state, result_summary, approval_state, approval_id, failure_info,
                retry_count, recursion_depth, resource_usage_json, correlation_id, created_at, updated_at
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5,
                ?6, ?7, ?8, ?9, ?10,
                ?11, ?12, ?13, ?14, ?15, ?16,
                ?17, ?18, ?19, ?20, ?21, ?22
            )",
            params![
                run.run_id,
                run.routine_id,
                run.routine_version,
                run.trigger_event_id,
                run.trigger_source,
                run.idempotency_key,
                run.trigger_timestamp,
                run.scheduled_timestamp,
                run.started_at,
                run.completed_at,
                run.workflow_id,
                run.state.as_str(),
                run.result_summary.as_deref().map(redact_secrets_str),
                run.approval_state,
                run.approval_id,
                run.failure_info.as_deref().map(redact_secrets_str),
                run.retry_count,
                run.recursion_depth,
                serde_json::to_string(&redact_secrets(&run.resource_usage_json))?,
                run.correlation_id,
                run.created_at,
                run.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn update_run(&self, run: &RoutineRunRecord) -> Result<(), AutomationError> {
        let conn = self.conn.lock();
        let changed = conn.execute(
            "UPDATE routine_runs SET
                started_at = ?2, completed_at = ?3, workflow_id = ?4, state = ?5,
                result_summary = ?6, approval_state = ?7, approval_id = ?8,
                failure_info = ?9, retry_count = ?10, resource_usage_json = ?11, updated_at = ?12
             WHERE run_id = ?1",
            params![
                run.run_id,
                run.started_at,
                run.completed_at,
                run.workflow_id,
                run.state.as_str(),
                run.result_summary.as_deref().map(redact_secrets_str),
                run.approval_state,
                run.approval_id,
                run.failure_info.as_deref().map(redact_secrets_str),
                run.retry_count,
                serde_json::to_string(&redact_secrets(&run.resource_usage_json))?,
                run.updated_at,
            ],
        )?;
        if changed == 0 {
            return Err(AutomationError::RunNotFound(run.run_id.clone()));
        }
        Ok(())
    }

    pub fn get_run(&self, run_id: &str) -> Result<RoutineRunRecord, AutomationError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT run_id, routine_id, routine_version, trigger_event_id, trigger_source,
                    idempotency_key, trigger_timestamp, scheduled_timestamp, started_at, completed_at,
                    workflow_id, state, result_summary, approval_state, approval_id, failure_info,
                    retry_count, recursion_depth, resource_usage_json, correlation_id, created_at, updated_at
             FROM routine_runs WHERE run_id = ?1",
        )?;
        let mut rows = stmt.query(params![run_id])?;
        let Some(row) = rows.next()? else {
            return Err(AutomationError::RunNotFound(run_id.to_string()));
        };
        parse_run_row(row)
    }

    pub fn find_queued_run_by_idempotency(
        &self,
        routine_id: &str,
        idempotency_key: &str,
    ) -> Result<Option<RoutineRunRecord>, AutomationError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT run_id, routine_id, routine_version, trigger_event_id, trigger_source,
                    idempotency_key, trigger_timestamp, scheduled_timestamp, started_at, completed_at,
                    workflow_id, state, result_summary, approval_state, approval_id, failure_info,
                    retry_count, recursion_depth, resource_usage_json, correlation_id, created_at, updated_at
             FROM routine_runs
             WHERE routine_id = ?1 AND idempotency_key = ?2 AND state = 'Queued'
             ORDER BY created_at DESC LIMIT 1",
        )?;
        let mut rows = stmt.query(params![routine_id, idempotency_key])?;
        if let Some(row) = rows.next()? {
            Ok(Some(parse_run_row(row)?))
        } else {
            Ok(None)
        }
    }

    pub fn list_runs_for_routine(
        &self,
        routine_id: &str,
        limit: usize,
    ) -> Result<Vec<RoutineRunRecord>, AutomationError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT run_id, routine_id, routine_version, trigger_event_id, trigger_source,
                    idempotency_key, trigger_timestamp, scheduled_timestamp, started_at, completed_at,
                    workflow_id, state, result_summary, approval_state, approval_id, failure_info,
                    retry_count, recursion_depth, resource_usage_json, correlation_id, created_at, updated_at
             FROM routine_runs WHERE routine_id = ?1 ORDER BY created_at DESC LIMIT ?2",
        )?;
        let mut rows = stmt.query(params![routine_id, limit as i64])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            out.push(parse_run_row(r)?);
        }
        Ok(out)
    }

    pub fn list_active_runs(&self) -> Result<Vec<RoutineRunRecord>, AutomationError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT run_id, routine_id, routine_version, trigger_event_id, trigger_source,
                    idempotency_key, trigger_timestamp, scheduled_timestamp, started_at, completed_at,
                    workflow_id, state, result_summary, approval_state, approval_id, failure_info,
                    retry_count, recursion_depth, resource_usage_json, correlation_id, created_at, updated_at
             FROM routine_runs
             WHERE state IN ('Queued', 'Running', 'AwaitingApproval')
             ORDER BY created_at ASC",
        )?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            out.push(parse_run_row(r)?);
        }
        Ok(out)
    }

    pub fn list_recent_runs(&self, limit: usize) -> Result<Vec<RoutineRunRecord>, AutomationError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT run_id, routine_id, routine_version, trigger_event_id, trigger_source,
                    idempotency_key, trigger_timestamp, scheduled_timestamp, started_at, completed_at,
                    workflow_id, state, result_summary, approval_state, approval_id, failure_info,
                    retry_count, recursion_depth, resource_usage_json, correlation_id, created_at, updated_at
             FROM routine_runs ORDER BY created_at DESC LIMIT ?1",
        )?;
        let mut rows = stmt.query(params![limit as i64])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            out.push(parse_run_row(r)?);
        }
        Ok(out)
    }

    /// Append a redacted, monotonically sequenced event for `run_id` inside a transaction.
    pub fn append_event(
        &self,
        run_id: &str,
        routine_id: &str,
        event_type: &str,
        actor: &str,
        correlation_id: &str,
        payload: &Value,
    ) -> Result<RoutineEventRecord, AutomationError> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let next_seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM routine_events WHERE run_id = ?1",
            [run_id],
            |r| r.get(0),
        )?;
        let safe_payload = redact_secrets(payload);
        let payload_json = serde_json::to_string(&safe_payload)?;
        let created_at = now_utc_rfc3339();
        tx.execute(
            "INSERT INTO routine_events (run_id, routine_id, seq, event_type, actor, correlation_id, payload_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                run_id,
                routine_id,
                next_seq,
                event_type,
                actor,
                correlation_id,
                payload_json,
                created_at
            ],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(RoutineEventRecord {
            id,
            run_id: run_id.to_string(),
            routine_id: routine_id.to_string(),
            seq: next_seq,
            event_type: event_type.to_string(),
            actor: actor.to_string(),
            correlation_id: correlation_id.to_string(),
            payload: safe_payload,
            created_at,
        })
    }

    pub fn list_events_for_routine(
        &self,
        routine_id: &str,
        since_id: i64,
        limit: usize,
    ) -> Result<Vec<RoutineEventRecord>, AutomationError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT id, run_id, routine_id, seq, event_type, actor, correlation_id, payload_json, created_at
             FROM routine_events WHERE routine_id = ?1 AND id > ?2 ORDER BY id ASC LIMIT ?3",
        )?;
        let mut rows = stmt.query(params![routine_id, since_id, limit as i64])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let p_str: String = r.get(7)?;
            let payload: Value = serde_json::from_str(&p_str).unwrap_or_else(|_| json!({}));
            out.push(RoutineEventRecord {
                id: r.get(0)?,
                run_id: r.get(1)?,
                routine_id: r.get(2)?,
                seq: r.get(3)?,
                event_type: r.get(4)?,
                actor: r.get(5)?,
                correlation_id: r.get(6)?,
                payload,
                created_at: r.get(8)?,
            });
        }
        Ok(out)
    }

    /// Enqueue an overlapping trigger while enforcing global backpressure (`MAX_QUEUED_TRIGGERS_GLOBAL`).
    pub fn enqueue_trigger(
        &self,
        item: &QueuedTriggerRecord,
        max_global: usize,
    ) -> Result<(), AutomationError> {
        let conn = self.conn.lock();
        let current: i64 =
            conn.query_row("SELECT COUNT(*) FROM queued_triggers", [], |r| r.get(0))?;
        if (current as usize) >= max_global.min(MAX_QUEUED_TRIGGERS_GLOBAL) {
            return Err(AutomationError::QuotaExceeded(format!(
                "Trigger queue capacity ({max_global}) reached; backpressure rejecting excess trigger."
            )));
        }
        conn.execute(
            "INSERT INTO queued_triggers (
                queue_id, routine_id, routine_version, trigger_event_id, trigger_source,
                idempotency_key, scheduled_for_utc, payload_json, recursion_depth, enqueued_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                item.queue_id,
                item.routine_id,
                item.routine_version,
                item.trigger_event_id,
                item.trigger_source,
                item.idempotency_key,
                item.scheduled_for_utc,
                serde_json::to_string(&redact_secrets(&item.payload_json))?,
                item.recursion_depth,
                item.enqueued_at,
            ],
        )?;
        Ok(())
    }

    pub fn count_queued_for_routine(&self, routine_id: &str) -> Result<usize, AutomationError> {
        let conn = self.conn.lock();
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM queued_triggers WHERE routine_id = ?1",
            [routine_id],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    }

    pub fn list_queued_triggers(&self) -> Result<Vec<QueuedTriggerRecord>, AutomationError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT queue_id, routine_id, routine_version, trigger_event_id, trigger_source,
                    idempotency_key, scheduled_for_utc, payload_json, recursion_depth, enqueued_at
             FROM queued_triggers ORDER BY enqueued_at ASC",
        )?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let p_str: String = r.get(7)?;
            let payload_json = serde_json::from_str(&p_str).unwrap_or_else(|_| json!({}));
            out.push(QueuedTriggerRecord {
                queue_id: r.get(0)?,
                routine_id: r.get(1)?,
                routine_version: r.get(2)?,
                trigger_event_id: r.get(3)?,
                trigger_source: r.get(4)?,
                idempotency_key: r.get(5)?,
                scheduled_for_utc: r.get(6)?,
                payload_json,
                recursion_depth: r.get(8)?,
                enqueued_at: r.get(9)?,
            });
        }
        Ok(out)
    }

    pub fn pop_queued_trigger(&self, queue_id: &str) -> Result<(), AutomationError> {
        let conn = self.conn.lock();
        conn.execute(
            "DELETE FROM queued_triggers WHERE queue_id = ?1",
            [queue_id],
        )?;
        Ok(())
    }

    pub fn count_runs_since(
        &self,
        routine_id: &str,
        since_rfc3339: &str,
    ) -> Result<u32, AutomationError> {
        let conn = self.conn.lock();
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM routine_runs
             WHERE routine_id = ?1 AND created_at >= ?2 AND state != 'Skipped'",
            params![routine_id, since_rfc3339],
            |r| r.get(0),
        )?;
        Ok(n as u32)
    }

    /// Insert or update the health status of a routine's event source (filesystem watcher / condition monitor).
    pub fn upsert_source_health(&self, h: &EventSourceHealth) -> Result<(), AutomationError> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO event_source_health (source_id, routine_id, source_kind, healthy, status, detail, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(source_id) DO UPDATE SET
                routine_id = excluded.routine_id,
                source_kind = excluded.source_kind,
                healthy = excluded.healthy,
                status = excluded.status,
                detail = excluded.detail,
                updated_at = excluded.updated_at",
            params![
                h.source_id,
                h.routine_id,
                h.source_kind,
                if h.healthy { 1 } else { 0 },
                h.status,
                redact_secrets_str(&h.detail),
                h.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_source_health(&self) -> Result<Vec<EventSourceHealth>, AutomationError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT source_id, routine_id, source_kind, healthy, status, detail, updated_at
             FROM event_source_health ORDER BY updated_at DESC",
        )?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let h_i: i64 = r.get(3)?;
            out.push(EventSourceHealth {
                source_id: r.get(0)?,
                routine_id: r.get(1)?,
                source_kind: r.get(2)?,
                healthy: h_i != 0,
                status: r.get(4)?,
                detail: r.get(5)?,
                updated_at: r.get(6)?,
            });
        }
        Ok(out)
    }

    pub fn add_notification(
        &self,
        routine_id: Option<&str>,
        run_id: Option<&str>,
        category: &str,
        title: &str,
        message: &str,
        severity: &str,
    ) -> Result<RoutineNotification, AutomationError> {
        let rec = RoutineNotification {
            notification_id: format!("ntf_{}", Uuid::new_v4().simple()),
            routine_id: routine_id.map(ToOwned::to_owned),
            run_id: run_id.map(ToOwned::to_owned),
            category: category.to_string(),
            title: redact_secrets_str(title),
            message: redact_secrets_str(message),
            severity: severity.to_string(),
            acknowledged: false,
            created_at: now_utc_rfc3339(),
        };
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO notifications (notification_id, routine_id, run_id, category, title, message, severity, acknowledged, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8)",
            params![
                rec.notification_id,
                rec.routine_id,
                rec.run_id,
                rec.category,
                rec.title,
                rec.message,
                rec.severity,
                rec.created_at,
            ],
        )?;
        Ok(rec)
    }

    pub fn list_notifications(
        &self,
        limit: usize,
    ) -> Result<Vec<RoutineNotification>, AutomationError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT notification_id, routine_id, run_id, category, title, message, severity, acknowledged, created_at
             FROM notifications ORDER BY created_at DESC LIMIT ?1",
        )?;
        let mut rows = stmt.query(params![limit as i64])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let ack: i64 = r.get(7)?;
            out.push(RoutineNotification {
                notification_id: r.get(0)?,
                routine_id: r.get(1)?,
                run_id: r.get(2)?,
                category: r.get(3)?,
                title: r.get(4)?,
                message: r.get(5)?,
                severity: r.get(6)?,
                acknowledged: ack != 0,
                created_at: r.get(8)?,
            });
        }
        Ok(out)
    }

    pub fn set_setting(&self, key: &str, value: &Value) -> Result<(), AutomationError> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO automation_settings (key, value_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![key, serde_json::to_string(value)?, now_utc_rfc3339()],
        )?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<Value>, AutomationError> {
        let conn = self.conn.lock();
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM automation_settings WHERE key = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()?;
        match raw {
            Some(s) => Ok(Some(serde_json::from_str(&s)?)),
            None => Ok(None),
        }
    }

    pub fn is_global_paused(&self) -> Result<bool, AutomationError> {
        Ok(self
            .get_setting("global_paused")?
            .and_then(|v| v.as_bool())
            .unwrap_or(false))
    }

    pub fn set_global_paused(&self, paused: bool) -> Result<(), AutomationError> {
        self.set_setting("global_paused", &json!(paused))?;
        self.bump_mutation();
        Ok(())
    }

    pub fn get_notification_preferences(&self) -> Result<NotificationPreferences, AutomationError> {
        match self.get_setting("notification_preferences")? {
            Some(v) => Ok(serde_json::from_value(v).unwrap_or_default()),
            None => Ok(NotificationPreferences::default()),
        }
    }

    pub fn set_notification_preferences(
        &self,
        prefs: &NotificationPreferences,
    ) -> Result<(), AutomationError> {
        self.set_setting("notification_preferences", &serde_json::to_value(prefs)?)
    }
}

fn parse_routine_row(r: &rusqlite::Row<'_>) -> Result<BackgroundRoutineRecord, AutomationError> {
    let routine_id: String = r.get(0)?;
    let corrupt = |msg: String| AutomationError::CorruptedRecord {
        id: routine_id.clone(),
        reason: msg,
    };
    let enabled_i: i64 = r.get(3)?;
    let state_s: String = r.get(4)?;
    let state = RoutineState::parse_str(&state_s)
        .ok_or_else(|| corrupt(format!("Invalid routine state '{state_s}'")))?;
    let trigger_s: String = r.get(7)?;
    let trigger: TriggerDefinition =
        serde_json::from_str(&trigger_s).map_err(|e| corrupt(format!("trigger_json: {e}")))?;
    let tpl_s: String = r.get(8)?;
    let workflow_template: WorkflowTemplateSpec = serde_json::from_str(&tpl_s)
        .map_err(|e| corrupt(format!("workflow_template_json: {e}")))?;
    let tools_s: String = r.get(9)?;
    let allowed_tools: Vec<String> =
        serde_json::from_str(&tools_s).map_err(|e| corrupt(format!("allowed_tools_json: {e}")))?;
    let roots_s: String = r.get(10)?;
    let allowed_roots: Vec<String> =
        serde_json::from_str(&roots_s).map_err(|e| corrupt(format!("allowed_roots_json: {e}")))?;
    let prof_s: String = r.get(11)?;
    let autonomy_profile: AutonomyProfile =
        serde_json::from_str(&prof_s).map_err(|e| corrupt(format!("autonomy_profile: {e}")))?;
    let appr_s: String = r.get(12)?;
    let approval_policy: ApprovalPolicy =
        serde_json::from_str(&appr_s).map_err(|e| corrupt(format!("approval_policy: {e}")))?;
    let missed_s: String = r.get(16)?;
    let missed_run_policy: MissedRunPolicy =
        serde_json::from_str(&missed_s).map_err(|e| corrupt(format!("missed_run_policy: {e}")))?;
    let overlap_s: String = r.get(17)?;
    let overlap_policy: OverlapPolicy =
        serde_json::from_str(&overlap_s).map_err(|e| corrupt(format!("overlap_policy: {e}")))?;
    let limits_s: String = r.get(18)?;
    let limits: ExecutionLimits =
        serde_json::from_str(&limits_s).map_err(|e| corrupt(format!("limits: {e}")))?;
    let retry_s: String = r.get(19)?;
    let retry_policy: RetryPolicy =
        serde_json::from_str(&retry_s).map_err(|e| corrupt(format!("retry_policy: {e}")))?;
    let total_runs_i: i64 = r.get(21)?;
    let notify_i: i64 = r.get(22)?;
    let idem_i: i64 = r.get(23)?;

    Ok(BackgroundRoutineRecord {
        routine_id,
        name: r.get(1)?,
        description: r.get(2)?,
        enabled: enabled_i != 0,
        state,
        version: r.get(5)?,
        user_id: r.get(6)?,
        trigger,
        workflow_template,
        allowed_tools,
        allowed_roots,
        autonomy_profile,
        approval_policy,
        timezone: r.get(13)?,
        resolved_iana_timezone: r.get(14)?,
        dst_behavior_note: r.get(15)?,
        missed_run_policy,
        overlap_policy,
        limits,
        retry_policy,
        consecutive_failures: r.get(20)?,
        total_runs: total_runs_i.max(0) as u64,
        notify_on_start: notify_i != 0,
        idempotent_safe: idem_i != 0,
        created_at: r.get(24)?,
        updated_at: r.get(25)?,
        last_run_at: r.get(26)?,
        next_run_at: r.get(27)?,
    })
}

fn parse_run_row(r: &rusqlite::Row<'_>) -> Result<RoutineRunRecord, AutomationError> {
    let run_id: String = r.get(0)?;
    let state_s: String = r.get(11)?;
    let state =
        RoutineRunState::parse_str(&state_s).ok_or_else(|| AutomationError::CorruptedRecord {
            id: run_id.clone(),
            reason: format!("Invalid run state '{state_s}'"),
        })?;
    let usage_s: String = r.get(18)?;
    let resource_usage_json = serde_json::from_str(&usage_s).unwrap_or_else(|_| json!({}));

    Ok(RoutineRunRecord {
        run_id,
        routine_id: r.get(1)?,
        routine_version: r.get(2)?,
        trigger_event_id: r.get(3)?,
        trigger_source: r.get(4)?,
        idempotency_key: r.get(5)?,
        trigger_timestamp: r.get(6)?,
        scheduled_timestamp: r.get(7)?,
        started_at: r.get(8)?,
        completed_at: r.get(9)?,
        workflow_id: r.get(10)?,
        state,
        result_summary: r.get(12)?,
        approval_state: r.get(13)?,
        approval_id: r.get(14)?,
        failure_info: r.get(15)?,
        retry_count: r.get(16)?,
        recursion_depth: r.get(17)?,
        resource_usage_json,
        correlation_id: r.get(19)?,
        created_at: r.get(20)?,
        updated_at: r.get(21)?,
    })
}
