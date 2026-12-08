//! SQLite persistence layer (`WorkflowStore`) for SON V4 durable workflows.
//!
//! # Role in SON
//! Manages all transactional reads/writes to `son_workflows.db`: workflow headers, DAG step
//! records, append-only monotonically sequenced `workflow_events`, HMAC-bound `workflow_approvals`,
//! and recovery `workflow_checkpoints`.
//!
//! # Persistence, Security & Concurrency Invariants
//! - Configured with SQLite WAL mode, `PRAGMA foreign_keys = ON`, and `busy_timeout = 5000`;
//!   access is serialized through a `parking_lot::Mutex<Connection>` so multi-step updates
//!   (state transition + event append + checkpoint) commit atomically.
//! - Secret redaction (`redact_secrets`) is applied before persisting plan arguments, step
//!   outputs, event payloads, and checkpoint context; `args_hash` is computed from canonicalized
//!   redacted arguments.
//! - Invalid state/step transitions are rejected inside the transaction and logged as
//!   `InvalidTransitionRejected` events before returning `WorkflowError`.

use crate::error::WorkflowError;
use crate::migrations::{run_migrations, schema_version};
use crate::model::{
    compute_progress, now_iso, FailureKind, WorkflowApprovalRecord, WorkflowCheckpoint,
    WorkflowDetail, WorkflowEvent, WorkflowPlan, WorkflowRecord, WorkflowStepRecord,
};
use crate::state::{StepStatus, WorkflowState};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};
use son_security::audit::{canonical_args_hash, redact_secrets};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Durable SQLite store for SON V4 workflows, steps, append-only monotonic events,
/// workflow-scoped HMAC approval records, and recovery checkpoints (`<memory_dir>/son_workflows.db`).
#[derive(Debug)]
pub struct WorkflowStore {
    db_path: PathBuf,
    conn: Mutex<Connection>,
}

impl WorkflowStore {
    /// Open or create the workflow SQLite database, apply WAL pragmas, and run schema migrations.
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self, WorkflowError> {
        let path = db_path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut conn = Connection::open(&path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA temp_store = MEMORY;
             PRAGMA busy_timeout = 5000;",
        )?;
        run_migrations(&mut conn)?;
        Ok(Self {
            db_path: path,
            conn: Mutex::new(conn),
        })
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn schema_version(&self) -> Result<i64, WorkflowError> {
        let guard = self.conn.lock();
        schema_version(&guard)
    }

    /// Insert a new workflow header and append its initial `WorkflowCreated` event atomically.
    pub fn create_workflow(
        &self,
        record: &WorkflowRecord,
        actor: &str,
    ) -> Result<(), WorkflowError> {
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        tx.execute(
            "INSERT INTO workflows (
                workflow_id, objective, state, correlation_id, user_id, session_id,
                planner_model, plan_version, plan_json, summary, error_message,
                revision, boot_id, created_at, updated_at, started_at, completed_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            params![
                record.workflow_id,
                record.objective,
                record.state.as_str(),
                record.correlation_id,
                record.user_id,
                record.session_id,
                record.planner_model,
                record.plan_version,
                record.summary,
                record.error_message,
                record.revision,
                record.boot_id,
                record.created_at,
                record.updated_at,
                record.started_at,
                record.completed_at,
            ],
        )?;
        append_event_tx(
            &tx,
            &record.workflow_id,
            "WorkflowCreated",
            None,
            actor,
            &record.correlation_id,
            &json!({ "objective": record.objective, "state": record.state.as_str() }),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Atomically validate and apply a workflow state transition, recording an event (or `InvalidTransitionRejected` on error).
    #[allow(clippy::too_many_arguments)]
    pub fn transition_workflow(
        &self,
        workflow_id: &str,
        next_state: WorkflowState,
        error_message: Option<&str>,
        summary: Option<&str>,
        event_type: &str,
        actor: &str,
        payload: &Value,
    ) -> Result<WorkflowRecord, WorkflowError> {
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        let current = get_workflow_tx(&tx, workflow_id)?;
        if let Err(err) = current.state.transition(next_state) {
            append_event_tx(
                &tx,
                workflow_id,
                "InvalidTransitionRejected",
                None,
                actor,
                &current.correlation_id,
                &json!({ "from": current.state.as_str(), "to": next_state.as_str() }),
            )?;
            tx.commit()?;
            return Err(err);
        }

        let now = now_iso();
        let started_at = if next_state == WorkflowState::Running && current.started_at.is_none() {
            Some(now.clone())
        } else {
            current.started_at.clone()
        };
        let completed_at = if next_state.is_terminal() {
            Some(now.clone())
        } else {
            None
        };
        let new_summary = summary.map(ToOwned::to_owned).or(current.summary);
        let new_error = error_message.map(ToOwned::to_owned);

        tx.execute(
            "UPDATE workflows SET state = ?1, error_message = ?2, summary = ?3, updated_at = ?4, started_at = ?5, completed_at = ?6 WHERE workflow_id = ?7",
            params![
                next_state.as_str(),
                new_error,
                new_summary,
                now,
                started_at,
                completed_at,
                workflow_id,
            ],
        )?;
        append_event_tx(
            &tx,
            workflow_id,
            event_type,
            None,
            actor,
            &current.correlation_id,
            payload,
        )?;
        let updated = get_workflow_tx(&tx, workflow_id)?;
        tx.commit()?;
        Ok(updated)
    }

    /// Replace workflow steps with a validated plan, bump revision on replan, redact secrets, and write a checkpoint.
    #[allow(clippy::too_many_arguments)]
    pub fn store_validated_plan(
        &self,
        workflow_id: &str,
        plan: &WorkflowPlan,
        next_state: WorkflowState,
        actor: &str,
        boot_id: &str,
        increment_revision: bool,
    ) -> Result<WorkflowDetail, WorkflowError> {
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        let current = get_workflow_tx(&tx, workflow_id)?;
        current.state.transition(next_state)?;

        let plan_json = serde_json::to_string(&redact_plan(plan))?;
        let now = now_iso();
        let rev = if increment_revision {
            current.revision + 1
        } else {
            current.revision
        };

        tx.execute(
            "UPDATE workflows SET state = ?1, planner_model = ?2, plan_version = ?3, plan_json = ?4, summary = ?5, error_message = NULL, revision = ?6, boot_id = ?7, updated_at = ?8, completed_at = NULL WHERE workflow_id = ?9",
            params![
                next_state.as_str(),
                plan.planner_model,
                plan.schema_version,
                plan_json,
                plan.summary,
                rev,
                boot_id,
                now,
                workflow_id,
            ],
        )?;

        tx.execute(
            "DELETE FROM workflow_steps WHERE workflow_id = ?1",
            [workflow_id],
        )?;

        for (idx, step) in plan.steps.iter().enumerate() {
            let redacted_args = redact_secrets(&step.arguments);
            let args_json = serde_json::to_string(&redacted_args)?;
            let args_hash = canonical_args_hash(&redacted_args);
            let deps_json = serde_json::to_string(&step.dependencies)?;
            let cond_json = serde_json::to_string(&step.completion_condition)?;
            let initial_status = if step.requires_approval {
                StepStatus::WaitingApproval
            } else {
                StepStatus::Pending
            };

            tx.execute(
                "INSERT INTO workflow_steps (
                    workflow_id, step_id, seq_order, title, description, tool_name,
                    arguments_json, args_hash, dependencies_json, expected_result, risk_tier,
                    requires_approval, retry_eligible, idempotent, max_retries, retry_count,
                    timeout_seconds, required, completion_condition_json, status
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, 0, ?16, ?17, ?18, ?19)",
                params![
                    workflow_id,
                    step.step_id,
                    idx as i64,
                    step.title,
                    step.description,
                    step.tool_name,
                    args_json,
                    args_hash,
                    deps_json,
                    step.expected_result,
                    step.risk_tier,
                    step.requires_approval as i64,
                    step.retry_eligible as i64,
                    step.idempotent as i64,
                    step.max_retries as i64,
                    step.timeout_seconds,
                    step.required as i64,
                    cond_json,
                    initial_status.as_str(),
                ],
            )?;
        }

        append_event_tx(
            &tx,
            workflow_id,
            "PlanGenerated",
            None,
            actor,
            &current.correlation_id,
            &json!({ "planner_model": plan.planner_model, "step_count": plan.steps.len(), "revision": rev }),
        )?;
        let last_seq = append_event_tx(
            &tx,
            workflow_id,
            "PlanValidated",
            None,
            actor,
            &current.correlation_id,
            &json!({ "next_state": next_state.as_str() }),
        )?;

        insert_checkpoint_tx(
            &tx,
            workflow_id,
            last_seq,
            next_state,
            &[],
            &[],
            &json!({}),
            boot_id,
        )?;
        tx.commit()?;
        drop(guard);
        self.get_workflow_detail(workflow_id)
    }

    /// Validate and persist a single step status transition plus optional redacted output and event.
    #[allow(clippy::too_many_arguments)]
    pub fn update_step_status(
        &self,
        workflow_id: &str,
        step_id: &str,
        next_status: StepStatus,
        output: Option<&Value>,
        error_message: Option<&str>,
        failure_kind: Option<FailureKind>,
        duration_ms: Option<f64>,
        verified: bool,
        retry_count: Option<u32>,
        event_type: Option<&str>,
        actor: &str,
    ) -> Result<WorkflowStepRecord, WorkflowError> {
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        let wf = get_workflow_tx(&tx, workflow_id)?;
        let step = get_step_tx(&tx, workflow_id, step_id)?;
        step.status.transition(step_id, next_status)?;

        let now = now_iso();
        let started_at = if next_status == StepStatus::Running && step.started_at.is_none() {
            Some(now.clone())
        } else {
            step.started_at.clone()
        };
        let completed_at = if matches!(
            next_status,
            StepStatus::Succeeded
                | StepStatus::Failed
                | StepStatus::Skipped
                | StepStatus::Cancelled
        ) {
            Some(now.clone())
        } else {
            None
        };
        let output_json = match output {
            Some(val) => Some(serde_json::to_string(&redact_secrets(val))?),
            None => None,
        };
        let new_retry = retry_count.unwrap_or(step.retry_count);

        tx.execute(
            "UPDATE workflow_steps
             SET status = ?1, started_at = ?2, completed_at = ?3, duration_ms = ?4,
                 output_json = COALESCE(?5, output_json), error_message = ?6,
                 failure_kind = ?7, verified = ?8, retry_count = ?9
             WHERE workflow_id = ?10 AND step_id = ?11",
            params![
                next_status.as_str(),
                started_at,
                completed_at,
                duration_ms,
                output_json,
                error_message,
                failure_kind.map(|f| f.as_str()),
                verified as i64,
                new_retry as i64,
                workflow_id,
                step_id,
            ],
        )?;
        tx.execute(
            "UPDATE workflows SET updated_at = ?1, boot_id = boot_id WHERE workflow_id = ?2",
            params![now, workflow_id],
        )?;

        if let Some(ev) = event_type {
            append_event_tx(
                &tx,
                workflow_id,
                ev,
                Some(step_id),
                actor,
                &wf.correlation_id,
                &json!({
                    "status": next_status.as_str(),
                    "verified": verified,
                    "retry_count": new_retry,
                    "error": error_message,
                }),
            )?;
        }

        let updated = get_step_tx(&tx, workflow_id, step_id)?;
        tx.commit()?;
        Ok(updated)
    }

    /// Persist a new workflow-scoped approval record and emit `ApprovalRequested`.
    pub fn insert_approval_record(
        &self,
        rec: &WorkflowApprovalRecord,
        correlation_id: &str,
        actor: &str,
    ) -> Result<(), WorkflowError> {
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        tx.execute(
            "INSERT INTO workflow_approvals (
                approval_id, workflow_id, step_id, tool_name, args_hash, user_id, session_id,
                risk_tier, status, hmac_binding, boot_id, requested_at, expires_at,
                resolved_at, resolved_by, consumed_at, reason
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            params![
                rec.approval_id,
                rec.workflow_id,
                rec.step_id,
                rec.tool_name,
                rec.args_hash,
                rec.user_id,
                rec.session_id,
                rec.risk_tier,
                rec.status,
                rec.hmac_binding,
                rec.boot_id,
                rec.requested_at,
                rec.expires_at,
                rec.resolved_at,
                rec.resolved_by,
                rec.consumed_at,
                rec.reason,
            ],
        )?;
        append_event_tx(
            &tx,
            &rec.workflow_id,
            "ApprovalRequested",
            Some(&rec.step_id),
            actor,
            correlation_id,
            &json!({
                "approval_id": rec.approval_id,
                "tool_name": rec.tool_name,
                "risk_tier": rec.risk_tier,
                "expires_at": rec.expires_at,
            }),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Resolve a `PENDING` approval record to `APPROVED` or `DENIED` and emit the matching event.
    pub fn resolve_approval_record(
        &self,
        approval_id: &str,
        approved: bool,
        actor: &str,
        reason: Option<&str>,
    ) -> Result<WorkflowApprovalRecord, WorkflowError> {
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        let existing = get_approval_tx(&tx, approval_id)?;
        if existing.status != "PENDING" {
            return Err(WorkflowError::SecurityRejected(format!(
                "Approval '{}' is already in status '{}'.",
                approval_id, existing.status
            )));
        }
        let now_str = now_iso();
        let next_status = if approved { "APPROVED" } else { "DENIED" };
        tx.execute(
            "UPDATE workflow_approvals SET status = ?1, resolved_at = ?2, resolved_by = ?3, reason = ?4 WHERE approval_id = ?5",
            params![next_status, now_str, actor, reason, approval_id],
        )?;
        let wf = get_workflow_tx(&tx, &existing.workflow_id)?;
        append_event_tx(
            &tx,
            &existing.workflow_id,
            if approved {
                "ApprovalGranted"
            } else {
                "ApprovalRejected"
            },
            Some(&existing.step_id),
            actor,
            &wf.correlation_id,
            &json!({ "approval_id": approval_id, "approved": approved, "reason": reason }),
        )?;
        let updated = get_approval_tx(&tx, approval_id)?;
        tx.commit()?;
        Ok(updated)
    }

    /// Atomically mark an `APPROVED` approval as `CONSUMED` to enforce single-use replay protection.
    pub fn consume_approval_record(&self, approval_id: &str) -> Result<(), WorkflowError> {
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        let affected = tx.execute(
            "UPDATE workflow_approvals SET status = 'CONSUMED', consumed_at = ?1 WHERE approval_id = ?2 AND status = 'APPROVED'",
            params![now_iso(), approval_id],
        )?;
        if affected == 0 {
            return Err(WorkflowError::SecurityRejected(format!(
                "Failed to consume approval '{approval_id}'; missing, already consumed, or not approved."
            )));
        }
        tx.commit()?;
        Ok(())
    }

    /// Expire any `PENDING` or `APPROVED` approvals from an earlier `boot_id` or past `expires_at`.
    pub fn expire_stale_approvals(
        &self,
        workflow_id: &str,
        current_boot_id: &str,
        now_epoch: f64,
    ) -> Result<usize, WorkflowError> {
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        let count = tx.execute(
            "UPDATE workflow_approvals
             SET status = 'EXPIRED', reason = 'Backend restarted or approval TTL elapsed'
             WHERE workflow_id = ?1 AND status IN ('PENDING', 'APPROVED')
               AND (boot_id != ?2 OR expires_at < ?3)",
            params![workflow_id, current_boot_id, now_epoch],
        )?;
        tx.commit()?;
        Ok(count)
    }

    /// Snapshot completed and in-flight step IDs alongside the latest event sequence into `workflow_checkpoints`.
    pub fn write_checkpoint(
        &self,
        workflow_id: &str,
        boot_id: &str,
        context: &Value,
    ) -> Result<WorkflowCheckpoint, WorkflowError> {
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        let wf = get_workflow_tx(&tx, workflow_id)?;
        let steps = list_steps_tx(&tx, workflow_id)?;
        let completed: Vec<String> = steps
            .iter()
            .filter(|s| matches!(s.status, StepStatus::Succeeded | StepStatus::Skipped))
            .map(|s| s.step_id.clone())
            .collect();
        let in_flight: Vec<String> = steps
            .iter()
            .filter(|s| s.status == StepStatus::Running)
            .map(|s| s.step_id.clone())
            .collect();
        let last_seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM workflow_events WHERE workflow_id = ?1",
            [workflow_id],
            |r| r.get(0),
        )?;
        let cp = insert_checkpoint_tx(
            &tx,
            workflow_id,
            last_seq,
            wf.state,
            &completed,
            &in_flight,
            context,
            boot_id,
        )?;
        tx.commit()?;
        Ok(cp)
    }

    /// Append a redacted, monotonically sequenced event directly to `workflow_events`.
    pub fn record_event(
        &self,
        workflow_id: &str,
        event_type: &str,
        step_id: Option<&str>,
        actor: &str,
        correlation_id: &str,
        payload: &Value,
    ) -> Result<i64, WorkflowError> {
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        let seq = append_event_tx(
            &tx,
            workflow_id,
            event_type,
            step_id,
            actor,
            correlation_id,
            payload,
        )?;
        tx.commit()?;
        Ok(seq)
    }

    pub fn list_workflows(
        &self,
        state_filter: Option<WorkflowState>,
        limit: usize,
    ) -> Result<Vec<WorkflowRecord>, WorkflowError> {
        let guard = self.conn.lock();
        let lim = limit.clamp(1, 200) as i64;
        if let Some(st) = state_filter {
            let mut stmt = guard.prepare(
                "SELECT workflow_id, objective, state, correlation_id, user_id, session_id,
                        planner_model, plan_version, summary, error_message, revision, boot_id,
                        created_at, updated_at, started_at, completed_at
                 FROM workflows WHERE state = ?1 ORDER BY updated_at DESC LIMIT ?2",
            )?;
            let rows = stmt
                .query_map(params![st.as_str(), lim], map_workflow_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        } else {
            let mut stmt = guard.prepare(
                "SELECT workflow_id, objective, state, correlation_id, user_id, session_id,
                        planner_model, plan_version, summary, error_message, revision, boot_id,
                        created_at, updated_at, started_at, completed_at
                 FROM workflows ORDER BY updated_at DESC LIMIT ?1",
            )?;
            let rows = stmt
                .query_map(params![lim], map_workflow_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        }
    }

    pub fn list_incomplete_workflows(&self) -> Result<Vec<WorkflowRecord>, WorkflowError> {
        let guard = self.conn.lock();
        let mut stmt = guard.prepare(
            "SELECT workflow_id, objective, state, correlation_id, user_id, session_id,
                    planner_model, plan_version, summary, error_message, revision, boot_id,
                    created_at, updated_at, started_at, completed_at
             FROM workflows
             WHERE state NOT IN ('Completed', 'Failed', 'Cancelled')
             ORDER BY created_at ASC",
        )?;
        let rows = stmt
            .query_map([], map_workflow_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get_workflow_detail(&self, workflow_id: &str) -> Result<WorkflowDetail, WorkflowError> {
        let guard = self.conn.lock();
        let workflow = get_workflow_tx(&guard, workflow_id)?;
        let steps = list_steps_tx(&guard, workflow_id)?;
        let approvals = list_approvals_tx(&guard, workflow_id)?;
        let latest_checkpoint = get_latest_checkpoint_tx(&guard, workflow_id)?;
        let progress = compute_progress(&steps);
        Ok(WorkflowDetail {
            workflow,
            steps,
            approvals,
            latest_checkpoint,
            progress,
        })
    }

    pub fn get_events(
        &self,
        workflow_id: &str,
        since_seq: i64,
        limit: usize,
    ) -> Result<Vec<WorkflowEvent>, WorkflowError> {
        let guard = self.conn.lock();
        let lim = limit.clamp(1, 500) as i64;
        let mut stmt = guard.prepare(
            "SELECT id, workflow_id, seq, event_type, step_id, actor, correlation_id, payload_json, created_at
             FROM workflow_events
             WHERE workflow_id = ?1 AND seq > ?2
             ORDER BY seq ASC LIMIT ?3",
        )?;
        let rows = stmt
            .query_map(params![workflow_id, since_seq, lim], |r| {
                let payload_str: String = r.get(7)?;
                let payload = serde_json::from_str(&payload_str).unwrap_or(Value::Null);
                Ok(WorkflowEvent {
                    id: r.get(0)?,
                    workflow_id: r.get(1)?,
                    seq: r.get(2)?,
                    event_type: r.get(3)?,
                    step_id: r.get(4)?,
                    actor: r.get(5)?,
                    correlation_id: r.get(6)?,
                    payload,
                    created_at: r.get(8)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn get_approval(&self, approval_id: &str) -> Result<WorkflowApprovalRecord, WorkflowError> {
        let guard = self.conn.lock();
        get_approval_tx(&guard, approval_id)
    }

    pub fn update_workflow_boot_id(
        &self,
        workflow_id: &str,
        boot_id: &str,
    ) -> Result<(), WorkflowError> {
        let guard = self.conn.lock();
        guard.execute(
            "UPDATE workflows SET boot_id = ?1, updated_at = ?2 WHERE workflow_id = ?3",
            params![boot_id, now_iso(), workflow_id],
        )?;
        Ok(())
    }

    /// Reset a `Failed` or `RecoveryRequired` step back to `Pending` for manual or automatic retry.
    pub fn reset_step_for_retry(
        &self,
        workflow_id: &str,
        step_id: &str,
        increment_retry: bool,
        actor: &str,
    ) -> Result<WorkflowStepRecord, WorkflowError> {
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        let wf = get_workflow_tx(&tx, workflow_id)?;
        let step = get_step_tx(&tx, workflow_id, step_id)?;
        step.status.transition(step_id, StepStatus::Pending)?;
        let next_retry = if increment_retry {
            step.retry_count + 1
        } else {
            step.retry_count
        };
        tx.execute(
            "UPDATE workflow_steps SET status = 'Pending', error_message = NULL, failure_kind = NULL, verified = 0, retry_count = ?1 WHERE workflow_id = ?2 AND step_id = ?3",
            params![next_retry as i64, workflow_id, step_id],
        )?;
        append_event_tx(
            &tx,
            workflow_id,
            "StepRetryQueued",
            Some(step_id),
            actor,
            &wf.correlation_id,
            &json!({ "retry_count": next_retry }),
        )?;
        let updated = get_step_tx(&tx, workflow_id, step_id)?;
        tx.commit()?;
        Ok(updated)
    }

    /// Flag a step as requiring approval and move `Pending`/`Ready` steps to `WaitingApproval`.
    pub fn set_step_requires_approval(
        &self,
        workflow_id: &str,
        step_id: &str,
    ) -> Result<WorkflowStepRecord, WorkflowError> {
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        let step = get_step_tx(&tx, workflow_id, step_id)?;
        let next_status = if step.status == StepStatus::Pending || step.status == StepStatus::Ready
        {
            StepStatus::WaitingApproval
        } else {
            step.status
        };
        tx.execute(
            "UPDATE workflow_steps SET requires_approval = 1, status = ?1 WHERE workflow_id = ?2 AND step_id = ?3",
            params![next_status.as_str(), workflow_id, step_id],
        )?;
        let updated = get_step_tx(&tx, workflow_id, step_id)?;
        tx.commit()?;
        Ok(updated)
    }

    /// Acquire or renew an exclusive execution lease for `workflow_id` with TTL `ttl_secs`.
    pub fn acquire_workflow_lease(
        &self,
        workflow_id: &str,
        holder_id: &str,
        boot_id: &str,
        ttl_secs: f64,
        now_epoch: f64,
    ) -> Result<bool, WorkflowError> {
        let mut guard = self.conn.lock();
        let tx = guard.transaction()?;
        let new_expires = now_epoch + ttl_secs.max(1.0);
        let existing: Option<(String, f64)> = tx
            .query_row(
                "SELECT holder_id, lease_expires_at FROM workflow_leases WHERE workflow_id = ?1",
                params![workflow_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match existing {
            None => {
                tx.execute(
                    "INSERT INTO workflow_leases (workflow_id, holder_id, boot_id, lease_expires_at, heartbeat_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![workflow_id, holder_id, boot_id, new_expires, now_iso()],
                )?;
                tx.commit()?;
                Ok(true)
            }
            Some((cur_holder, cur_exp)) if cur_holder == holder_id || cur_exp <= now_epoch => {
                tx.execute(
                    "UPDATE workflow_leases
                     SET holder_id = ?1, boot_id = ?2, lease_expires_at = ?3, heartbeat_at = ?4
                     WHERE workflow_id = ?5",
                    params![holder_id, boot_id, new_expires, now_iso(), workflow_id],
                )?;
                tx.commit()?;
                Ok(true)
            }
            Some(_) => Ok(false),
        }
    }

    /// Release a workflow execution lease owned by `holder_id`.
    pub fn release_workflow_lease(&self, workflow_id: &str, holder_id: &str) -> Result<(), WorkflowError> {
        let guard = self.conn.lock();
        guard.execute(
            "DELETE FROM workflow_leases WHERE workflow_id = ?1 AND holder_id = ?2",
            params![workflow_id, holder_id],
        )?;
        Ok(())
    }

    /// Remove stale workflow leases left by previous boots or expired TTLs.
    pub fn reclaim_stale_workflow_leases(&self, current_boot_id: &str, now_epoch: f64) -> Result<usize, WorkflowError> {
        let guard = self.conn.lock();
        let count = guard.execute(
            "DELETE FROM workflow_leases WHERE boot_id != ?1 OR lease_expires_at <= ?2",
            params![current_boot_id, now_epoch],
        )?;
        Ok(count)
    }

    /// Count recently failed workflows matching an optional objective filter within `window_seconds`.
    pub fn count_recent_failed_workflows(
        &self,
        window_seconds: u64,
        objective_contains: Option<&str>,
    ) -> Result<usize, WorkflowError> {
        let guard = self.conn.lock();
        let mut stmt = guard.prepare(
            "SELECT objective, updated_at FROM workflows WHERE state = 'Failed' ORDER BY updated_at DESC LIMIT 50",
        )?;
        let cutoff = chrono::Utc::now() - chrono::Duration::seconds(window_seconds as i64);
        let filter_lower = objective_contains
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());

        let mut count = 0usize;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let obj: String = row.get(0)?;
            let updated: String = row.get(1)?;
            let within_window = chrono::DateTime::parse_from_rfc3339(&updated)
                .map(|dt| dt.with_timezone(&chrono::Utc) >= cutoff)
                .unwrap_or(false);
            if !within_window {
                continue;
            }
            if let Some(ref f) = filter_lower {
                if !obj.to_ascii_lowercase().contains(f) {
                    continue;
                }
            }
            count += 1;
        }
        Ok(count)
    }
}

fn redact_plan(plan: &WorkflowPlan) -> WorkflowPlan {
    let mut cloned = plan.clone();
    for step in &mut cloned.steps {
        step.arguments = redact_secrets(&step.arguments);
    }
    cloned
}

// Allocate the next per-workflow monotonic `seq`, redact payload secrets, and insert into `workflow_events`.
fn append_event_tx(
    tx: &Transaction<'_>,
    workflow_id: &str,
    event_type: &str,
    step_id: Option<&str>,
    actor: &str,
    correlation_id: &str,
    payload: &Value,
) -> Result<i64, WorkflowError> {
    let next_seq: i64 = tx.query_row(
        "SELECT COALESCE(MAX(seq), 0) + 1 FROM workflow_events WHERE workflow_id = ?1",
        [workflow_id],
        |r| r.get(0),
    )?;
    let safe_payload = redact_secrets(payload);
    let payload_json = serde_json::to_string(&safe_payload)?;
    tx.execute(
        "INSERT INTO workflow_events (workflow_id, seq, event_type, step_id, actor, correlation_id, payload_json, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            workflow_id,
            next_seq,
            event_type,
            step_id,
            actor,
            correlation_id,
            payload_json,
            now_iso(),
        ],
    )?;
    Ok(next_seq)
}

// Insert a point-in-time checkpoint row inside an active write transaction.
#[allow(clippy::too_many_arguments)]
fn insert_checkpoint_tx(
    tx: &Transaction<'_>,
    workflow_id: &str,
    last_event_seq: i64,
    state: WorkflowState,
    completed: &[String],
    in_flight: &[String],
    context: &Value,
    boot_id: &str,
) -> Result<WorkflowCheckpoint, WorkflowError> {
    let cp = WorkflowCheckpoint {
        checkpoint_id: format!("chk_{}", Uuid::new_v4().simple()),
        workflow_id: workflow_id.to_string(),
        last_event_seq,
        state,
        completed_steps: completed.to_vec(),
        in_flight_steps: in_flight.to_vec(),
        context: redact_secrets(context),
        boot_id: boot_id.to_string(),
        created_at: now_iso(),
    };
    tx.execute(
        "INSERT INTO workflow_checkpoints (checkpoint_id, workflow_id, last_event_seq, state, completed_steps_json, in_flight_steps_json, context_json, boot_id, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            cp.checkpoint_id,
            cp.workflow_id,
            cp.last_event_seq,
            cp.state.as_str(),
            serde_json::to_string(&cp.completed_steps)?,
            serde_json::to_string(&cp.in_flight_steps)?,
            serde_json::to_string(&cp.context)?,
            cp.boot_id,
            cp.created_at,
        ],
    )?;
    Ok(cp)
}

fn get_workflow_tx(conn: &Connection, workflow_id: &str) -> Result<WorkflowRecord, WorkflowError> {
    conn.query_row(
        "SELECT workflow_id, objective, state, correlation_id, user_id, session_id,
                planner_model, plan_version, summary, error_message, revision, boot_id,
                created_at, updated_at, started_at, completed_at
         FROM workflows WHERE workflow_id = ?1",
        [workflow_id],
        map_workflow_row,
    )
    .optional()?
    .ok_or_else(|| WorkflowError::NotFound(workflow_id.to_string()))
}

fn map_workflow_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<WorkflowRecord> {
    let state_str: String = r.get(2)?;
    let state = WorkflowState::parse(&state_str).unwrap_or(WorkflowState::RecoveryRequired);
    Ok(WorkflowRecord {
        workflow_id: r.get(0)?,
        objective: r.get(1)?,
        state,
        correlation_id: r.get(3)?,
        user_id: r.get(4)?,
        session_id: r.get(5)?,
        planner_model: r.get(6)?,
        plan_version: r.get(7)?,
        summary: r.get(8)?,
        error_message: r.get(9)?,
        revision: r.get::<_, i64>(10)? as u32,
        boot_id: r.get(11)?,
        created_at: r.get(12)?,
        updated_at: r.get(13)?,
        started_at: r.get(14)?,
        completed_at: r.get(15)?,
    })
}

fn get_step_tx(
    conn: &Connection,
    workflow_id: &str,
    step_id: &str,
) -> Result<WorkflowStepRecord, WorkflowError> {
    conn.query_row(
        "SELECT workflow_id, step_id, seq_order, title, description, tool_name,
                arguments_json, args_hash, dependencies_json, expected_result, risk_tier,
                requires_approval, retry_eligible, idempotent, max_retries, retry_count,
                timeout_seconds, required, completion_condition_json, status,
                started_at, completed_at, duration_ms, output_json, error_message,
                failure_kind, verified
         FROM workflow_steps WHERE workflow_id = ?1 AND step_id = ?2",
        params![workflow_id, step_id],
        map_step_row,
    )
    .optional()?
    .ok_or_else(|| WorkflowError::StepNotFound {
        workflow_id: workflow_id.to_string(),
        step_id: step_id.to_string(),
    })
}

fn list_steps_tx(
    conn: &Connection,
    workflow_id: &str,
) -> Result<Vec<WorkflowStepRecord>, WorkflowError> {
    let mut stmt = conn.prepare(
        "SELECT workflow_id, step_id, seq_order, title, description, tool_name,
                arguments_json, args_hash, dependencies_json, expected_result, risk_tier,
                requires_approval, retry_eligible, idempotent, max_retries, retry_count,
                timeout_seconds, required, completion_condition_json, status,
                started_at, completed_at, duration_ms, output_json, error_message,
                failure_kind, verified
         FROM workflow_steps WHERE workflow_id = ?1 ORDER BY seq_order ASC",
    )?;
    let rows = stmt
        .query_map([workflow_id], map_step_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn map_step_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<WorkflowStepRecord> {
    let args_str: String = r.get(6)?;
    let deps_str: String = r.get(8)?;
    let cond_str: String = r.get(18)?;
    let status_str: String = r.get(19)?;
    let out_str: Option<String> = r.get(23)?;
    let fk_str: Option<String> = r.get(25)?;
    Ok(WorkflowStepRecord {
        workflow_id: r.get(0)?,
        step_id: r.get(1)?,
        seq_order: r.get::<_, i64>(2)? as u32,
        title: r.get(3)?,
        description: r.get(4)?,
        tool_name: r.get(5)?,
        arguments: serde_json::from_str(&args_str).unwrap_or(Value::Null),
        args_hash: r.get(7)?,
        dependencies: serde_json::from_str(&deps_str).unwrap_or_default(),
        expected_result: r.get(9)?,
        risk_tier: r.get(10)?,
        requires_approval: r.get::<_, i64>(11)? != 0,
        retry_eligible: r.get::<_, i64>(12)? != 0,
        idempotent: r.get::<_, i64>(13)? != 0,
        max_retries: r.get::<_, i64>(14)? as u32,
        retry_count: r.get::<_, i64>(15)? as u32,
        timeout_seconds: r.get(16)?,
        required: r.get::<_, i64>(17)? != 0,
        completion_condition: serde_json::from_str(&cond_str).unwrap_or_default(),
        status: StepStatus::parse(&status_str).unwrap_or(StepStatus::RecoveryRequired),
        started_at: r.get(20)?,
        completed_at: r.get(21)?,
        duration_ms: r.get(22)?,
        output: out_str.and_then(|s| serde_json::from_str(&s).ok()),
        error_message: r.get(24)?,
        failure_kind: fk_str.and_then(|s| FailureKind::parse(&s)),
        verified: r.get::<_, i64>(26)? != 0,
    })
}

fn get_approval_tx(
    conn: &Connection,
    approval_id: &str,
) -> Result<WorkflowApprovalRecord, WorkflowError> {
    conn.query_row(
        "SELECT approval_id, workflow_id, step_id, tool_name, args_hash, user_id, session_id,
                risk_tier, status, hmac_binding, boot_id, requested_at, expires_at,
                resolved_at, resolved_by, consumed_at, reason
         FROM workflow_approvals WHERE approval_id = ?1",
        [approval_id],
        map_approval_row,
    )
    .optional()?
    .ok_or_else(|| {
        WorkflowError::SecurityRejected(format!("Workflow approval '{approval_id}' not found."))
    })
}

fn list_approvals_tx(
    conn: &Connection,
    workflow_id: &str,
) -> Result<Vec<WorkflowApprovalRecord>, WorkflowError> {
    let mut stmt = conn.prepare(
        "SELECT approval_id, workflow_id, step_id, tool_name, args_hash, user_id, session_id,
                risk_tier, status, hmac_binding, boot_id, requested_at, expires_at,
                resolved_at, resolved_by, consumed_at, reason
         FROM workflow_approvals WHERE workflow_id = ?1 ORDER BY requested_at ASC",
    )?;
    let rows = stmt
        .query_map([workflow_id], map_approval_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn map_approval_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<WorkflowApprovalRecord> {
    Ok(WorkflowApprovalRecord {
        approval_id: r.get(0)?,
        workflow_id: r.get(1)?,
        step_id: r.get(2)?,
        tool_name: r.get(3)?,
        args_hash: r.get(4)?,
        user_id: r.get(5)?,
        session_id: r.get(6)?,
        risk_tier: r.get(7)?,
        status: r.get(8)?,
        hmac_binding: r.get(9)?,
        boot_id: r.get(10)?,
        requested_at: r.get(11)?,
        expires_at: r.get(12)?,
        resolved_at: r.get(13)?,
        resolved_by: r.get(14)?,
        consumed_at: r.get(15)?,
        reason: r.get(16)?,
    })
}

fn get_latest_checkpoint_tx(
    conn: &Connection,
    workflow_id: &str,
) -> Result<Option<WorkflowCheckpoint>, WorkflowError> {
    conn.query_row(
        "SELECT checkpoint_id, workflow_id, last_event_seq, state, completed_steps_json, in_flight_steps_json, context_json, boot_id, created_at
         FROM workflow_checkpoints WHERE workflow_id = ?1 ORDER BY last_event_seq DESC, created_at DESC LIMIT 1",
        [workflow_id],
        |r| {
            let st_str: String = r.get(3)?;
            let comp_str: String = r.get(4)?;
            let infl_str: String = r.get(5)?;
            let ctx_str: String = r.get(6)?;
            Ok(WorkflowCheckpoint {
                checkpoint_id: r.get(0)?,
                workflow_id: r.get(1)?,
                last_event_seq: r.get(2)?,
                state: WorkflowState::parse(&st_str).unwrap_or(WorkflowState::RecoveryRequired),
                completed_steps: serde_json::from_str(&comp_str).unwrap_or_default(),
                in_flight_steps: serde_json::from_str(&infl_str).unwrap_or_default(),
                context: serde_json::from_str(&ctx_str).unwrap_or(Value::Null),
                boot_id: r.get(7)?,
                created_at: r.get(8)?,
            })
        },
    )
    .optional()
    .map_err(WorkflowError::from)
}
