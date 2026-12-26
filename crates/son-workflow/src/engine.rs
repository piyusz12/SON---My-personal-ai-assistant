//! Bounded DAG workflow orchestration engine (`WorkflowEngine`).
//!
//! # Role in SON
//! Coordinates the full lifecycle of durable multi-step agent workflows: creation, local LLM or
//! deterministic planning, security/DAG validation, human-in-the-loop approval gating, bounded
//! parallel DAG step execution via `ExecutionRouter`, completion verification, pause/resume/cancel,
//! and startup crash recovery.
//!
//! # Data Flow
//! 1. `create_workflow` -> `Draft` record in SQLite + `EventBus` notification.
//! 2. `plan_workflow` -> `WorkflowMemoryBridge` context -> `WorkflowPlanner` -> `PlanValidator` ->
//!    `WorkflowStore::store_validated_plan` + `WorkflowSecurityCoordinator` approval tickets.
//! 3. `execute_workflow_blocking` loops: check cancel/pause/deadline -> check
//!    `all_required_steps_verified` -> fail fast on required `Failed` step -> pause at
//!    `AwaitingApproval` if a dependency-ready step needs approval -> dispatch `ready_steps` batch
//!    through a `Semaphore(max_concurrent_steps)` and `JoinSet`.
//! 4. `run_single_step` resolves `{{dep_id.field}}` placeholders (blocking untrusted external
//!    content from flowing into path/URL/command sinks), mints single-use execution tickets for
//!    approved steps, invokes `ExecutionRouter::route`, verifies `CompletionCondition`, and
//!    handles idempotent retries or permanent failure.
//!
//! # Concurrency & Security Invariants
//! - Step concurrency is clamped (`1..=4`, default `2`) to stay within laptop RAM/CPU budgets.
//! - Active workflows register per-workflow `CancellationToken` + `watch` pause channels in
//!   `active: DashMap<String, ActiveWorkflowControl>`.
//! - Interrupted `RecoveryRequired` steps block blind resume until explicitly retried or cancelled.

use crate::dag::{all_required_steps_verified, ready_steps};
use crate::error::WorkflowError;
use crate::memory_bridge::{WorkflowMemoryBridge, WorkflowPlanningContext};
use crate::model::{
    now_epoch_secs, now_iso, CompletionCondition, FailureKind, WorkflowDetail, WorkflowEvent,
    WorkflowPlan, WorkflowRecord, WorkflowStepRecord,
};
use crate::planner::{WorkflowPlanner, WorkflowPlannerConfig};
use crate::recovery::{recover_incomplete_workflows, RecoveryReport};
use crate::security::WorkflowSecurityCoordinator;
use crate::state::{StepStatus, WorkflowState};
use crate::store::WorkflowStore;
use crate::validator::PlanValidator;
use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use son_execution::{ExecutionContext, ExecutionRouter, ExecutionStatus};
use son_memory::MemoryManager;
use son_models::{GpuManager, OllamaClient};
use son_runtime::{EventBus, EventType};
use son_security::audit::{redact_secrets, AuditEventInput};
use son_security::{
    create_trusted_context, ApprovalManager, IdentityManager, SecurityAuditLogger,
    SecurityPolicyEngine, SessionManager,
};
use son_telemetry::{OperationStats, PerformanceMetrics};
use son_tools::DefensiveToolRegistry;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{watch, Semaphore};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Runtime concurrency, timeout, approval TTL, and planner configuration for `WorkflowEngine`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowEngineConfig {
    /// Bounded DAG step concurrency tuned for 16 GB RAM / Ryzen 7 7840HS.
    pub max_concurrent_steps: usize,
    pub default_workflow_timeout_secs: f64,
    pub approval_ttl_secs: f64,
    pub planner: WorkflowPlannerConfig,
}

impl Default for WorkflowEngineConfig {
    fn default() -> Self {
        Self {
            max_concurrent_steps: 2,
            default_workflow_timeout_secs: 300.0,
            approval_ttl_secs: 300.0,
            planner: WorkflowPlannerConfig::default(),
        }
    }
}

/// Aggregated timing and counter telemetry snapshot exposed to diagnostics/UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowTelemetrySnapshot {
    pub planning_ms: Option<OperationStats>,
    pub model_latency_ms: Option<OperationStats>,
    pub workflow_duration_ms: Option<OperationStats>,
    pub step_duration_ms: Option<OperationStats>,
    pub approval_wait_ms: Option<OperationStats>,
    pub tool_failures: usize,
    pub retry_count: usize,
    pub recovery_events: usize,
    pub cancellation_events: usize,
    pub active_workflows: usize,
}

// Live cooperative control handles for an actively executing workflow task.
#[derive(Debug)]
struct ActiveWorkflowControl {
    cancel: CancellationToken,
    pause_tx: watch::Sender<bool>,
}

/// Core SON V4 Autonomous Agent & Durable Workflow Engine.
pub struct WorkflowEngine {
    pub store: Arc<WorkflowStore>,
    pub security: Arc<WorkflowSecurityCoordinator>,
    pub planner: WorkflowPlanner,
    pub validator: PlanValidator,
    pub memory_bridge: WorkflowMemoryBridge,
    pub registry: DefensiveToolRegistry,
    pub policy: Arc<SecurityPolicyEngine>,
    pub identity: Arc<IdentityManager>,
    pub sessions: Arc<SessionManager>,
    pub approvals: Arc<ApprovalManager>,
    pub audit: Arc<SecurityAuditLogger>,
    pub router: Arc<ExecutionRouter>,
    pub ollama: Arc<OllamaClient>,
    pub gpu: Arc<GpuManager>,
    pub events: Arc<EventBus>,
    pub metrics: Arc<PerformanceMetrics>,
    pub shutdown_token: CancellationToken,
    pub config: WorkflowEngineConfig,
    active: DashMap<String, ActiveWorkflowControl>,
    tool_failures_count: std::sync::atomic::AtomicUsize,
    retries_count: std::sync::atomic::AtomicUsize,
    recoveries_count: std::sync::atomic::AtomicUsize,
    cancellations_count: std::sync::atomic::AtomicUsize,
}

impl std::fmt::Debug for WorkflowEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkflowEngine")
            .field("boot_id", &self.security.boot_id())
            .field("db_path", &self.store.db_path())
            .field("active_count", &self.active.len())
            .finish()
    }
}

impl WorkflowEngine {
    /// Open the SQLite store, construct planning/validation/security/memory subsystems, and return an `Arc<WorkflowEngine>`.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        db_path: impl AsRef<Path>,
        config: WorkflowEngineConfig,
        registry: DefensiveToolRegistry,
        policy: Arc<SecurityPolicyEngine>,
        identity: Arc<IdentityManager>,
        sessions: Arc<SessionManager>,
        approvals: Arc<ApprovalManager>,
        audit: Arc<SecurityAuditLogger>,
        router: Arc<ExecutionRouter>,
        memory: Arc<MemoryManager>,
        ollama: Arc<OllamaClient>,
        gpu: Arc<GpuManager>,
        events: Arc<EventBus>,
        embed_model: impl Into<String>,
        shutdown_token: CancellationToken,
    ) -> Result<Arc<Self>, WorkflowError> {
        let store = Arc::new(WorkflowStore::open(db_path)?);
        let security = Arc::new(WorkflowSecurityCoordinator::new(config.approval_ttl_secs));
        let planner = WorkflowPlanner::new(config.planner.clone());
        let validator = PlanValidator::default();
        let memory_bridge = WorkflowMemoryBridge::new(memory, Arc::clone(&ollama), embed_model);
        Ok(Arc::new(Self {
            store,
            security,
            planner,
            validator,
            memory_bridge,
            registry,
            policy,
            identity,
            sessions,
            approvals,
            audit,
            router,
            ollama,
            gpu,
            events,
            metrics: Arc::new(PerformanceMetrics::new()),
            shutdown_token,
            config,
            active: DashMap::new(),
            tool_failures_count: std::sync::atomic::AtomicUsize::new(0),
            retries_count: std::sync::atomic::AtomicUsize::new(0),
            recoveries_count: std::sync::atomic::AtomicUsize::new(0),
            cancellations_count: std::sync::atomic::AtomicUsize::new(0),
        }))
    }

    pub fn store(&self) -> &WorkflowStore {
        &self.store
    }

    pub fn recoveries_count(&self) -> usize {
        self.recoveries_count
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Reconcile incomplete workflows left over from prior backend boots (must be called on startup).
    pub fn recover_on_startup(&self) -> Result<RecoveryReport, WorkflowError> {
        let report = recover_incomplete_workflows(&self.store, self.security.boot_id())?;
        let recovered_total =
            report.recovered_to_paused.len() + report.marked_recovery_required.len();
        if recovered_total > 0 {
            self.recoveries_count
                .fetch_add(recovered_total, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(report)
    }

    /// Authorize the caller, allocate workflow/correlation IDs, and persist a new `Draft` workflow.
    pub fn create_workflow(
        &self,
        objective: &str,
        user_id: &str,
        session_id: &str,
    ) -> Result<WorkflowRecord, WorkflowError> {
        let trimmed = objective.trim();
        if trimmed.is_empty() {
            return Err(WorkflowError::ValidationFailed(
                "Workflow objective cannot be empty.".to_string(),
            ));
        }
        let canon_user = self
            .identity
            .resolve_user_id(user_id)
            .unwrap_or_else(|| user_id.to_string());
        if !self.policy.is_user_authorized(&canon_user, session_id) {
            return Err(WorkflowError::Unauthorized(format!(
                "User '{canon_user}' is not authorized to create workflows."
            )));
        }

        let now = now_iso();
        let workflow_id = format!("wf_{}", Uuid::new_v4().simple());
        let correlation_id = format!("corr_{}", Uuid::new_v4().simple());
        let rec = WorkflowRecord {
            workflow_id: workflow_id.clone(),
            objective: trimmed.to_string(),
            state: WorkflowState::Draft,
            correlation_id: correlation_id.clone(),
            user_id: canon_user.clone(),
            session_id: session_id.to_string(),
            planner_model: None,
            plan_version: None,
            summary: None,
            error_message: None,
            revision: 0,
            boot_id: self.security.boot_id().to_string(),
            created_at: now.clone(),
            updated_at: now,
            started_at: None,
            completed_at: None,
        };
        self.store.create_workflow(&rec, &canon_user)?;
        self.emit_bus(
            EventType::WorkflowCreated,
            &workflow_id,
            None,
            &correlation_id,
            json!({ "objective": trimmed, "state": "Draft" }),
        );
        Ok(rec)
    }

    /// Retrieve memory context, generate or validate a structured plan, classify risks,
    /// issue any required workflow-bound approvals, and persist checkpoints.
    pub async fn plan_workflow(
        self: &Arc<Self>,
        workflow_id: &str,
        override_plan: Option<WorkflowPlan>,
        preferred_model: Option<&str>,
        actor: &str,
        is_revision: bool,
    ) -> Result<WorkflowDetail, WorkflowError> {
        let plan_timer = Instant::now();
        let detail = self.store.get_workflow_detail(workflow_id)?;
        let wf = &detail.workflow;

        let _ = self.store.transition_workflow(
            workflow_id,
            WorkflowState::Planning,
            None,
            None,
            "WorkflowPlanningStarted",
            actor,
            &json!({ "revision": wf.revision }),
        )?;

        let cancel = self.shutdown_token.child_token();
        let plan_result = match override_plan {
            Some(p) => Ok((p, "explicit_plan".to_string(), 0.0)),
            None => {
                let ctx: WorkflowPlanningContext = self
                    .memory_bridge
                    .retrieve_planning_context(&wf.objective, 5)
                    .await;
                let prev_err = if is_revision {
                    wf.error_message.as_deref()
                } else {
                    None
                };
                self.planner
                    .generate_plan_with_policy(
                        &wf.objective,
                        &ctx,
                        &self.registry,
                        Some(&self.policy),
                        &self.ollama,
                        &self.gpu,
                        preferred_model,
                        prev_err,
                        &cancel,
                    )
                    .await
                    .map(|r| (r.plan, r.model_used, r.planner_latency_ms))
            }
        };

        let (raw_plan, model_used, model_ms) = match plan_result {
            Ok(res) => res,
            Err(e) => {
                let msg = e.to_string();
                let _ = self.store.transition_workflow(
                    workflow_id,
                    WorkflowState::Failed,
                    Some(&msg),
                    Some(&format!("Planning failed: {msg}")),
                    "WorkflowPlanFailed",
                    actor,
                    &json!({ "error": msg }),
                );
                self.memory_bridge.record_failed_workflow(wf, &msg).await;
                return Err(e);
            }
        };

        if model_ms > 0.0 {
            self.metrics.record("workflow.model_latency_ms", model_ms);
        }

        let validated = match self.validator.validate(
            &raw_plan,
            &wf.user_id,
            &wf.session_id,
            &self.registry,
            &self.policy,
        ) {
            Ok(v) => v,
            Err(e) => {
                let msg = e.to_string();
                let _ = self.store.transition_workflow(
                    workflow_id,
                    WorkflowState::Failed,
                    Some(&msg),
                    Some(&format!("Plan validation rejected: {msg}")),
                    "WorkflowPlanRejected",
                    actor,
                    &json!({ "model": model_used, "error": msg }),
                );
                self.memory_bridge.record_failed_workflow(wf, &msg).await;
                return Err(e);
            }
        };

        let next_state = if validated.requires_approval {
            WorkflowState::AwaitingApproval
        } else {
            WorkflowState::Ready
        };

        let stored_detail = self.store.store_validated_plan(
            workflow_id,
            &validated.plan,
            next_state,
            actor,
            self.security.boot_id(),
            is_revision,
        )?;

        // Issue cryptographic workflow-bound approval tickets for any high-risk step.
        for step in &stored_detail.steps {
            if step.requires_approval {
                let rec = self.security.issue_approval_record(
                    workflow_id,
                    step,
                    &wf.user_id,
                    &wf.session_id,
                    None,
                    &self.audit,
                );
                self.store
                    .insert_approval_record(&rec, &wf.correlation_id, actor)?;
                self.emit_bus(
                    EventType::ApprovalRequested,
                    workflow_id,
                    Some(&step.step_id),
                    &wf.correlation_id,
                    json!({
                        "approval_id": rec.approval_id,
                        "tool_name": step.tool_name,
                        "risk_tier": step.risk_tier,
                    }),
                );
            }
        }

        let total_plan_ms = plan_timer.elapsed().as_secs_f64() * 1000.0;
        self.metrics.record("workflow.planning_ms", total_plan_ms);

        let final_detail = self.store.get_workflow_detail(workflow_id)?;
        self.emit_bus(
            EventType::WorkflowUpdated,
            workflow_id,
            None,
            &wf.correlation_id,
            json!({ "state": final_detail.workflow.state.as_str() }),
        );
        Ok(final_detail)
    }

    /// Spawn durable execution asynchronously so desktop/IPC callers return immediately.
    pub fn spawn_execution(self: &Arc<Self>, workflow_id: &str) -> Result<(), WorkflowError> {
        if self.active.contains_key(workflow_id) {
            return Ok(());
        }
        let detail = self.store.get_workflow_detail(workflow_id)?;
        if detail.workflow.state == WorkflowState::Running {
            return Ok(());
        }
        let eng = Arc::clone(self);
        let id = workflow_id.to_string();
        tokio::spawn(async move {
            let _ = eng.execute_workflow_blocking(&id).await;
        });
        Ok(())
    }

    /// Execute ready steps in dependency order with bounded concurrency until the workflow
    /// completes, blocks on approval/recovery, pauses, cancels, or hits a required-step failure.
    pub async fn execute_workflow_blocking(
        self: &Arc<Self>,
        workflow_id: &str,
    ) -> Result<WorkflowDetail, WorkflowError> {
        let started_at = Instant::now();
        let initial = self.store.get_workflow_detail(workflow_id)?;
        if initial.workflow.state.is_terminal() {
            return Ok(initial);
        }

        // Never blindly resume if interrupted non-idempotent steps await inspection.
        if initial.workflow.state == WorkflowState::RecoveryRequired {
            let has_unresolved_recovery = initial
                .steps
                .iter()
                .any(|s| s.status == StepStatus::RecoveryRequired);
            if has_unresolved_recovery {
                return Err(WorkflowError::ValidationFailed(
                    "Workflow has interrupted steps requiring explicit retry/skip/cancel before resuming."
                        .to_string(),
                ));
            }
        }

        let cancel = self.shutdown_token.child_token();
        let (pause_tx, pause_rx) = watch::channel(false);
        let lease_holder = format!("wf_exec_{}", Uuid::new_v4().simple());
        let now_ep = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        match self.store.acquire_workflow_lease(
            workflow_id,
            &lease_holder,
            self.security.boot_id(),
            300.0,
            now_ep,
        ) {
            Ok(true) => {}
            Ok(false) => {
                return Err(WorkflowError::ValidationFailed(
                    "Workflow execution lease is already held by another runner.".to_string(),
                ));
            }
            Err(e) => return Err(e),
        }
        self.active.insert(
            workflow_id.to_string(),
            ActiveWorkflowControl {
                cancel: cancel.clone(),
                pause_tx,
            },
        );

        let corr_id = initial.workflow.correlation_id.clone();
        if initial.workflow.state != WorkflowState::Running {
            self.store.transition_workflow(
                workflow_id,
                WorkflowState::Running,
                None,
                None,
                "WorkflowExecutionStarted",
                &initial.workflow.user_id,
                &json!({ "boot_id": self.security.boot_id() }),
            )?;
            self.emit_bus(
                EventType::WorkflowUpdated,
                workflow_id,
                None,
                &corr_id,
                json!({ "state": "Running" }),
            );
        }

        let concurrency = self.config.max_concurrent_steps.clamp(1, 4);
        let sem = Arc::new(Semaphore::new(concurrency));
        let deadline =
            Duration::from_secs_f64(self.config.default_workflow_timeout_secs.clamp(5.0, 3600.0));

        let result = loop {
            if cancel.is_cancelled() {
                self.cancel_remaining_steps(workflow_id, &initial.workflow.user_id)?;
                let res = self.store.transition_workflow(
                    workflow_id,
                    WorkflowState::Cancelled,
                    Some("Workflow cancelled."),
                    Some("Workflow cancelled cleanly; previously completed steps preserved."),
                    "WorkflowCancelled",
                    &initial.workflow.user_id,
                    &json!({ "elapsed_ms": started_at.elapsed().as_secs_f64() * 1000.0 }),
                )?;
                self.cancellations_count
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let _ = self.store.write_checkpoint(
                    workflow_id,
                    self.security.boot_id(),
                    &json!({ "cancelled": true }),
                );
                self.emit_bus(
                    EventType::WorkflowUpdated,
                    workflow_id,
                    None,
                    &res.correlation_id,
                    json!({ "state": "Cancelled" }),
                );
                break self.store.get_workflow_detail(workflow_id);
            }

            if *pause_rx.borrow() {
                let _ = self.store.transition_workflow(
                    workflow_id,
                    WorkflowState::Paused,
                    None,
                    None,
                    "WorkflowPaused",
                    &initial.workflow.user_id,
                    &json!({}),
                )?;
                let _ = self.store.write_checkpoint(
                    workflow_id,
                    self.security.boot_id(),
                    &json!({ "paused": true }),
                );
                self.emit_bus(
                    EventType::WorkflowUpdated,
                    workflow_id,
                    None,
                    &corr_id,
                    json!({ "state": "Paused" }),
                );
                break self.store.get_workflow_detail(workflow_id);
            }

            if started_at.elapsed() > deadline {
                let msg = format!(
                    "Workflow exceeded deadline of {:.1}s.",
                    deadline.as_secs_f64()
                );
                let _ = self.store.transition_workflow(
                    workflow_id,
                    WorkflowState::Failed,
                    Some(&msg),
                    Some(&msg),
                    "WorkflowTimedOut",
                    "system:timeout",
                    &json!({ "error": msg }),
                );
                break self.store.get_workflow_detail(workflow_id);
            }

            let detail = self.store.get_workflow_detail(workflow_id)?;

            // Check completion invariant first.
            if all_required_steps_verified(&detail.steps) {
                let summary = build_honest_completion_summary(&detail);
                let _ = self.store.transition_workflow(
                    workflow_id,
                    WorkflowState::Completed,
                    None,
                    Some(&summary),
                    "WorkflowCompleted",
                    &detail.workflow.user_id,
                    &json!({
                        "completed_steps": detail.progress.completed_steps,
                        "total_steps": detail.progress.total_steps,
                    }),
                )?;
                let _ = self.store.write_checkpoint(
                    workflow_id,
                    self.security.boot_id(),
                    &json!({ "completed": true }),
                );
                let done_detail = self.store.get_workflow_detail(workflow_id)?;
                self.metrics.record(
                    "workflow.workflow_duration_ms",
                    started_at.elapsed().as_secs_f64() * 1000.0,
                );
                self.memory_bridge
                    .record_completed_workflow(&done_detail)
                    .await;
                self.emit_bus(
                    EventType::WorkflowCompleted,
                    workflow_id,
                    None,
                    &corr_id,
                    json!({ "state": "Completed", "summary": summary }),
                );
                break Ok(done_detail);
            }

            // Check if any required step failed permanently or approval was rejected.
            if let Some(failed_step) = detail
                .steps
                .iter()
                .find(|s| s.required && s.status == StepStatus::Failed)
            {
                let done_count = detail
                    .steps
                    .iter()
                    .filter(|s| s.status == StepStatus::Succeeded)
                    .count();
                let remaining = detail.steps.len().saturating_sub(done_count);
                let reason = failed_step
                    .error_message
                    .clone()
                    .unwrap_or_else(|| "Step execution failed.".to_string());
                let summary = format!(
                    "Workflow failed on step '{}' ({}): {}. Preserved {} completed step(s); {} step(s) incomplete.",
                    failed_step.step_id, failed_step.tool_name, reason, done_count, remaining
                );
                let _ = self.store.transition_workflow(
                    workflow_id,
                    WorkflowState::Failed,
                    Some(&reason),
                    Some(&summary),
                    "WorkflowFailed",
                    &detail.workflow.user_id,
                    &json!({ "failed_step": failed_step.step_id, "reason": reason }),
                )?;
                let _ = self.store.write_checkpoint(
                    workflow_id,
                    self.security.boot_id(),
                    &json!({ "failed_step": failed_step.step_id }),
                );
                self.memory_bridge
                    .record_failed_workflow(&detail.workflow, &summary)
                    .await;
                self.emit_bus(
                    EventType::WorkflowFailed,
                    workflow_id,
                    Some(&failed_step.step_id),
                    &corr_id,
                    json!({ "state": "Failed", "error": reason }),
                );
                self.emit_bus(
                    EventType::WorkflowUpdated,
                    workflow_id,
                    Some(&failed_step.step_id),
                    &corr_id,
                    json!({ "state": "Failed", "error": reason }),
                );
                break self.store.get_workflow_detail(workflow_id);
            }

            // Check if any step requires approval before proceeding (and deps are satisfied).
            if let Some(wait_step) = find_ready_waiting_approval(&detail) {
                let _ = self.store.transition_workflow(
                    workflow_id,
                    WorkflowState::AwaitingApproval,
                    None,
                    Some(&format!(
                        "Awaiting explicit user approval for step '{}' ({}).",
                        wait_step.step_id, wait_step.tool_name
                    )),
                    "WorkflowAwaitingApproval",
                    &detail.workflow.user_id,
                    &json!({ "step_id": wait_step.step_id, "tool_name": wait_step.tool_name }),
                )?;
                let _ = self.store.write_checkpoint(
                    workflow_id,
                    self.security.boot_id(),
                    &json!({ "awaiting_approval_step": wait_step.step_id }),
                );
                self.emit_bus(
                    EventType::ApprovalRequested,
                    workflow_id,
                    Some(&wait_step.step_id),
                    &corr_id,
                    json!({ "tool_name": wait_step.tool_name }),
                );
                break self.store.get_workflow_detail(workflow_id);
            }

            let batch: Vec<WorkflowStepRecord> =
                ready_steps(&detail.steps).into_iter().cloned().collect();

            if batch.is_empty() {
                // No ready steps, not completed, not failed, not awaiting approval -> deadlock/recovery state.
                let msg =
                    "No runnable steps remaining; workflow requires recovery or manual review.";
                let _ = self.store.transition_workflow(
                    workflow_id,
                    WorkflowState::RecoveryRequired,
                    Some(msg),
                    Some(msg),
                    "WorkflowStalled",
                    "system:orchestrator",
                    &json!({}),
                )?;
                break self.store.get_workflow_detail(workflow_id);
            }

            // Mark selected batch as Running first so checkpoints reflect in-flight status if interrupted.
            let mut set = JoinSet::new();
            for step in batch {
                let Ok(permit) = sem.clone().acquire_owned().await else {
                    break;
                };
                if self
                    .store
                    .update_step_status(
                        workflow_id,
                        &step.step_id,
                        StepStatus::Running,
                        None,
                        None,
                        None,
                        None,
                        false,
                        None,
                        Some("StepStarted"),
                        &detail.workflow.user_id,
                    )
                    .is_err()
                {
                    continue;
                }
                let _ = self.store.write_checkpoint(
                    workflow_id,
                    self.security.boot_id(),
                    &json!({ "started_step": step.step_id }),
                );
                self.emit_bus(
                    EventType::ToolStarted,
                    workflow_id,
                    Some(&step.step_id),
                    &corr_id,
                    json!({ "tool_name": step.tool_name }),
                );

                let eng = Arc::clone(self);
                let wf_snapshot = detail.workflow.clone();
                let step_cancel = cancel.clone();
                set.spawn(async move {
                    let _permit = permit;
                    eng.run_single_step(&wf_snapshot, step, step_cancel).await;
                });
            }

            while set.join_next().await.is_some() {}
            let _ = self.store.write_checkpoint(
                workflow_id,
                self.security.boot_id(),
                &json!({ "batch_completed": true }),
            );
        };

        let _ = self.store.release_workflow_lease(workflow_id, &lease_holder);
        self.active.remove(workflow_id);
        result
    }

    // Execute one validated DAG step: resolve templates, mint ticket if needed, route tool, verify output.
    async fn run_single_step(
        &self,
        wf: &WorkflowRecord,
        step: WorkflowStepRecord,
        cancel: CancellationToken,
    ) {
        let step_start = Instant::now();

        // Resolve dependency output templates (e.g. `{{step_1.session_id}}`) FIRST with untrusted-sink guards.
        let mut resolved_arguments = step.arguments.clone();
        if !step.dependencies.is_empty() {
            let detail_for_deps = match self.store.get_workflow_detail(&wf.workflow_id) {
                Ok(d) => d,
                Err(e) => {
                    self.record_step_failure(
                        wf,
                        &step,
                        &e.to_string(),
                        FailureKind::Permanent,
                        step_start.elapsed().as_secs_f64() * 1000.0,
                    );
                    return;
                }
            };
            match resolve_dependency_placeholders(
                &step.arguments,
                &step.dependencies,
                &detail_for_deps.steps,
            ) {
                Ok(v) => resolved_arguments = v,
                Err(reason) => {
                    self.record_step_failure(
                        wf,
                        &step,
                        &reason,
                        FailureKind::SecurityDenied,
                        step_start.elapsed().as_secs_f64() * 1000.0,
                    );
                    return;
                }
            }
        }

        // Check if approval ticket is required for this step.
        let mut execution_approval_id: Option<String> = None;
        let mut consumed_wf_approval_id: Option<String> = None;

        if step.requires_approval {
            let detail = match self.store.get_workflow_detail(&wf.workflow_id) {
                Ok(d) => d,
                Err(e) => {
                    self.record_step_failure(
                        wf,
                        &step,
                        &e.to_string(),
                        FailureKind::SecurityDenied,
                        step_start.elapsed().as_secs_f64() * 1000.0,
                    );
                    return;
                }
            };
            let latest_appr = detail
                .approvals
                .iter()
                .rev()
                .find(|a| a.step_id == step.step_id && a.status == "APPROVED");

            let Some(appr) = latest_appr else {
                self.record_step_failure(
                    wf,
                    &step,
                    "Required high-risk approval is missing or not approved.",
                    FailureKind::SecurityDenied,
                    step_start.elapsed().as_secs_f64() * 1000.0,
                );
                return;
            };

            match self.security.mint_execution_ticket(
                appr,
                &wf.workflow_id,
                &step,
                Some(&resolved_arguments),
                &wf.user_id,
                &wf.session_id,
                &self.approvals,
                &self.identity,
                &self.audit,
            ) {
                Ok(ticket_id) => {
                    execution_approval_id = Some(ticket_id);
                    consumed_wf_approval_id = Some(appr.approval_id.clone());
                }
                Err(e) => {
                    let fk = if e.to_string().contains("expired") {
                        FailureKind::ApprovalExpired
                    } else {
                        FailureKind::SecurityDenied
                    };
                    self.record_step_failure(
                        wf,
                        &step,
                        &e.to_string(),
                        fk,
                        step_start.elapsed().as_secs_f64() * 1000.0,
                    );
                    return;
                }
            }
        }

        let mut meta = BTreeMap::new();
        meta.insert("workflow_id".to_string(), json!(wf.workflow_id));
        meta.insert("step_id".to_string(), json!(step.step_id));
        meta.insert("correlation_id".to_string(), json!(wf.correlation_id));
        let sec_ctx = match create_trusted_context(
            &wf.user_id,
            "automation",
            Some(&wf.session_id),
            Some(wf.workflow_id.clone()),
            meta,
            &self.identity,
            &self.sessions,
        ) {
            Ok(c) => c,
            Err(e) => {
                self.record_step_failure(
                    wf,
                    &step,
                    &format!("Security context rejected: {e}"),
                    FailureKind::SecurityDenied,
                    step_start.elapsed().as_secs_f64() * 1000.0,
                );
                return;
            }
        };
        let exec_ctx = ExecutionContext {
            security: sec_ctx,
            approval_id: execution_approval_id,
            allow_visual_fallback: true,
        };

        let timeout = Duration::from_secs_f64(step.timeout_seconds.clamp(1.0, 300.0));
        let route_fut = self
            .router
            .route(&step.tool_name, resolved_arguments.clone(), &exec_ctx);

        let outcome = tokio::select! {
            _ = cancel.cancelled() => {
                let _ = self.store.update_step_status(
                    &wf.workflow_id,
                    &step.step_id,
                    StepStatus::Cancelled,
                    None,
                    Some("Step cancelled cleanly."),
                    Some(FailureKind::Cancelled),
                    Some(step_start.elapsed().as_secs_f64() * 1000.0),
                    false,
                    None,
                    Some("StepCancelled"),
                    &wf.user_id,
                );
                return;
            }
            res = tokio::time::timeout(timeout, route_fut) => res,
        };

        let duration_ms = step_start.elapsed().as_secs_f64() * 1000.0;
        self.metrics
            .record("workflow.step_duration_ms", duration_ms);

        // Consume single-use workflow approval record once execution attempt started.
        if let Some(appr_id) = consumed_wf_approval_id {
            let _ = self.store.consume_approval_record(&appr_id);
        }

        match outcome {
            Err(_) => {
                self.handle_step_error(
                    wf,
                    &step,
                    &format!(
                        "Step '{}' timed out after {:.1}s.",
                        step.step_id,
                        timeout.as_secs_f64()
                    ),
                    FailureKind::Timeout,
                    duration_ms,
                )
                .await;
            }
            Ok(exec_res) => match exec_res.status {
                ExecutionStatus::Success => {
                    let out_val = exec_res.output.clone().unwrap_or_else(|| json!({}));
                    let verified = verify_completion_condition(
                        &step.completion_condition,
                        &resolved_arguments,
                        &out_val,
                    );
                    if verified {
                        let _ = self.store.update_step_status(
                            &wf.workflow_id,
                            &step.step_id,
                            StepStatus::Succeeded,
                            Some(&out_val),
                            None,
                            None,
                            Some(duration_ms),
                            true,
                            None,
                            Some("StepCompleted"),
                            &wf.user_id,
                        );
                        self.emit_bus(
                            EventType::ToolCompleted,
                            &wf.workflow_id,
                            Some(&step.step_id),
                            &wf.correlation_id,
                            json!({ "tool_name": step.tool_name, "verified": true }),
                        );
                    } else {
                        self.handle_step_error(
                            wf,
                            &step,
                            "Step output did not satisfy completion condition.",
                            FailureKind::Validation,
                            duration_ms,
                        )
                        .await;
                    }
                }
                ExecutionStatus::Denied => {
                    self.record_step_failure(
                        wf,
                        &step,
                        exec_res
                            .error
                            .as_deref()
                            .unwrap_or("Denied by SecurityPolicyEngine."),
                        FailureKind::SecurityDenied,
                        duration_ms,
                    );
                }
                ExecutionStatus::PendingApproval => {
                    // PolicyEngine requested approval dynamically at runtime!
                    let rec = self.security.issue_approval_record(
                        &wf.workflow_id,
                        &step,
                        &wf.user_id,
                        &wf.session_id,
                        None,
                        &self.audit,
                    );
                    let _ =
                        self.store
                            .insert_approval_record(&rec, &wf.correlation_id, &wf.user_id);
                    let _ = self.store.update_step_status(
                        &wf.workflow_id,
                        &step.step_id,
                        StepStatus::WaitingApproval,
                        None,
                        Some("Security policy requires human approval for this action."),
                        None,
                        Some(duration_ms),
                        false,
                        None,
                        Some("ApprovalRequested"),
                        &wf.user_id,
                    );
                }
                ExecutionStatus::Timeout => {
                    self.handle_step_error(
                        wf,
                        &step,
                        exec_res.error.as_deref().unwrap_or("Tool timed out."),
                        FailureKind::Timeout,
                        duration_ms,
                    )
                    .await;
                }
                ExecutionStatus::Failure | ExecutionStatus::Unavailable => {
                    let err_msg = exec_res
                        .error
                        .as_deref()
                        .unwrap_or("Tool execution failed.");
                    let kind = classify_failure_kind(err_msg);
                    self.handle_step_error(wf, &step, err_msg, kind, duration_ms)
                        .await;
                }
            },
        }
    }

    // Retry only when the step is retry-eligible, idempotent, below max_retries, and failure is transient/timeout.
    async fn handle_step_error(
        &self,
        wf: &WorkflowRecord,
        step: &WorkflowStepRecord,
        error_msg: &str,
        kind: FailureKind,
        duration_ms: f64,
    ) {
        self.tool_failures_count
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);

        if step.retry_eligible
            && step.idempotent
            && kind.is_auto_retryable()
            && step.retry_count < step.max_retries
        {
            self.retries_count
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let next_retry = step.retry_count + 1;
            let _ = self.store.update_step_status(
                &wf.workflow_id,
                &step.step_id,
                StepStatus::Pending,
                None,
                Some(error_msg),
                Some(kind),
                Some(duration_ms),
                false,
                Some(next_retry),
                Some("StepRetryScheduled"),
                "system:retry",
            );
            tokio::time::sleep(Duration::from_millis(200 * u64::from(next_retry))).await;
        } else {
            self.record_step_failure(wf, step, error_msg, kind, duration_ms);
        }
    }

    fn record_step_failure(
        &self,
        wf: &WorkflowRecord,
        step: &WorkflowStepRecord,
        error_msg: &str,
        kind: FailureKind,
        duration_ms: f64,
    ) {
        self.tool_failures_count
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let _ = self.store.update_step_status(
            &wf.workflow_id,
            &step.step_id,
            StepStatus::Failed,
            None,
            Some(error_msg),
            Some(kind),
            Some(duration_ms),
            false,
            None,
            Some("StepFailed"),
            &wf.user_id,
        );
    }

    /// Approve a workflow step's HMAC-bound approval ticket with full RBAC & binding validation.
    pub fn approve_step(
        &self,
        workflow_id: &str,
        approval_id: &str,
        actor: &str,
        session_id: Option<&str>,
    ) -> Result<WorkflowDetail, WorkflowError> {
        let canon_actor = self
            .identity
            .resolve_user_id(actor)
            .unwrap_or_else(|| actor.to_string());
        if !self
            .identity
            .can_user_approve(&canon_actor, Some(&self.audit))
        {
            return Err(WorkflowError::Unauthorized(format!(
                "User '{canon_actor}' is not authorized to approve workflow actions."
            )));
        }

        let appr = self.store.get_approval(approval_id)?;
        if appr.workflow_id != workflow_id {
            return Err(WorkflowError::SecurityRejected(format!(
                "Approval '{approval_id}' belongs to workflow '{}', not '{workflow_id}'.",
                appr.workflow_id
            )));
        }
        if appr.boot_id != self.security.boot_id() {
            return Err(WorkflowError::SecurityRejected(
                "Approval token expired across backend restart; issue/request a fresh approval."
                    .to_string(),
            ));
        }
        if now_epoch_secs() > appr.expires_at {
            return Err(WorkflowError::SecurityRejected(format!(
                "Approval '{approval_id}' has expired."
            )));
        }
        if let Some(sid) = session_id {
            if appr.session_id != sid {
                return Err(WorkflowError::SecurityRejected(format!(
                    "Approval '{approval_id}' belongs to a different session."
                )));
            }
        }

        let resolved = self
            .store
            .resolve_approval_record(approval_id, true, &canon_actor, None)?;

        let detail = self.store.get_workflow_detail(workflow_id)?;
        if let Some(step) = detail.steps.iter().find(|s| s.step_id == resolved.step_id) {
            // Re-verify cryptographic HMAC binding against step arguments before marking Ready.
            self.security.verify_approval_binding(
                &resolved,
                workflow_id,
                step,
                &detail.workflow.user_id,
                &detail.workflow.session_id,
            )?;

            if step.status == StepStatus::WaitingApproval {
                self.store.update_step_status(
                    workflow_id,
                    &step.step_id,
                    StepStatus::Ready,
                    None,
                    None,
                    None,
                    None,
                    false,
                    None,
                    Some("StepApprovalReady"),
                    &canon_actor,
                )?;
            }
        }

        // Wait-time telemetry from requested_at -> now if parseable
        if let Ok(req_dt) = chrono::DateTime::parse_from_rfc3339(&resolved.requested_at) {
            let wait_ms = (chrono::Utc::now() - req_dt.with_timezone(&chrono::Utc))
                .num_milliseconds()
                .max(0) as f64;
            self.metrics.record("workflow.approval_wait_ms", wait_ms);
        }

        let mut details = BTreeMap::new();
        details.insert("workflow_id".to_string(), json!(workflow_id));
        details.insert("step_id".to_string(), json!(resolved.step_id));
        self.audit.log_event(AuditEventInput {
            event_type: "WORKFLOW_APPROVAL_GRANTED",
            actor: &canon_actor,
            session_id: &detail.workflow.session_id,
            request_id: Some(&detail.workflow.correlation_id),
            tool_name: Some(&resolved.tool_name),
            arguments: None,
            risk_level: Some(&resolved.risk_tier),
            approval_id: Some(approval_id),
            status: "APPROVED",
            details,
        });

        let latest = self.store.get_workflow_detail(workflow_id)?;
        let still_blocked = latest
            .steps
            .iter()
            .any(|s| s.status == StepStatus::WaitingApproval);
        if !still_blocked
            && matches!(
                latest.workflow.state,
                WorkflowState::AwaitingApproval | WorkflowState::RecoveryRequired
            )
        {
            let _ = self.store.transition_workflow(
                workflow_id,
                WorkflowState::Ready,
                None,
                None,
                "WorkflowReadyAfterApproval",
                &canon_actor,
                &json!({ "approval_id": approval_id }),
            )?;
        }

        self.store.get_workflow_detail(workflow_id)
    }

    /// Reject a pending approval ticket, failing its step and failing the workflow if that step is required.
    pub fn reject_step(
        &self,
        workflow_id: &str,
        approval_id: &str,
        actor: &str,
        reason: Option<&str>,
    ) -> Result<WorkflowDetail, WorkflowError> {
        let canon_actor = self
            .identity
            .resolve_user_id(actor)
            .unwrap_or_else(|| actor.to_string());
        if !self
            .identity
            .can_user_approve(&canon_actor, Some(&self.audit))
        {
            return Err(WorkflowError::Unauthorized(format!(
                "User '{canon_actor}' is not authorized to reject workflow approvals."
            )));
        }
        let appr = self.store.get_approval(approval_id)?;
        if appr.workflow_id != workflow_id {
            return Err(WorkflowError::SecurityRejected(format!(
                "Approval '{approval_id}' does not belong to workflow '{workflow_id}'."
            )));
        }

        let resolved =
            self.store
                .resolve_approval_record(approval_id, false, &canon_actor, reason)?;
        let msg = reason.unwrap_or("Approval rejected by user.");

        self.store.update_step_status(
            workflow_id,
            &resolved.step_id,
            StepStatus::Failed,
            None,
            Some(msg),
            Some(FailureKind::ApprovalRejected),
            None,
            false,
            None,
            Some("StepApprovalRejected"),
            &canon_actor,
        )?;

        let detail = self.store.get_workflow_detail(workflow_id)?;
        let required = detail
            .steps
            .iter()
            .find(|s| s.step_id == resolved.step_id)
            .is_some_and(|s| s.required);

        if required && detail.workflow.state != WorkflowState::Failed {
            let _ = self.store.transition_workflow(
                workflow_id,
                WorkflowState::Failed,
                Some(msg),
                Some(&format!(
                    "Step '{}' approval rejected: {msg}",
                    resolved.step_id
                )),
                "WorkflowFailed",
                &canon_actor,
                &json!({ "approval_id": approval_id, "step_id": resolved.step_id }),
            )?;
        }

        self.store.get_workflow_detail(workflow_id)
    }

    /// Signal a running workflow to pause after its current batch, or transition a `Ready` workflow to `Paused`.
    pub fn pause_workflow(
        &self,
        workflow_id: &str,
        actor: &str,
    ) -> Result<WorkflowDetail, WorkflowError> {
        let detail = self.store.get_workflow_detail(workflow_id)?;
        if let Some(ctrl) = self.active.get(workflow_id) {
            let _ = ctrl.pause_tx.send(true);
            return Ok(detail);
        }
        if detail.workflow.state == WorkflowState::Ready {
            self.store.transition_workflow(
                workflow_id,
                WorkflowState::Paused,
                None,
                None,
                "WorkflowPaused",
                actor,
                &json!({}),
            )?;
        } else if detail.workflow.state != WorkflowState::Paused {
            return Err(WorkflowError::InvalidTransition {
                from: detail.workflow.state,
                to: WorkflowState::Paused,
            });
        }
        self.store.get_workflow_detail(workflow_id)
    }

    /// Resume a `Paused`, `Ready`, or reconciled `RecoveryRequired` workflow (refusing unresolved interrupted steps).
    pub async fn resume_workflow(
        self: &Arc<Self>,
        workflow_id: &str,
        actor: &str,
        blocking: bool,
    ) -> Result<WorkflowDetail, WorkflowError> {
        let detail = self.store.get_workflow_detail(workflow_id)?;
        if !matches!(
            detail.workflow.state,
            WorkflowState::Paused | WorkflowState::Ready | WorkflowState::RecoveryRequired
        ) {
            return Err(WorkflowError::InvalidTransition {
                from: detail.workflow.state,
                to: WorkflowState::Running,
            });
        }

        // Refuse blind resume if any non-idempotent step was interrupted and remains unresolved!
        if detail
            .steps
            .iter()
            .any(|s| s.status == StepStatus::RecoveryRequired)
        {
            return Err(WorkflowError::ValidationFailed(
                "One or more interrupted steps are in RecoveryRequired. Explicitly retry_step or cancel_workflow first."
                    .to_string(),
            ));
        }

        let _ = self.store.record_event(
            workflow_id,
            "WorkflowResumed",
            None,
            actor,
            &detail.workflow.correlation_id,
            &json!({ "previous_state": detail.workflow.state.as_str() }),
        );

        if blocking {
            self.execute_workflow_blocking(workflow_id).await
        } else {
            self.spawn_execution(workflow_id)?;
            self.store.get_workflow_detail(workflow_id)
        }
    }

    /// Cooperatively cancel an active workflow or immediately mark non-terminal steps `Cancelled`.
    pub fn cancel_workflow(
        &self,
        workflow_id: &str,
        actor: &str,
    ) -> Result<WorkflowDetail, WorkflowError> {
        let detail = self.store.get_workflow_detail(workflow_id)?;
        if detail.workflow.state.is_terminal() {
            return Ok(detail);
        }
        if let Some(ctrl) = self.active.get(workflow_id) {
            ctrl.cancel.cancel();
            return self.store.get_workflow_detail(workflow_id);
        }
        self.cancel_remaining_steps(workflow_id, actor)?;
        self.store.transition_workflow(
            workflow_id,
            WorkflowState::Cancelled,
            Some("Cancelled by user."),
            Some("Workflow cancelled."),
            "WorkflowCancelled",
            actor,
            &json!({}),
        )?;
        self.cancellations_count
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.store.get_workflow_detail(workflow_id)
    }

    fn cancel_remaining_steps(&self, workflow_id: &str, actor: &str) -> Result<(), WorkflowError> {
        let detail = self.store.get_workflow_detail(workflow_id)?;
        for step in detail.steps {
            if !step.status.is_terminal() && step.status != StepStatus::Failed {
                let _ = self.store.update_step_status(
                    workflow_id,
                    &step.step_id,
                    StepStatus::Cancelled,
                    None,
                    Some("Cancelled"),
                    Some(FailureKind::Cancelled),
                    None,
                    false,
                    None,
                    None,
                    actor,
                );
            }
        }
        Ok(())
    }

    /// Manually retry an eligible `Failed` or `RecoveryRequired` step, re-issuing approval if high-risk.
    pub fn retry_step(
        &self,
        workflow_id: &str,
        step_id: &str,
        actor: &str,
    ) -> Result<WorkflowDetail, WorkflowError> {
        let detail = self.store.get_workflow_detail(workflow_id)?;
        let step = detail
            .steps
            .iter()
            .find(|s| s.step_id == step_id)
            .ok_or_else(|| WorkflowError::StepNotFound {
                workflow_id: workflow_id.to_string(),
                step_id: step_id.to_string(),
            })?;

        if !matches!(
            step.status,
            StepStatus::Failed | StepStatus::RecoveryRequired
        ) {
            return Err(WorkflowError::ValidationFailed(format!(
                "Step '{step_id}' in state '{}' cannot be retried.",
                step.status
            )));
        }
        if step.failure_kind == Some(FailureKind::SecurityDenied) {
            return Err(WorkflowError::SecurityRejected(format!(
                "Step '{step_id}' was denied by security policy and cannot be retried."
            )));
        }

        let _ = self
            .store
            .reset_step_for_retry(workflow_id, step_id, true, actor)?;

        if step.requires_approval {
            // Re-require explicit human approval on retry rather than reusing prior approval.
            let fresh_step = self
                .store
                .get_workflow_detail(workflow_id)?
                .steps
                .into_iter()
                .find(|s| s.step_id == step_id);
            if let Some(st) = fresh_step {
                let _ = self.store.update_step_status(
                    workflow_id,
                    step_id,
                    StepStatus::WaitingApproval,
                    None,
                    Some("Fresh approval required for step retry."),
                    None,
                    None,
                    false,
                    None,
                    None,
                    actor,
                );
                let rec = self.security.issue_approval_record(
                    workflow_id,
                    &st,
                    &detail.workflow.user_id,
                    &detail.workflow.session_id,
                    None,
                    &self.audit,
                );
                self.store
                    .insert_approval_record(&rec, &detail.workflow.correlation_id, actor)?;
            }
        }

        if matches!(
            detail.workflow.state,
            WorkflowState::Failed | WorkflowState::RecoveryRequired | WorkflowState::Paused
        ) {
            let next_wf_state = if step.requires_approval {
                WorkflowState::AwaitingApproval
            } else {
                WorkflowState::Ready
            };
            if detail.workflow.state.can_transition_to(next_wf_state) {
                let _ = self.store.transition_workflow(
                    workflow_id,
                    next_wf_state,
                    None,
                    None,
                    "WorkflowStepRetryQueued",
                    actor,
                    &json!({ "step_id": step_id }),
                )?;
            } else if detail.workflow.state == WorkflowState::Failed {
                // Failed -> Running is allowed; transition via Planning or directly Ready/Running on resume.
                let _ = self.store.record_event(
                    workflow_id,
                    "WorkflowStepRetryQueued",
                    Some(step_id),
                    actor,
                    &detail.workflow.correlation_id,
                    &json!({ "step_id": step_id }),
                );
            }
        }

        self.store.get_workflow_detail(workflow_id)
    }

    /// Promote dynamically planned steps to `WaitingApproval` and issue HMAC approval records.
    pub fn require_steps_approval(
        &self,
        workflow_id: &str,
        step_ids: &[String],
        actor: &str,
    ) -> Result<WorkflowDetail, WorkflowError> {
        if step_ids.is_empty() {
            return self.store.get_workflow_detail(workflow_id);
        }
        let detail = self.store.get_workflow_detail(workflow_id)?;
        let mut promoted = false;
        for sid in step_ids {
            let st = self.store.set_step_requires_approval(workflow_id, sid)?;
            if detail
                .approvals
                .iter()
                .all(|a| a.step_id != *sid || a.status != "PENDING")
            {
                let rec = self.security.issue_approval_record(
                    workflow_id,
                    &st,
                    &detail.workflow.user_id,
                    &detail.workflow.session_id,
                    None,
                    &self.audit,
                );
                self.store
                    .insert_approval_record(&rec, &detail.workflow.correlation_id, actor)?;
            }
            promoted = true;
        }
        if promoted && detail.workflow.state == WorkflowState::Ready {
            let _ = self.store.transition_workflow(
                workflow_id,
                WorkflowState::AwaitingApproval,
                None,
                None,
                "ApprovalPolicyEnforced",
                actor,
                &json!({ "step_ids": step_ids }),
            )?;
        }
        self.store.get_workflow_detail(workflow_id)
    }

    pub fn list_workflows(
        &self,
        state_filter: Option<WorkflowState>,
        limit: usize,
    ) -> Result<Vec<WorkflowRecord>, WorkflowError> {
        self.store.list_workflows(state_filter, limit)
    }

    pub fn get_workflow(&self, workflow_id: &str) -> Result<WorkflowDetail, WorkflowError> {
        self.store.get_workflow_detail(workflow_id)
    }

    pub fn get_events(
        &self,
        workflow_id: &str,
        since_seq: i64,
        limit: usize,
    ) -> Result<Vec<WorkflowEvent>, WorkflowError> {
        self.store.get_events(workflow_id, since_seq, limit)
    }

    pub fn telemetry_snapshot(&self) -> WorkflowTelemetrySnapshot {
        WorkflowTelemetrySnapshot {
            planning_ms: self.metrics.get_stats("workflow.planning_ms"),
            model_latency_ms: self.metrics.get_stats("workflow.model_latency_ms"),
            workflow_duration_ms: self.metrics.get_stats("workflow.workflow_duration_ms"),
            step_duration_ms: self.metrics.get_stats("workflow.step_duration_ms"),
            approval_wait_ms: self.metrics.get_stats("workflow.approval_wait_ms"),
            tool_failures: self
                .tool_failures_count
                .load(std::sync::atomic::Ordering::Relaxed),
            retry_count: self
                .retries_count
                .load(std::sync::atomic::Ordering::Relaxed),
            recovery_events: self
                .recoveries_count
                .load(std::sync::atomic::Ordering::Relaxed),
            cancellation_events: self
                .cancellations_count
                .load(std::sync::atomic::Ordering::Relaxed),
            active_workflows: self.active.len(),
        }
    }

    fn emit_bus(
        &self,
        event_type: EventType,
        workflow_id: &str,
        step_id: Option<&str>,
        correlation_id: &str,
        data: Value,
    ) {
        let mut payload = BTreeMap::new();
        payload.insert("workflow_id".to_string(), json!(workflow_id));
        if let Some(sid) = step_id {
            payload.insert("step_id".to_string(), json!(sid));
        }
        payload.insert("data".to_string(), redact_secrets(&data));
        self.events.publish(
            event_type,
            "workflow_engine",
            payload,
            None,
            Some(correlation_id.to_string()),
        );
    }
}

/// Evaluate a step's declared `CompletionCondition` against its arguments and JSON output.
pub fn verify_completion_condition(
    cond: &CompletionCondition,
    args: &Value,
    output: &Value,
) -> bool {
    match cond {
        CompletionCondition::ToolSuccess => true,
        CompletionCondition::NonEmptyOutput => match output {
            Value::Null => false,
            Value::String(s) => !s.trim().is_empty(),
            Value::Array(a) => !a.is_empty(),
            Value::Object(m) => !m.is_empty(),
            _ => true,
        },
        CompletionCondition::OutputContains { text } => {
            let serialized = serde_json::to_string(output).unwrap_or_default();
            serialized.contains(text.as_str())
        }
        CompletionCondition::JsonFieldEquals { pointer, expected } => {
            output.pointer(pointer).is_some_and(|v| v == expected)
        }
        CompletionCondition::FileExists { path_arg } => args
            .get(path_arg)
            .and_then(|v| v.as_str())
            .is_some_and(|p| Path::new(p).exists()),
    }
}

// Return the first `WaitingApproval` step whose upstream dependencies have all `Succeeded`.
fn find_ready_waiting_approval(detail: &WorkflowDetail) -> Option<&WorkflowStepRecord> {
    let status_map: std::collections::HashMap<&str, StepStatus> = detail
        .steps
        .iter()
        .map(|s| (s.step_id.as_str(), s.status))
        .collect();

    detail.steps.iter().find(|s| {
        s.status == StepStatus::WaitingApproval
            && s.dependencies
                .iter()
                .all(|d| matches!(status_map.get(d.as_str()), Some(StepStatus::Succeeded)))
    })
}

// Heuristic error-message classifier separating timeout, security denial, transient, and permanent failures.
fn classify_failure_kind(err: &str) -> FailureKind {
    let lower = err.to_lowercase();
    if lower.contains("timeout") || lower.contains("timed out") {
        FailureKind::Timeout
    } else if lower.contains("denied")
        || lower.contains("unauthorized")
        || lower.contains("forbidden")
    {
        FailureKind::SecurityDenied
    } else if lower.contains("transient") || lower.contains("temporary") || lower.contains("retry")
    {
        FailureKind::Transient
    } else {
        FailureKind::Permanent
    }
}

fn build_honest_completion_summary(detail: &WorkflowDetail) -> String {
    let succeeded: Vec<String> = detail
        .steps
        .iter()
        .filter(|s| s.status == StepStatus::Succeeded)
        .map(|s| format!("{} ({})", s.title, s.tool_name))
        .collect();
    format!(
        "Completed workflow '{}' — verified {}/{} step(s): {}.",
        detail.workflow.objective,
        detail.progress.completed_steps,
        detail.progress.total_steps,
        succeeded.join(", ")
    )
}

// Substitute `{{dep_id.dot.path}}` placeholders from succeeded dependencies while blocking untrusted web text from sensitive sinks.
fn resolve_dependency_placeholders(
    args: &Value,
    deps: &[String],
    all_steps: &[WorkflowStepRecord],
) -> Result<Value, String> {
    resolve_val_recursive(None, args, deps, all_steps)
}

fn resolve_val_recursive(
    param_key: Option<&str>,
    val: &Value,
    deps: &[String],
    all_steps: &[WorkflowStepRecord],
) -> Result<Value, String> {
    match val {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                out.insert(
                    k.clone(),
                    resolve_val_recursive(Some(k.as_str()), v, deps, all_steps)?,
                );
            }
            Ok(Value::Object(out))
        }
        Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(resolve_val_recursive(param_key, item, deps, all_steps)?);
            }
            Ok(Value::Array(out))
        }
        Value::String(s) => {
            let mut result = s.clone();
            let sensitive_sink = matches!(
                param_key,
                Some(
                    "path"
                        | "local_file_path"
                        | "file_path"
                        | "output_path"
                        | "destination"
                        | "url"
                        | "command"
                        | "script"
                        | "binary"
                        | "code"
                )
            );
            let mut cursor = 0usize;
            while let Some(rel_start) = result[cursor..].find("{{") {
                let start = cursor + rel_start;
                let Some(rel_end) = result[start + 2..].find("}}") else {
                    break;
                };
                let end = start + 2 + rel_end;
                let expr = result[start + 2..end].trim();
                let Some((dep_id, field_path)) = expr.split_once('.') else {
                    cursor = end + 2;
                    continue;
                };
                if !deps.iter().any(|d| d == dep_id) {
                    return Err(format!(
                        "Template placeholder '{{{{{expr}}}}}' references undeclared dependency '{dep_id}'."
                    ));
                }
                let dep_step = all_steps
                    .iter()
                    .find(|st| st.step_id == dep_id && st.status == StepStatus::Succeeded)
                    .ok_or_else(|| format!("Dependency step '{dep_id}' output is unavailable."))?;
                let pointer = format!("/{}", field_path.replace('.', "/"));
                let extracted = dep_step
                    .output
                    .as_ref()
                    .and_then(|o| o.pointer(&pointer))
                    .ok_or_else(|| {
                        format!("Field '{field_path}' not found in output of step '{dep_id}'.")
                    })?;

                let replacement = match extracted {
                    Value::String(text) => text.clone(),
                    Value::Number(n) => n.to_string(),
                    Value::Bool(b) => b.to_string(),
                    other => other.to_string(),
                };

                // Security boundary: untrusted external web/browser/connector outputs must never flow into path/URL/command/code sinks.
                let from_untrusted_source = dep_step.tool_name.starts_with("web_")
                    || dep_step.tool_name == "fetch_webpage"
                    || dep_step.tool_name == "browser.inspect_page"
                    || dep_step.tool_name.starts_with("conn.");
                let is_tainted_field = replacement.contains("<untrusted_external_content")
                    || field_path.contains("visible_text")
                    || field_path.contains("summary_report")
                    || (from_untrusted_source && field_path != "session_id");
                if sensitive_sink && is_tainted_field {
                    return Err(format!(
                        "Security boundary refused routing untrusted external text from '{}' into parameter '{}'.",
                        dep_step.tool_name,
                        param_key.unwrap_or_default()
                    ));
                }

                result.replace_range(start..end + 2, &replacement);
                cursor = start + replacement.len();
            }
            Ok(Value::String(result))
        }
        other => Ok(other.clone()),
    }
}
