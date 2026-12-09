//! Background Automation & Trigger Engine (`AutomationEngine`).
//!
//! # Role in SON
//! Runs SON's persistent background routines: manages routine CRUD/lifecycle, reconciles schedules
//! and interrupted runs on startup, enforces idempotency, quotas, overlap policies, and autonomy
//! profiles, executes each routine run as a durable `WorkflowEngine` workflow, and drives the
//! adaptive background runtime loop (`run_background_loop`).
//!
//! # Data Flow
//! 1. Triggers originate from `tick_once` (Interval/Calendar/OneTime schedules, debounced FS
//!    events, `ProcessTriggerMonitor`, `ConditionMonitor`, queued overlap runs), OS `notify`
//!    filesystem watchers (`fs_rx`), internal `EventBus` events (`bus_rx`), or manual `run_now`.
//! 2. `dispatch_trigger` checks routine enabled/global-pause state, payload byte limits, durable
//!    idempotency (`claim_idempotency_key`), total/daily quotas, and `OverlapPolicy`
//!    (`Skip`, `Coalesce`, or `BoundedQueue`), then inserts a `RoutineRunRecord`.
//! 3. `execute_run_via_workflow` acquires a `Semaphore(max_concurrent_runs)` permit, wraps trigger
//!    payloads as untrusted content, creates a `WorkflowEngine` workflow, enforces
//!    `autonomy::enforce_routine_*` (including after dynamic LLM planning), runs the workflow
//!    under `max_runtime_seconds` + cancellation, and syncs run/routine states and notifications.
//!
//! # Concurrency & Resource Invariants
//! - Concurrent active runs are bounded by `active_run_sem` (`max_concurrent_runs`, default 2),
//!   and global LLM planning calls are rate-limited (`max_model_calls_per_hour_global`).
//! - `run_background_loop` reconciles OS `notify` watchers only when `store.mutation_seq()` changes
//!   and computes adaptive sleep intervals via `AdaptiveResourceGovernor` + earliest `next_run_at`
//!   so idle CPU/disk churn stays minimal.
//! - Consecutive failures reaching `auto_pause_after_failures` automatically pause and disable the
//!   offending routine.

use crate::autonomy::{
    enforce_routine_plan_security, enforce_routine_planned_steps,
    validate_routine_definition_security, wrap_trigger_payload_untrusted,
};
use crate::conditions::ConditionMonitor;
use crate::error::AutomationError;
use crate::model::{
    now_utc_rfc3339, ApprovalPolicy, AutomationEngineStatus, AutonomyProfile,
    BackgroundRoutineRecord, CreateRoutineRequest, EventSourceHealth, FsEventKind,
    NotificationPreferences, OverlapPolicy, QueuedTriggerRecord, RoutineDetail,
    RoutineNotification, RoutineRunRecord, RoutineRunState, RoutineState, TriggerDefinition,
    UpdateRoutineRequest,
};
use crate::scheduler::{
    compute_next_run, describe_dst_behavior, reconcile_schedule_due, resolve_timezone,
    validate_trigger, SystemTimeSource, TimeSource,
};
use crate::store::AutomationStore;
use crate::triggers::{
    internal_event_matches_routine, FilesystemTriggerTracker, ProcessProbe, ProcessTriggerMonitor,
    SysinfoProcessProbe,
};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use dashmap::DashMap;
use notify::event::ModifyKind;
use notify::{
    Config as NotifyConfig, EventKind as NotifyEventKind, RecommendedWatcher, RecursiveMode,
    Watcher,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use son_runtime::{
    AdaptiveResourceGovernor, EventBus, EventType, HealthMonitor, RuntimeMode, ServiceStatus,
    SonEvent,
};
use son_security::audit::AuditEventInput;
use son_security::{IdentityManager, SecurityAuditLogger, SecurityPolicyEngine, SessionManager};
use son_telemetry::PerformanceMetrics;
use son_tools::DefensiveToolRegistry;
use son_workflow::{WorkflowEngine, WorkflowState};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// Global capacity, concurrency, payload-size, and LLM rate-limit configuration for `AutomationEngine`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutomationEngineConfig {
    pub max_active_routines: usize,
    pub max_concurrent_runs: usize,
    pub max_queued_events: usize,
    pub max_concurrent_steps_per_run: usize,
    pub max_event_payload_bytes: usize,
    pub max_model_calls_per_hour_global: u32,
}

impl Default for AutomationEngineConfig {
    fn default() -> Self {
        Self {
            max_active_routines: 32,
            max_concurrent_runs: 2,
            max_queued_events: 128,
            max_concurrent_steps_per_run: 2,
            max_event_payload_bytes: 16 * 1024,
            max_model_calls_per_hour_global: 30,
        }
    }
}

/// Summary of startup routine loading, interrupted-run recovery, and missed-schedule reconciliation.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AutomationRecoveryReport {
    pub loaded_routines: usize,
    pub corrupted_routines: Vec<String>,
    pub reconciled_schedules: usize,
    pub skipped_missed_runs: u32,
    pub queued_restored: usize,
    pub interrupted_marked_recovery: usize,
    pub completed_reconciled: usize,
}

/// Orchestrates persistent background routines, trigger sources, security gates, and workflow execution.
pub struct AutomationEngine {
    pub config: AutomationEngineConfig,
    pub store: Arc<AutomationStore>,
    pub clock: Arc<dyn TimeSource>,
    pub process_probe: Arc<dyn ProcessProbe>,
    pub fs_tracker: Arc<FilesystemTriggerTracker>,
    pub proc_monitor: Arc<ProcessTriggerMonitor>,
    pub condition_monitor: Arc<ConditionMonitor>,
    pub workflow: Arc<WorkflowEngine>,
    pub registry: DefensiveToolRegistry,
    pub policy: Arc<SecurityPolicyEngine>,
    pub identity: Arc<IdentityManager>,
    pub sessions: Arc<SessionManager>,
    pub audit: Arc<SecurityAuditLogger>,
    pub events: Arc<EventBus>,
    pub metrics: Arc<PerformanceMetrics>,
    pub health: Arc<HealthMonitor>,
    startup_recovery_done: AtomicBool,
    dropped_or_coalesced: AtomicU64,
    dedup_suppressed: AtomicU64,
    active_run_sem: Arc<Semaphore>,
    run_tokens: DashMap<String, CancellationToken>,
    model_call_timestamps: Mutex<Vec<DateTime<Utc>>>,
    crashed_browser_sessions: AtomicUsize,
    governor: Mutex<Option<Arc<AdaptiveResourceGovernor>>>,
    bg_tick_count: AtomicU64,
}

impl std::fmt::Debug for AutomationEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AutomationEngine")
            .field("db_path", &self.store.db_path)
            .field("max_concurrent_runs", &self.config.max_concurrent_runs)
            .finish()
    }
}

impl AutomationEngine {
    /// Open `AutomationStore`, initialize trigger monitors/semaphores, and register health status.
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        db_path: impl AsRef<Path>,
        config: AutomationEngineConfig,
        workflow: Arc<WorkflowEngine>,
        registry: DefensiveToolRegistry,
        policy: Arc<SecurityPolicyEngine>,
        identity: Arc<IdentityManager>,
        sessions: Arc<SessionManager>,
        audit: Arc<SecurityAuditLogger>,
        events: Arc<EventBus>,
        metrics: Arc<PerformanceMetrics>,
        health: Arc<HealthMonitor>,
        clock: Option<Arc<dyn TimeSource>>,
        process_probe: Option<Arc<dyn ProcessProbe>>,
    ) -> Result<Arc<Self>, AutomationError> {
        let store = Arc::new(AutomationStore::open(db_path)?);
        let max_runs = config.max_concurrent_runs.max(1);
        health.set_status(
            "automation_scheduler",
            ServiceStatus::Online,
            0.0,
            "initialized",
        );

        Ok(Arc::new(Self {
            config,
            store,
            clock: clock.unwrap_or_else(|| Arc::new(SystemTimeSource)),
            process_probe: process_probe.unwrap_or_else(|| Arc::new(SysinfoProcessProbe)),
            fs_tracker: Arc::new(FilesystemTriggerTracker::default()),
            proc_monitor: Arc::new(ProcessTriggerMonitor::default()),
            condition_monitor: Arc::new(ConditionMonitor::default()),
            workflow,
            registry,
            policy,
            identity,
            sessions,
            audit,
            events,
            metrics,
            health,
            startup_recovery_done: AtomicBool::new(false),
            dropped_or_coalesced: AtomicU64::new(0),
            dedup_suppressed: AtomicU64::new(0),
            active_run_sem: Arc::new(Semaphore::new(max_runs)),
            run_tokens: DashMap::new(),
            model_call_timestamps: Mutex::new(Vec::new()),
            crashed_browser_sessions: AtomicUsize::new(0),
            governor: Mutex::new(None),
            bg_tick_count: AtomicU64::new(0),
        }))
    }

    /// Attach the adaptive resource governor so `run_background_loop` honors battery/load polling intervals.
    pub fn set_governor(&self, governor: Arc<AdaptiveResourceGovernor>) {
        *self.governor.lock() = Some(governor);
        self.store.wakeup_handle().notify_one();
    }

    pub fn background_tick_count(&self) -> u64 {
        self.bg_tick_count.load(Ordering::Relaxed)
    }

    pub fn set_crashed_browser_count(&self, count: usize) {
        self.crashed_browser_sessions
            .store(count, Ordering::Relaxed);
    }

    /// Validate trigger/timezone/autonomy/roots, persist a new routine, and seed any FS snapshot.
    pub fn create_routine(
        &self,
        req: CreateRoutineRequest,
    ) -> Result<BackgroundRoutineRecord, AutomationError> {
        let name = req.name.trim();
        if name.is_empty() || name.len() > 160 {
            return Err(AutomationError::Validation(
                "Routine name must be 1..=160 characters.".to_string(),
            ));
        }
        if req.workflow_template.objective_template.trim().is_empty() {
            return Err(AutomationError::Validation(
                "workflow_template.objective_template cannot be empty.".to_string(),
            ));
        }

        let canon_user = self
            .identity
            .resolve_user_id(&req.user_id)
            .unwrap_or_else(|| req.user_id.clone());
        if !self.policy.is_user_authorized(&canon_user, "") {
            return Err(AutomationError::PolicyDenied(format!(
                "User '{canon_user}' is not authorized to create routines."
            )));
        }

        let existing = self.store.list_routines()?;
        let active_count = existing.iter().filter(|r| r.enabled).count();
        if req.enabled && active_count >= self.config.max_active_routines {
            return Err(AutomationError::QuotaExceeded(format!(
                "Active routine limit ({}) reached.",
                self.config.max_active_routines
            )));
        }

        validate_trigger(&req.trigger, &req.timezone)?;
        let (_tz, resolved_iana, _note) = resolve_timezone(&req.timezone)?;
        let dst_note = describe_dst_behavior(&req.trigger, &resolved_iana);

        let mut merged_roots = req.allowed_roots.clone();
        if let TriggerDefinition::Filesystem { root_dir, .. } = &req.trigger {
            if !merged_roots.iter().any(|r| r == root_dir) {
                merged_roots.push(root_dir.clone());
            }
        }
        let canon_roots = validate_routine_definition_security(
            &req.allowed_tools,
            &merged_roots,
            req.autonomy_profile,
        )?;

        let mut effective_approval_policy = req.approval_policy;
        if req.autonomy_profile == AutonomyProfile::ObserveOnly {
            effective_approval_policy = ApprovalPolicy::NeverMutate;
        }

        let now = self.clock.now_utc();
        let next_dt = if req.enabled {
            compute_next_run(&req.trigger, &req.timezone, now, now, false)?.0
        } else {
            None
        };

        let routine_id = format!("rtn_{}", Uuid::new_v4().simple());
        let state = if req.enabled {
            RoutineState::WaitingForTrigger
        } else {
            RoutineState::Disabled
        };

        let rec = BackgroundRoutineRecord {
            routine_id: routine_id.clone(),
            name: name.to_string(),
            description: req.description.trim().to_string(),
            enabled: req.enabled,
            state,
            version: 1,
            user_id: canon_user.clone(),
            trigger: req.trigger,
            workflow_template: req.workflow_template,
            allowed_tools: req.allowed_tools,
            allowed_roots: canon_roots,
            autonomy_profile: req.autonomy_profile,
            approval_policy: effective_approval_policy,
            timezone: req.timezone,
            resolved_iana_timezone: resolved_iana,
            dst_behavior_note: dst_note,
            missed_run_policy: req.missed_run_policy,
            overlap_policy: req.overlap_policy,
            limits: req.limits,
            retry_policy: req.retry_policy,
            consecutive_failures: 0,
            total_runs: 0,
            notify_on_start: req.notify_on_start,
            idempotent_safe: req.idempotent_safe,
            created_at: now.to_rfc3339(),
            updated_at: now.to_rfc3339(),
            last_run_at: None,
            next_run_at: next_dt.map(|d| d.to_rfc3339()),
        };

        if let Some(plan) = &rec.workflow_template.plan {
            enforce_routine_plan_security(&rec, plan, &self.registry, &self.policy)?;
        }

        self.store.insert_routine(&rec)?;
        let corr = format!("corr_{routine_id}");
        let _ = self.store.append_event(
            &format!("lifecycle_{routine_id}"),
            &routine_id,
            "RoutineCreated",
            &canon_user,
            &corr,
            &json!({ "name": rec.name, "version": rec.version, "autonomy": rec.autonomy_profile }),
        );
        if rec.enabled {
            let _ = self.store.append_event(
                &format!("lifecycle_{routine_id}"),
                &routine_id,
                "RoutineEnabled",
                &canon_user,
                &corr,
                &json!({ "next_run_at": rec.next_run_at }),
            );
        }

        if let TriggerDefinition::Filesystem {
            root_dir,
            extension_filters,
            filename_contains,
            max_file_size_bytes,
            ..
        } = &rec.trigger
        {
            let res = self.fs_tracker.seed_existing_snapshot(
                &routine_id,
                Path::new(root_dir),
                extension_filters,
                filename_contains.as_deref(),
                *max_file_size_bytes,
            );
            let _ = self.store.upsert_source_health(&EventSourceHealth {
                source_id: format!("fs_{routine_id}"),
                routine_id: Some(routine_id.clone()),
                source_kind: "filesystem".to_string(),
                healthy: res.is_ok(),
                status: if res.is_ok() {
                    "Watching"
                } else {
                    "Unavailable"
                }
                .to_string(),
                detail: match res {
                    Ok(()) => format!("Watching canonical folder '{root_dir}'"),
                    Err(e) => e.to_string(),
                },
                updated_at: now_utc_rfc3339(),
            });
        }

        self.audit.log_event(AuditEventInput {
            event_type: "ROUTINE_CREATED",
            actor: &canon_user,
            session_id: "",
            request_id: Some(&corr),
            tool_name: None,
            arguments: None,
            risk_level: Some("LOW"),
            approval_id: None,
            status: "SUCCESS",
            details: BTreeMap::from([
                ("routine_id".to_string(), json!(rec.routine_id)),
                ("name".to_string(), json!(rec.name)),
            ]),
        });

        Ok(rec)
    }

    /// Validate and apply partial updates to a routine, incrementing its `version` to invalidate stale approvals.
    pub fn update_routine(
        &self,
        routine_id: &str,
        req: UpdateRoutineRequest,
        actor: &str,
    ) -> Result<BackgroundRoutineRecord, AutomationError> {
        let mut rec = self.store.get_routine(routine_id)?;
        if let Some(n) = req.name {
            let trimmed = n.trim();
            if trimmed.is_empty() || trimmed.len() > 160 {
                return Err(AutomationError::Validation(
                    "Invalid routine name".to_string(),
                ));
            }
            rec.name = trimmed.to_string();
        }
        if let Some(d) = req.description {
            rec.description = d.trim().to_string();
        }
        if let Some(t) = req.trigger {
            rec.trigger = t;
        }
        if let Some(tpl) = req.workflow_template {
            rec.workflow_template = tpl;
        }
        if let Some(tools) = req.allowed_tools {
            rec.allowed_tools = tools;
        }
        if let Some(roots) = req.allowed_roots {
            rec.allowed_roots = roots;
        }
        if let Some(prof) = req.autonomy_profile {
            rec.autonomy_profile = prof;
        }
        if let Some(appr) = req.approval_policy {
            rec.approval_policy = appr;
        }
        if let Some(tz) = req.timezone {
            rec.timezone = tz;
        }
        if let Some(mr) = req.missed_run_policy {
            rec.missed_run_policy = mr;
        }
        if let Some(ov) = req.overlap_policy {
            rec.overlap_policy = ov;
        }
        if let Some(lim) = req.limits {
            rec.limits = lim;
        }
        if let Some(rp) = req.retry_policy {
            rec.retry_policy = rp;
        }
        if let Some(nos) = req.notify_on_start {
            rec.notify_on_start = nos;
        }
        if let Some(idem) = req.idempotent_safe {
            rec.idempotent_safe = idem;
        }

        validate_trigger(&rec.trigger, &rec.timezone)?;
        let (_tz, resolved_iana, _note) = resolve_timezone(&rec.timezone)?;
        rec.resolved_iana_timezone = resolved_iana.clone();
        rec.dst_behavior_note = describe_dst_behavior(&rec.trigger, &resolved_iana);
        rec.allowed_roots = validate_routine_definition_security(
            &rec.allowed_tools,
            &rec.allowed_roots,
            rec.autonomy_profile,
        )?;
        if let Some(plan) = &rec.workflow_template.plan {
            enforce_routine_plan_security(&rec, plan, &self.registry, &self.policy)?;
        }

        let now = self.clock.now_utc();
        rec.version += 1;
        rec.updated_at = now.to_rfc3339();
        rec.next_run_at = if rec.enabled {
            compute_next_run(&rec.trigger, &rec.timezone, now, now, false)?
                .0
                .map(|d| d.to_rfc3339())
        } else {
            None
        };

        self.store.update_routine(&rec)?;
        let _ = self.store.append_event(
            &format!("lifecycle_{}", rec.routine_id),
            &rec.routine_id,
            "RoutineUpdated",
            actor,
            &format!("corr_upd_{}", rec.routine_id),
            &json!({ "version": rec.version }),
        );
        Ok(rec)
    }

    pub fn enable_routine(
        &self,
        routine_id: &str,
        actor: &str,
    ) -> Result<BackgroundRoutineRecord, AutomationError> {
        let mut rec = self.store.get_routine(routine_id)?;
        let now = self.clock.now_utc();
        rec.enabled = true;
        rec.state = RoutineState::WaitingForTrigger;
        rec.consecutive_failures = 0;
        rec.next_run_at = compute_next_run(&rec.trigger, &rec.timezone, now, now, false)?
            .0
            .map(|d| d.to_rfc3339());
        rec.updated_at = now.to_rfc3339();
        self.store.update_routine(&rec)?;
        let _ = self.store.append_event(
            &format!("lifecycle_{}", rec.routine_id),
            &rec.routine_id,
            "RoutineEnabled",
            actor,
            &format!("corr_en_{}", rec.routine_id),
            &json!({ "next_run_at": rec.next_run_at }),
        );
        Ok(rec)
    }

    pub fn disable_routine(
        &self,
        routine_id: &str,
        actor: &str,
    ) -> Result<BackgroundRoutineRecord, AutomationError> {
        let updated = self.store.transition_routine_state(
            routine_id,
            RoutineState::Disabled,
            Some(false),
            Some(None),
        )?;
        let _ = self.store.append_event(
            &format!("lifecycle_{routine_id}"),
            routine_id,
            "RoutineDisabled",
            actor,
            &format!("corr_dis_{routine_id}"),
            &json!({}),
        );
        Ok(updated)
    }

    pub fn pause_routine(
        &self,
        routine_id: &str,
        actor: &str,
    ) -> Result<BackgroundRoutineRecord, AutomationError> {
        let updated =
            self.store
                .transition_routine_state(routine_id, RoutineState::Paused, None, None)?;
        let _ = self.store.append_event(
            &format!("lifecycle_{routine_id}"),
            routine_id,
            "RunPaused",
            actor,
            &format!("corr_pause_{routine_id}"),
            &json!({}),
        );
        Ok(updated)
    }

    pub fn resume_routine(
        &self,
        routine_id: &str,
        actor: &str,
    ) -> Result<BackgroundRoutineRecord, AutomationError> {
        let mut rec = self.store.get_routine(routine_id)?;
        let now = self.clock.now_utc();
        rec.enabled = true;
        rec.state = RoutineState::WaitingForTrigger;
        rec.next_run_at = compute_next_run(&rec.trigger, &rec.timezone, now, now, false)?
            .0
            .map(|d| d.to_rfc3339());
        rec.updated_at = now.to_rfc3339();
        self.store.update_routine(&rec)?;
        let _ = self.store.append_event(
            &format!("lifecycle_{routine_id}"),
            routine_id,
            "RunResumed",
            actor,
            &format!("corr_res_{routine_id}"),
            &json!({}),
        );
        Ok(rec)
    }

    pub fn delete_routine(&self, routine_id: &str, _actor: &str) -> Result<bool, AutomationError> {
        self.store.delete_routine(routine_id)
    }

    pub fn duplicate_routine(
        &self,
        routine_id: &str,
        actor: &str,
    ) -> Result<BackgroundRoutineRecord, AutomationError> {
        let src = self.store.get_routine(routine_id)?;
        self.create_routine(CreateRoutineRequest {
            name: format!("{} (Copy)", src.name),
            description: src.description,
            enabled: false,
            user_id: actor.to_string(),
            trigger: src.trigger,
            workflow_template: src.workflow_template,
            allowed_tools: src.allowed_tools,
            allowed_roots: src.allowed_roots,
            autonomy_profile: src.autonomy_profile,
            approval_policy: src.approval_policy,
            timezone: src.timezone,
            missed_run_policy: src.missed_run_policy,
            overlap_policy: src.overlap_policy,
            limits: src.limits,
            retry_policy: src.retry_policy,
            notify_on_start: src.notify_on_start,
            idempotent_safe: src.idempotent_safe,
        })
    }

    /// Set `global_paused` and cooperatively pause all currently active routine workflows.
    pub fn pause_all(&self, actor: &str) -> Result<(), AutomationError> {
        self.store.set_global_paused(true)?;
        let active = self.store.list_active_runs()?;
        for run in active {
            if let Some(wf_id) = &run.workflow_id {
                let _ = self.workflow.pause_workflow(wf_id, actor);
            }
        }
        self.events.publish(
            EventType::AutomationPaused,
            "automation",
            BTreeMap::from([("actor".to_string(), json!(actor))]),
            None,
            None,
        );
        self.health.set_status(
            "automation_scheduler",
            ServiceStatus::Degraded,
            0.0,
            "paused by user",
        );
        Ok(())
    }

    /// Clear `global_paused` and restore scheduler health status to `Online`.
    pub fn resume_all(&self, actor: &str) -> Result<(), AutomationError> {
        self.store.set_global_paused(false)?;
        self.events.publish(
            EventType::AutomationResumed,
            "automation",
            BTreeMap::from([("actor".to_string(), json!(actor))]),
            None,
            None,
        );
        self.health
            .set_status("automation_scheduler", ServiceStatus::Online, 0.0, "active");
        Ok(())
    }

    /// Emergency-stop all queued, running, and approval-waiting routine runs and cancel their workflows.
    pub fn stop_active_runs(&self, actor: &str) -> Result<usize, AutomationError> {
        let active = self.store.list_active_runs()?;
        let mut stopped = 0usize;
        for mut run in active {
            if let Some(tok) = self.run_tokens.get(&run.run_id) {
                tok.cancel();
            }
            if let Some(wf_id) = &run.workflow_id {
                let _ = self.workflow.cancel_workflow(wf_id, actor);
            }
            run.state = RoutineRunState::Cancelled;
            run.completed_at = Some(now_utc_rfc3339());
            run.updated_at = now_utc_rfc3339();
            let _ = self.store.update_run(&run);
            let _ = self.store.append_event(
                &run.run_id,
                &run.routine_id,
                "RunFailed",
                actor,
                &run.correlation_id,
                &json!({ "reason": "Stopped by global emergency stop" }),
            );
            stopped += 1;
        }
        Ok(stopped)
    }

    /// Trigger an enabled routine immediately on behalf of an authorized user.
    pub async fn run_now(
        self: &Arc<Self>,
        routine_id: &str,
        actor: &str,
        payload_override: Option<Value>,
        wait: bool,
    ) -> Result<RoutineRunRecord, AutomationError> {
        let routine = self.store.get_routine(routine_id)?;
        if !routine.enabled || routine.state == RoutineState::Disabled {
            return Err(AutomationError::PolicyDenied(format!(
                "Routine '{}' is disabled.",
                routine.name
            )));
        }
        let canon_actor = self
            .identity
            .resolve_user_id(actor)
            .unwrap_or_else(|| actor.to_string());
        if !self.policy.is_user_authorized(&canon_actor, "") {
            return Err(AutomationError::PolicyDenied(format!(
                "Unauthorized actor '{canon_actor}'."
            )));
        }

        let ev_id = format!("manual_{}", Uuid::new_v4().simple());
        let idem = format!(
            "{}:{}:manual:{}",
            routine.routine_id, routine.version, ev_id
        );
        self.dispatch_trigger(
            routine_id,
            &ev_id,
            "manual",
            &idem,
            None,
            payload_override.unwrap_or_else(|| json!({ "triggered_by": canon_actor })),
            0,
            true,
            wait,
        )
        .await
    }

    /// Gate, deduplicate, quota-check, overlap-handle, and dispatch a routine trigger into execution.
    #[allow(clippy::too_many_arguments)]
    pub async fn dispatch_trigger(
        self: &Arc<Self>,
        routine_id: &str,
        trigger_event_id: &str,
        trigger_source: &str,
        idempotency_key: &str,
        scheduled_ts: Option<String>,
        payload: Value,
        recursion_depth: u32,
        is_manual_run: bool,
        wait: bool,
    ) -> Result<RoutineRunRecord, AutomationError> {
        self.dispatch_trigger_inner(
            routine_id,
            trigger_event_id,
            trigger_source,
            idempotency_key,
            scheduled_ts,
            payload,
            recursion_depth,
            is_manual_run,
            wait,
            false,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn dispatch_trigger_inner(
        self: &Arc<Self>,
        routine_id: &str,
        trigger_event_id: &str,
        trigger_source: &str,
        idempotency_key: &str,
        scheduled_ts: Option<String>,
        payload: Value,
        recursion_depth: u32,
        is_manual_run: bool,
        wait: bool,
        is_dequeued: bool,
    ) -> Result<RoutineRunRecord, AutomationError> {
        let trigger_start = Instant::now();
        let mut routine = self.store.get_routine(routine_id)?;

        if !routine.enabled
            || routine.state == RoutineState::Disabled
            || routine.state == RoutineState::Paused
        {
            return Err(AutomationError::InvalidTransition {
                from: routine.state.as_str().to_string(),
                to: "Triggered".to_string(),
            });
        }
        if !is_manual_run && self.store.is_global_paused()? {
            return Err(AutomationError::PolicyDenied(
                "Global automation pause is active; automatic run blocked.".to_string(),
            ));
        }

        let payload_bytes = serde_json::to_vec(&payload)?.len();
        if payload_bytes > self.config.max_event_payload_bytes {
            return Err(AutomationError::QuotaExceeded(format!(
                "Event payload size ({payload_bytes} bytes) exceeds limit ({}).",
                self.config.max_event_payload_bytes
            )));
        }

        // Durable idempotency deduplication (skipped only when draining an already-admitted queue item).
        if !is_dequeued
            && !self
                .store
                .claim_idempotency_key(idempotency_key, routine_id, routine.version)?
        {
            self.dedup_suppressed.fetch_add(1, Ordering::Relaxed);
            let _ = self.store.append_event(
                &format!("dedup_{routine_id}"),
                routine_id,
                "TriggerDeduplicated",
                "system:scheduler",
                &format!("corr_{idempotency_key}"),
                &json!({ "idempotency_key": idempotency_key, "trigger_source": trigger_source }),
            );
            return Err(AutomationError::Validation(format!(
                "Duplicate trigger suppressed for key '{idempotency_key}'."
            )));
        }

        // Check quotas
        if let Some(max_total) = routine.limits.max_runs_total {
            if routine.total_runs >= max_total {
                return Err(AutomationError::QuotaExceeded(format!(
                    "Routine '{}' reached max_runs_total ({max_total}).",
                    routine.name
                )));
            }
        }
        let now = self.clock.now_utc();
        let day_start = now
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .map(|ndt| DateTime::<Utc>::from_naive_utc_and_offset(ndt, Utc).to_rfc3339())
            .unwrap_or_else(|| now.to_rfc3339());
        let runs_today = self.store.count_runs_since(routine_id, &day_start)?;
        if runs_today >= routine.limits.max_runs_per_day {
            return Err(AutomationError::QuotaExceeded(format!(
                "Routine '{}' exceeded daily run quota ({}).",
                routine.name, routine.limits.max_runs_per_day
            )));
        }

        // Check overlap policy
        let active_for_routine: Vec<RoutineRunRecord> = self
            .store
            .list_active_runs()?
            .into_iter()
            .filter(|r| r.routine_id == routine_id)
            .collect();
        if !active_for_routine.is_empty() {
            match routine.overlap_policy {
                OverlapPolicy::Skip => {
                    self.dropped_or_coalesced.fetch_add(1, Ordering::Relaxed);
                    let skipped_run = self.create_skipped_run(
                        &routine,
                        trigger_event_id,
                        trigger_source,
                        idempotency_key,
                        scheduled_ts,
                        "Skipped due to active overlapping run",
                    )?;
                    return Ok(skipped_run);
                }
                OverlapPolicy::Coalesce => {
                    let queued_cnt = self.store.count_queued_for_routine(routine_id)?;
                    self.dropped_or_coalesced.fetch_add(1, Ordering::Relaxed);
                    if queued_cnt > 0 {
                        let skipped_run = self.create_skipped_run(
                            &routine,
                            trigger_event_id,
                            trigger_source,
                            idempotency_key,
                            scheduled_ts,
                            "Coalesced into existing queued trigger",
                        )?;
                        return Ok(skipped_run);
                    }
                    let q = QueuedTriggerRecord {
                        queue_id: format!("qt_{}", Uuid::new_v4().simple()),
                        routine_id: routine_id.to_string(),
                        routine_version: routine.version,
                        trigger_event_id: trigger_event_id.to_string(),
                        trigger_source: trigger_source.to_string(),
                        idempotency_key: idempotency_key.to_string(),
                        scheduled_for_utc: scheduled_ts.clone().unwrap_or_else(|| now.to_rfc3339()),
                        payload_json: payload,
                        recursion_depth,
                        enqueued_at: now.to_rfc3339(),
                    };
                    self.store
                        .enqueue_trigger(&q, self.config.max_queued_events)?;
                    let skipped_run = self.create_skipped_run(
                        &routine,
                        trigger_event_id,
                        trigger_source,
                        idempotency_key,
                        scheduled_ts,
                        "Coalesced trigger queued after active run",
                    )?;
                    return Ok(skipped_run);
                }
                OverlapPolicy::BoundedQueue { max_queued } => {
                    let queued_cnt = self.store.count_queued_for_routine(routine_id)?;
                    let cap = (max_queued as usize).clamp(1, 5);
                    if queued_cnt >= cap {
                        self.dropped_or_coalesced.fetch_add(1, Ordering::Relaxed);
                        let skipped_run = self.create_skipped_run(
                            &routine,
                            trigger_event_id,
                            trigger_source,
                            idempotency_key,
                            scheduled_ts,
                            &format!("Overlap bounded queue full ({cap})"),
                        )?;
                        return Ok(skipped_run);
                    }
                    let q = QueuedTriggerRecord {
                        queue_id: format!("qt_{}", Uuid::new_v4().simple()),
                        routine_id: routine_id.to_string(),
                        routine_version: routine.version,
                        trigger_event_id: trigger_event_id.to_string(),
                        trigger_source: trigger_source.to_string(),
                        idempotency_key: idempotency_key.to_string(),
                        scheduled_for_utc: scheduled_ts.clone().unwrap_or_else(|| now.to_rfc3339()),
                        payload_json: payload,
                        recursion_depth,
                        enqueued_at: now.to_rfc3339(),
                    };
                    self.store
                        .enqueue_trigger(&q, self.config.max_queued_events)?;
                    let queued_run = RoutineRunRecord {
                        run_id: format!("rrun_{}", Uuid::new_v4().simple()),
                        routine_id: routine.routine_id.clone(),
                        routine_version: routine.version,
                        trigger_event_id: trigger_event_id.to_string(),
                        trigger_source: trigger_source.to_string(),
                        idempotency_key: idempotency_key.to_string(),
                        trigger_timestamp: now.to_rfc3339(),
                        scheduled_timestamp: scheduled_ts,
                        started_at: None,
                        completed_at: None,
                        workflow_id: None,
                        state: RoutineRunState::Queued,
                        result_summary: Some("Queued behind active run".to_string()),
                        approval_state: None,
                        approval_id: None,
                        failure_info: None,
                        retry_count: 0,
                        recursion_depth,
                        resource_usage_json: json!({}),
                        correlation_id: format!("corr_run_{}", Uuid::new_v4().simple()),
                        created_at: now.to_rfc3339(),
                        updated_at: now.to_rfc3339(),
                    };
                    self.store.insert_run(&queued_run)?;
                    let _ = self.store.append_event(
                        &queued_run.run_id,
                        &routine.routine_id,
                        "RunQueued",
                        "system:scheduler",
                        &queued_run.correlation_id,
                        &json!({ "queue_id": q.queue_id }),
                    );
                    return Ok(queued_run);
                }
            }
        }

        // Create or promote Run ledger record cleanly so BoundedQueue runs never strand in 'Queued'.
        let (run_id, corr_id, run) = if is_dequeued {
            if let Some(mut promoted) = self
                .store
                .find_queued_run_by_idempotency(routine_id, idempotency_key)?
            {
                let rid = promoted.run_id.clone();
                let cid = promoted.correlation_id.clone();
                promoted.state = RoutineRunState::Running;
                promoted.started_at = Some(now.to_rfc3339());
                promoted.result_summary = None;
                promoted.resource_usage_json = json!({ "trigger_payload_bytes": payload_bytes });
                promoted.updated_at = now.to_rfc3339();
                self.store.update_run(&promoted)?;
                (rid, cid, promoted)
            } else {
                let run_id = format!("rrun_{}", Uuid::new_v4().simple());
                let corr_id = format!("corr_{run_id}");
                let run = RoutineRunRecord {
                    run_id: run_id.clone(),
                    routine_id: routine.routine_id.clone(),
                    routine_version: routine.version,
                    trigger_event_id: trigger_event_id.to_string(),
                    trigger_source: trigger_source.to_string(),
                    idempotency_key: idempotency_key.to_string(),
                    trigger_timestamp: now.to_rfc3339(),
                    scheduled_timestamp: scheduled_ts,
                    started_at: Some(now.to_rfc3339()),
                    completed_at: None,
                    workflow_id: None,
                    state: RoutineRunState::Running,
                    result_summary: None,
                    approval_state: None,
                    approval_id: None,
                    failure_info: None,
                    retry_count: 0,
                    recursion_depth,
                    resource_usage_json: json!({ "trigger_payload_bytes": payload_bytes }),
                    correlation_id: corr_id.clone(),
                    created_at: now.to_rfc3339(),
                    updated_at: now.to_rfc3339(),
                };
                self.store.insert_run(&run)?;
                (run_id, corr_id, run)
            }
        } else {
            let run_id = format!("rrun_{}", Uuid::new_v4().simple());
            let corr_id = format!("corr_{run_id}");
            let run = RoutineRunRecord {
                run_id: run_id.clone(),
                routine_id: routine.routine_id.clone(),
                routine_version: routine.version,
                trigger_event_id: trigger_event_id.to_string(),
                trigger_source: trigger_source.to_string(),
                idempotency_key: idempotency_key.to_string(),
                trigger_timestamp: now.to_rfc3339(),
                scheduled_timestamp: scheduled_ts,
                started_at: Some(now.to_rfc3339()),
                completed_at: None,
                workflow_id: None,
                state: RoutineRunState::Running,
                result_summary: None,
                approval_state: None,
                approval_id: None,
                failure_info: None,
                retry_count: 0,
                recursion_depth,
                resource_usage_json: json!({ "trigger_payload_bytes": payload_bytes }),
                correlation_id: corr_id.clone(),
                created_at: now.to_rfc3339(),
                updated_at: now.to_rfc3339(),
            };
            self.store.insert_run(&run)?;
            (run_id, corr_id, run)
        };
        let _ = self.store.append_event(
            &run_id,
            &routine.routine_id,
            "TriggerDetected",
            trigger_source,
            &corr_id,
            &json!({ "trigger_event_id": trigger_event_id }),
        );
        let _ = self.store.append_event(
            &run_id,
            &routine.routine_id,
            "RunStarted",
            &routine.user_id,
            &corr_id,
            &json!({ "routine_version": routine.version }),
        );

        routine.state = RoutineState::Running;
        routine.last_run_at = Some(now.to_rfc3339());
        routine.updated_at = now.to_rfc3339();
        self.store.update_routine(&routine)?;

        if routine.notify_on_start {
            let _ = self.emit_respecting_quiet_hours(
                Some(&routine.routine_id),
                Some(&run_id),
                "routine_started",
                &format!("Routine Started: {}", routine.name),
                &format!("Triggered via {trigger_source}."),
                "info",
            );
        }
        self.events.publish(
            EventType::RoutineRunStarted,
            "automation",
            BTreeMap::from([
                ("routine_id".to_string(), json!(routine.routine_id)),
                ("run_id".to_string(), json!(run_id)),
                ("recursion_depth".to_string(), json!(recursion_depth)),
            ]),
            None,
            Some(corr_id.clone()),
        );

        let trigger_ms = trigger_start.elapsed().as_secs_f64() * 1000.0;
        self.metrics
            .record("automation.trigger_latency_ms", trigger_ms);

        let eng = Arc::clone(self);
        if wait {
            eng.execute_run_via_workflow(routine, run, payload).await
        } else {
            let run_ret = run.clone();
            tokio::spawn(async move {
                let _ = eng.execute_run_via_workflow(routine, run, payload).await;
            });
            Ok(run_ret)
        }
    }

    // Execute a claimed run inside a fresh automation session via `WorkflowEngine`, enforcing autonomy and runtime caps.
    async fn execute_run_via_workflow(
        self: Arc<Self>,
        mut routine: BackgroundRoutineRecord,
        mut run: RoutineRunRecord,
        trigger_payload: Value,
    ) -> Result<RoutineRunRecord, AutomationError> {
        let exec_start = Instant::now();
        let _permit = self
            .active_run_sem
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| {
                AutomationError::QuotaExceeded(
                    "Automation concurrency semaphore closed".to_string(),
                )
            })?;

        let run_cancel = CancellationToken::new();
        self.run_tokens
            .insert(run.run_id.clone(), run_cancel.clone());

        let sess = self
            .sessions
            .create_session(
                &routine.user_id,
                "automation",
                None,
                &self.identity,
                Some(&self.audit),
            )
            .map_err(AutomationError::PolicyDenied)?;

        // Wrap untrusted trigger metadata safely so payloads cannot override routine objectives/tools.
        let untrusted_context = wrap_trigger_payload_untrusted(
            &run.trigger_source,
            &trigger_payload,
            Some(&self.audit),
        );
        let objective = format!(
            "[Routine: {} | Trigger: {}]\n{}",
            routine.name, run.trigger_source, routine.workflow_template.objective_template
        );

        let wf_res = self
            .workflow
            .create_workflow(&objective, &routine.user_id, &sess.session_id);
        let wf = match wf_res {
            Ok(w) => w,
            Err(e) => {
                return self.finalize_run_failure(
                    &mut routine,
                    &mut run,
                    &format!("Workflow create failed: {e}"),
                );
            }
        };
        run.workflow_id = Some(wf.workflow_id.clone());
        run.updated_at = now_utc_rfc3339();
        let _ = self.store.update_run(&run);

        let plan_to_submit = match &routine.workflow_template.plan {
            Some(tpl_plan) => {
                // Substitute safe read-only context placeholders (e.g. `{{trigger_file}}`) cleanly without touching tool names/permissions
                let mut cloned = tpl_plan.clone();
                if let Some(trig_path) = trigger_payload
                    .get("canonical_path")
                    .and_then(|v| v.as_str())
                {
                    for s in &mut cloned.steps {
                        substitute_literal_in_json(&mut s.arguments, "{{trigger_file}}", trig_path);
                    }
                }
                match enforce_routine_plan_security(&routine, &cloned, &self.registry, &self.policy)
                {
                    Ok(p) => Some(p),
                    Err(e) => {
                        return self.finalize_run_failure(&mut routine, &mut run, &e.to_string());
                    }
                }
            }
            None => {
                if !self.try_record_model_call(routine.limits.max_model_calls_per_hour) {
                    return self.finalize_run_failure(
                        &mut routine,
                        &mut run,
                        "Model invocation frequency quota exceeded; LLM planning deferred.",
                    );
                }
                let _ = &untrusted_context;
                None
            }
        };

        let planned = match self
            .workflow
            .plan_workflow(
                &wf.workflow_id,
                plan_to_submit,
                None,
                &routine.user_id,
                false,
            )
            .await
        {
            Ok(d) => d,
            Err(e) => {
                return self.finalize_run_failure(
                    &mut routine,
                    &mut run,
                    &format!("Workflow plan failed: {e}"),
                );
            }
        };

        // Always re-enforce routine autonomy profile if planner generated dynamic steps!
        if routine.workflow_template.plan.is_none() {
            match enforce_routine_planned_steps(
                &routine,
                &planned.steps,
                &self.registry,
                &self.policy,
            ) {
                Ok(approval_step_ids) => {
                    if !approval_step_ids.is_empty() {
                        if let Err(e) = self.workflow.require_steps_approval(
                            &wf.workflow_id,
                            &approval_step_ids,
                            "system:autonomy",
                        ) {
                            let _ = self
                                .workflow
                                .cancel_workflow(&wf.workflow_id, "system:autonomy");
                            return self.finalize_run_failure(
                                &mut routine,
                                &mut run,
                                &e.to_string(),
                            );
                        }
                    }
                }
                Err(e) => {
                    let _ = self
                        .workflow
                        .cancel_workflow(&wf.workflow_id, "system:autonomy");
                    return self.finalize_run_failure(&mut routine, &mut run, &e.to_string());
                }
            }
        }

        let exec_detail = if routine.workflow_template.auto_execute {
            let max_secs = routine.limits.max_runtime_seconds.clamp(5.0, 3600.0);
            let exec_fut = self.workflow.execute_workflow_blocking(&wf.workflow_id);
            let timed = tokio::select! {
                _ = run_cancel.cancelled() => {
                    let _ = self.workflow.cancel_workflow(&wf.workflow_id, "system:stop");
                    self.run_tokens.remove(&run.run_id);
                    return self.store.get_run(&run.run_id);
                }
                r = tokio::time::timeout(Duration::from_secs_f64(max_secs), exec_fut) => r,
            };
            match timed {
                Ok(Ok(d)) => d,
                Ok(Err(e)) => {
                    self.run_tokens.remove(&run.run_id);
                    return self.finalize_run_failure(
                        &mut routine,
                        &mut run,
                        &format!("Workflow exec failed: {e}"),
                    );
                }
                Err(_) => {
                    let _ = self
                        .workflow
                        .cancel_workflow(&wf.workflow_id, "system:timeout");
                    self.run_tokens.remove(&run.run_id);
                    return self.finalize_run_failure(
                        &mut routine,
                        &mut run,
                        "Routine exceeded max_runtime_seconds timeout.",
                    );
                }
            }
        } else {
            planned
        };

        self.run_tokens.remove(&run.run_id);
        let dur_ms = exec_start.elapsed().as_secs_f64() * 1000.0;
        self.metrics.record("automation.run_duration_ms", dur_ms);

        self.sync_run_with_workflow_detail(&mut routine, &mut run, &exec_detail)
    }

    // Project the underlying workflow outcome back onto `RoutineRunRecord`, `BackgroundRoutineRecord`, and notifications.
    fn sync_run_with_workflow_detail(
        &self,
        routine: &mut BackgroundRoutineRecord,
        run: &mut RoutineRunRecord,
        detail: &son_workflow::WorkflowDetail,
    ) -> Result<RoutineRunRecord, AutomationError> {
        let now = self.clock.now_utc();
        run.updated_at = now.to_rfc3339();
        routine.total_runs += 1;
        routine.updated_at = now.to_rfc3339();

        match detail.workflow.state {
            WorkflowState::Completed => {
                run.state = RoutineRunState::Completed;
                run.completed_at = Some(now.to_rfc3339());
                run.result_summary = detail
                    .workflow
                    .summary
                    .clone()
                    .or_else(|| Some("Workflow completed cleanly.".to_string()));
                routine.consecutive_failures = 0;
                routine.state = if routine.enabled {
                    RoutineState::WaitingForTrigger
                } else {
                    RoutineState::Disabled
                };
                self.store.update_run(run)?;
                self.store.update_routine(routine)?;
                let _ = self.store.append_event(
                    &run.run_id,
                    &routine.routine_id,
                    "RunCompleted",
                    &routine.user_id,
                    &run.correlation_id,
                    &json!({ "workflow_id": detail.workflow.workflow_id }),
                );
                let _ = self.emit_respecting_quiet_hours(
                    Some(&routine.routine_id),
                    Some(&run.run_id),
                    "routine_completed",
                    &format!("Routine Completed: {}", routine.name),
                    run.result_summary
                        .as_deref()
                        .unwrap_or("Completed cleanly."),
                    "info",
                );
                self.events.publish(
                    EventType::RoutineRunCompleted,
                    "automation",
                    BTreeMap::from([
                        ("routine_id".to_string(), json!(routine.routine_id)),
                        ("run_id".to_string(), json!(run.run_id)),
                        ("recursion_depth".to_string(), json!(run.recursion_depth)),
                    ]),
                    None,
                    Some(run.correlation_id.clone()),
                );
            }
            WorkflowState::AwaitingApproval => {
                let pending = detail.approvals.iter().find(|a| a.status == "PENDING");
                run.state = RoutineRunState::AwaitingApproval;
                run.approval_state = Some("PENDING".to_string());
                run.approval_id = pending.map(|a| a.approval_id.clone());
                routine.state = RoutineState::AwaitingApproval;
                self.store.update_run(run)?;
                self.store.update_routine(routine)?;
                let _ = self.store.append_event(
                    &run.run_id,
                    &routine.routine_id,
                    "ApprovalRequested",
                    &routine.user_id,
                    &run.correlation_id,
                    &json!({
                        "workflow_id": detail.workflow.workflow_id,
                        "approval_id": run.approval_id,
                        "tool_name": pending.map(|p| &p.tool_name),
                    }),
                );
                let _ = self.emit_respecting_quiet_hours(
                    Some(&routine.routine_id),
                    Some(&run.run_id),
                    "approval_required",
                    &format!("Approval Required: {}", routine.name),
                    &format!(
                        "Routine '{}' ({}) requires explicit approval for protected action '{}'.",
                        routine.name,
                        run.trigger_source,
                        pending.map(|p| p.tool_name.as_str()).unwrap_or("step")
                    ),
                    "warning",
                );
            }
            WorkflowState::RecoveryRequired => {
                run.state = RoutineRunState::RecoveryRequired;
                run.failure_info = detail.workflow.error_message.clone();
                routine.state = RoutineState::RecoveryRequired;
                self.store.update_run(run)?;
                self.store.update_routine(routine)?;
                let _ = self.store.append_event(
                    &run.run_id,
                    &routine.routine_id,
                    "RunRecovered",
                    "system:recovery",
                    &run.correlation_id,
                    &json!({ "status": "RecoveryRequired" }),
                );
            }
            _ => {
                let err_msg = detail.workflow.error_message.clone().unwrap_or_else(|| {
                    format!("Workflow ended in state {:?}", detail.workflow.state)
                });
                return self.finalize_run_failure(routine, run, &err_msg);
            }
        }
        Ok(run.clone())
    }

    // Mark run Failed, increment consecutive_failures, and auto-pause the routine if threshold is reached.
    fn finalize_run_failure(
        &self,
        routine: &mut BackgroundRoutineRecord,
        run: &mut RoutineRunRecord,
        reason: &str,
    ) -> Result<RoutineRunRecord, AutomationError> {
        let now = self.clock.now_utc();
        run.state = RoutineRunState::Failed;
        run.completed_at = Some(now.to_rfc3339());
        run.failure_info = Some(reason.to_string());
        run.updated_at = now.to_rfc3339();
        self.store.update_run(run)?;

        routine.consecutive_failures = routine.consecutive_failures.saturating_add(1);
        routine.updated_at = now.to_rfc3339();
        if routine.consecutive_failures >= routine.limits.auto_pause_after_failures.max(1) {
            routine.state = RoutineState::Paused;
            routine.enabled = false;
        } else {
            routine.state = if routine.enabled {
                RoutineState::WaitingForTrigger
            } else {
                RoutineState::Disabled
            };
        }
        self.store.update_routine(routine)?;
        let _ = self.store.append_event(
            &run.run_id,
            &routine.routine_id,
            "RunFailed",
            &routine.user_id,
            &run.correlation_id,
            &json!({ "error": reason }),
        );
        let _ = self.emit_respecting_quiet_hours(
            Some(&routine.routine_id),
            Some(&run.run_id),
            "routine_failed",
            &format!("Routine Failed: {}", routine.name),
            reason,
            "error",
        );
        self.events.publish(
            EventType::RoutineRunFailed,
            "automation",
            BTreeMap::from([
                ("routine_id".to_string(), json!(routine.routine_id)),
                ("run_id".to_string(), json!(run.run_id)),
                ("recursion_depth".to_string(), json!(run.recursion_depth)),
            ]),
            None,
            Some(run.correlation_id.clone()),
        );
        Ok(run.clone())
    }

    fn create_skipped_run(
        &self,
        routine: &BackgroundRoutineRecord,
        trigger_event_id: &str,
        trigger_source: &str,
        idempotency_key: &str,
        scheduled_ts: Option<String>,
        reason: &str,
    ) -> Result<RoutineRunRecord, AutomationError> {
        let now = self.clock.now_utc();
        let run = RoutineRunRecord {
            run_id: format!("rrun_{}", Uuid::new_v4().simple()),
            routine_id: routine.routine_id.clone(),
            routine_version: routine.version,
            trigger_event_id: trigger_event_id.to_string(),
            trigger_source: trigger_source.to_string(),
            idempotency_key: idempotency_key.to_string(),
            trigger_timestamp: now.to_rfc3339(),
            scheduled_timestamp: scheduled_ts,
            started_at: None,
            completed_at: Some(now.to_rfc3339()),
            workflow_id: None,
            state: RoutineRunState::Skipped,
            result_summary: Some(reason.to_string()),
            approval_state: None,
            approval_id: None,
            failure_info: None,
            retry_count: 0,
            recursion_depth: 0,
            resource_usage_json: json!({}),
            correlation_id: format!("corr_skip_{}", Uuid::new_v4().simple()),
            created_at: now.to_rfc3339(),
            updated_at: now.to_rfc3339(),
        };
        self.store.insert_run(&run)?;
        let _ = self.store.append_event(
            &run.run_id,
            &routine.routine_id,
            "RunSkipped",
            "system:scheduler",
            &run.correlation_id,
            &json!({ "reason": reason }),
        );
        Ok(run)
    }

    /// Approve a pending protected step inside a routine run (rejecting version-drifted routines) and optionally resume.
    pub async fn approve_run(
        self: &Arc<Self>,
        routine_id: &str,
        run_id: &str,
        approval_id: &str,
        actor: &str,
        auto_resume: bool,
    ) -> Result<RoutineRunRecord, AutomationError> {
        let mut routine = self.store.get_routine(routine_id)?;
        let mut run = self.store.get_run(run_id)?;
        if run.routine_id != routine_id {
            return Err(AutomationError::PolicyDenied(format!(
                "Run '{run_id}' does not belong to routine '{routine_id}'."
            )));
        }
        if run.routine_version != routine.version {
            return Err(AutomationError::PolicyDenied(format!(
                "Routine '{}' was modified (v{} -> v{}); approval cannot be reused across changed routine plans.",
                routine.name, run.routine_version, routine.version
            )));
        }
        let wf_id = run.workflow_id.clone().ok_or_else(|| {
            AutomationError::Validation(format!("Run '{run_id}' has no associated workflow_id."))
        })?;

        self.workflow
            .approve_step(&wf_id, approval_id, actor, None)
            .map_err(|e| AutomationError::PolicyDenied(e.to_string()))?;

        run.approval_state = Some("APPROVED".to_string());
        run.updated_at = now_utc_rfc3339();
        let _ = self.store.update_run(&run);
        let _ = self.store.append_event(
            &run.run_id,
            &routine.routine_id,
            "ApprovalGranted",
            actor,
            &run.correlation_id,
            &json!({ "approval_id": approval_id, "workflow_id": wf_id }),
        );

        let detail = if auto_resume {
            self.workflow
                .resume_workflow(&wf_id, actor, true)
                .await
                .map_err(|e| AutomationError::Validation(e.to_string()))?
        } else {
            self.workflow
                .get_workflow(&wf_id)
                .map_err(|e| AutomationError::Validation(e.to_string()))?
        };
        self.sync_run_with_workflow_detail(&mut routine, &mut run, &detail)
    }

    /// Reject a pending protected step approval and synchronize the failed workflow state onto the routine run.
    pub fn reject_run(
        &self,
        routine_id: &str,
        run_id: &str,
        approval_id: &str,
        actor: &str,
        reason: Option<&str>,
    ) -> Result<RoutineRunRecord, AutomationError> {
        let mut routine = self.store.get_routine(routine_id)?;
        let mut run = self.store.get_run(run_id)?;
        if run.routine_id != routine_id {
            return Err(AutomationError::PolicyDenied(format!(
                "Run '{run_id}' does not belong to routine '{routine_id}'."
            )));
        }
        let wf_id = run.workflow_id.clone().ok_or_else(|| {
            AutomationError::Validation(format!("Run '{run_id}' has no workflow_id."))
        })?;

        let detail = self
            .workflow
            .reject_step(&wf_id, approval_id, actor, reason)
            .map_err(|e| AutomationError::PolicyDenied(e.to_string()))?;

        run.approval_state = Some("DENIED".to_string());
        let _ = self.store.append_event(
            &run.run_id,
            &routine.routine_id,
            "ApprovalRejected",
            actor,
            &run.correlation_id,
            &json!({ "approval_id": approval_id, "reason": reason }),
        );
        self.sync_run_with_workflow_detail(&mut routine, &mut run, &detail)
    }

    pub fn submit_raw_fs_event(
        &self,
        routine_id: &str,
        kind: FsEventKind,
        candidate_path: &Path,
    ) -> Result<Option<crate::triggers::NormalizedFsEvent>, AutomationError> {
        let routine = self.store.get_routine(routine_id)?;
        let TriggerDefinition::Filesystem {
            root_dir,
            events,
            extension_filters,
            filename_contains,
            debounce_ms,
            max_file_size_bytes,
        } = &routine.trigger
        else {
            return Err(AutomationError::Validation(format!(
                "Routine '{routine_id}' is not a Filesystem routine."
            )));
        };

        self.fs_tracker.record_raw_event(
            routine_id,
            Path::new(root_dir),
            kind,
            candidate_path,
            events,
            extension_filters,
            filename_contains.as_deref(),
            *max_file_size_bytes,
            *debounce_ms,
            self.clock.now_utc(),
        )
    }

    pub async fn dispatch_fs_event_if_ready(
        self: &Arc<Self>,
        routine_id: &str,
        ev: crate::triggers::NormalizedFsEvent,
        wait: bool,
    ) -> Result<RoutineRunRecord, AutomationError> {
        let routine = self.store.get_routine(routine_id)?;
        let idem = format!("{}:{}:{}", routine.routine_id, routine.version, ev.event_id);
        self.dispatch_trigger(
            routine_id,
            &ev.event_id,
            "filesystem",
            &idem,
            None,
            json!({
                "kind": ev.kind,
                "canonical_path": ev.canonical_path.to_string_lossy().to_string(),
                "file_size_bytes": ev.file_size_bytes,
            }),
            0,
            false,
            wait,
        )
        .await
    }

    /// Re-scan a monitored directory after an OS watcher overflow and dispatch newly discovered changes.
    pub async fn simulate_watcher_overflow_and_rescan(
        self: &Arc<Self>,
        routine_id: &str,
        wait: bool,
    ) -> Result<usize, AutomationError> {
        let routine = self.store.get_routine(routine_id)?;
        let TriggerDefinition::Filesystem {
            root_dir,
            extension_filters,
            filename_contains,
            max_file_size_bytes,
            ..
        } = &routine.trigger
        else {
            return Ok(0);
        };
        let discovered = self.fs_tracker.rescan_directory(
            routine_id,
            Path::new(root_dir),
            extension_filters,
            filename_contains.as_deref(),
            *max_file_size_bytes,
            self.clock.now_utc(),
        )?;
        let _ = self.store.upsert_source_health(&EventSourceHealth {
            source_id: format!("fs_{routine_id}"),
            routine_id: Some(routine_id.to_string()),
            source_kind: "filesystem".to_string(),
            healthy: true,
            status: "OverflowRecovered".to_string(),
            detail: format!(
                "Detected watcher overflow; safely rescanned {} item(s).",
                discovered.len()
            ),
            updated_at: now_utc_rfc3339(),
        });
        let mut count = 0usize;
        for ev in discovered {
            if self
                .dispatch_fs_event_if_ready(routine_id, ev, wait)
                .await
                .is_ok()
            {
                count += 1;
            }
        }
        Ok(count)
    }

    /// Evaluate an incoming `EventBus` event against all enabled `InternalEvent` routines.
    pub async fn process_internal_event(
        self: &Arc<Self>,
        ev: &SonEvent,
        wait: bool,
    ) -> Result<usize, AutomationError> {
        if self.store.is_global_paused()? {
            return Ok(0);
        }
        let routines = self.store.list_routines()?;
        let mut fired = 0usize;
        for r in routines {
            if !r.enabled || r.state == RoutineState::Paused || r.state == RoutineState::Disabled {
                continue;
            }
            if let Some((kind, next_depth, payload)) =
                internal_event_matches_routine(&r.routine_id, &r.trigger, ev)
            {
                let ev_id = format!("int_{}_{}_{}", kind as u8, ev.timestamp, fired);
                let idem = format!("{}:{}:{ev_id}", r.routine_id, r.version);
                if self
                    .dispatch_trigger(
                        &r.routine_id,
                        &ev_id,
                        "internal_event",
                        &idem,
                        None,
                        payload,
                        next_depth,
                        false,
                        wait,
                    )
                    .await
                    .is_ok()
                {
                    fired += 1;
                }
            }
        }
        Ok(fired)
    }

    /// Startup recovery: load routines safely, reconcile missed schedules, restore queue,
    /// and mark interrupted unknown-side-effect runs `RecoveryRequired`.
    pub async fn recover_on_startup(
        self: &Arc<Self>,
    ) -> Result<AutomationRecoveryReport, AutomationError> {
        let t0 = Instant::now();
        let (routines, corrupted) = self.store.list_routines_safe()?;
        let mut report = AutomationRecoveryReport {
            loaded_routines: routines.len(),
            corrupted_routines: corrupted,
            ..Default::default()
        };

        // 1. Reconcile interrupted Running/Queued runs before starting new triggers!
        for mut run in self.store.list_active_runs()? {
            if let Some(wf_id) = &run.workflow_id {
                if let Ok(wf_detail) = self.workflow.get_workflow(wf_id) {
                    if wf_detail.workflow.state == WorkflowState::Completed {
                        if let Ok(mut rtn) = self.store.get_routine(&run.routine_id) {
                            let _ =
                                self.sync_run_with_workflow_detail(&mut rtn, &mut run, &wf_detail);
                            report.completed_reconciled += 1;
                            continue;
                        }
                    }
                }
            }
            if let Ok(mut rtn) = self.store.get_routine(&run.routine_id) {
                if !rtn.idempotent_safe {
                    run.state = RoutineRunState::RecoveryRequired;
                    run.failure_info = Some("Backend restarted while non-idempotent routine run was in-flight; manual recovery check required.".to_string());
                    run.updated_at = now_utc_rfc3339();
                    let _ = self.store.update_run(&run);
                    rtn.state = RoutineState::RecoveryRequired;
                    rtn.updated_at = now_utc_rfc3339();
                    let _ = self.store.update_routine(&rtn);
                    let _ = self.store.append_event(
                        &run.run_id,
                        &rtn.routine_id,
                        "RunRecovered",
                        "system:recovery",
                        &run.correlation_id,
                        &json!({ "marked": "RecoveryRequired" }),
                    );
                    let _ = self.emit_respecting_quiet_hours(
                        Some(&rtn.routine_id),
                        Some(&run.run_id),
                        "recovery_required",
                        &format!("Recovery Required: {}", rtn.name),
                        "Backend restarted during an interrupted run; check history before resuming.",
                        "warning",
                    );
                    report.interrupted_marked_recovery += 1;
                }
            }
        }

        // 2. Restore queued triggers safely
        let queued = self.store.list_queued_triggers()?;
        report.queued_restored = queued.len();

        // 3. Reconcile scheduled routines with `after_restart = true`
        let global_paused = self.store.is_global_paused()?;
        let now = self.clock.now_utc();
        for mut rtn in routines {
            if !rtn.enabled
                || rtn.state == RoutineState::Paused
                || rtn.state == RoutineState::RecoveryRequired
            {
                continue;
            }
            let rec = reconcile_schedule_due(&rtn, now, true)?;
            report.skipped_missed_runs += rec.skipped_missed_count;
            rtn.next_run_at = rec.next_run_at_utc.map(|d| d.to_rfc3339());
            if let Some(note) = rec.dst_note {
                rtn.dst_behavior_note = note;
            }
            if let TriggerDefinition::OneTime { executed, .. } = &mut rtn.trigger {
                if !rec.due_timestamps_utc.is_empty() || rec.skipped_missed_count > 0 {
                    *executed = true;
                }
            }
            rtn.updated_at = now.to_rfc3339();
            let _ = self.store.update_routine(&rtn);

            if !global_paused {
                for occ in rec.due_timestamps_utc {
                    let occ_s = occ.to_rfc3339();
                    let idem = format!("{}:{}:sched:{occ_s}", rtn.routine_id, rtn.version);
                    if self
                        .dispatch_trigger(
                            &rtn.routine_id,
                            &format!("sched_{occ_s}"),
                            "scheduler_recovery",
                            &idem,
                            Some(occ_s),
                            json!({ "recovered_missed_run": true }),
                            0,
                            false,
                            true,
                        )
                        .await
                        .is_ok()
                    {
                        report.reconciled_schedules += 1;
                    }
                }
            }
        }

        self.startup_recovery_done.store(true, Ordering::Release);
        let dur_ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.metrics.record("scheduler.startup_ms", dur_ms);
        Ok(report)
    }

    /// Deterministic single evaluation pass across scheduled triggers, debounced filesystem events,
    /// process triggers, condition rules, and queued overlap runs.
    pub async fn tick_once(self: &Arc<Self>, wait: bool) -> Result<usize, AutomationError> {
        if self.store.is_global_paused()? {
            return Ok(0);
        }
        let now = self.clock.now_utc();
        let mut fired = 0usize;

        // 1. Drain queued triggers when routines have no active overlapping run
        for q in self.store.list_queued_triggers()? {
            let active = self
                .store
                .list_active_runs()?
                .into_iter()
                .any(|r| r.routine_id == q.routine_id && r.state == RoutineRunState::Running);
            if active {
                continue;
            }
            self.store.pop_queued_trigger(&q.queue_id)?;
            if self
                .dispatch_trigger_inner(
                    &q.routine_id,
                    &q.trigger_event_id,
                    &q.trigger_source,
                    &q.idempotency_key,
                    Some(q.scheduled_for_utc),
                    q.payload_json,
                    q.recursion_depth,
                    false,
                    wait,
                    true,
                )
                .await
                .is_ok()
            {
                fired += 1;
            }
        }

        let routines = self.store.list_routines()?;
        for mut rtn in routines {
            if !rtn.enabled
                || matches!(
                    rtn.state,
                    RoutineState::Paused | RoutineState::Disabled | RoutineState::RecoveryRequired
                )
            {
                continue;
            }
            match &rtn.trigger {
                TriggerDefinition::OneTime { .. }
                | TriggerDefinition::Interval { .. }
                | TriggerDefinition::Calendar { .. } => {
                    let rec = reconcile_schedule_due(&rtn, now, false)?;
                    let next_s = rec.next_run_at_utc.map(|d| d.to_rfc3339());
                    let due_empty = rec.due_timestamps_utc.is_empty();
                    if next_s != rtn.next_run_at
                        || rec.dst_note.is_some()
                        || !due_empty
                        || rec.skipped_missed_count > 0
                    {
                        rtn.next_run_at = next_s;
                        if let Some(note) = rec.dst_note {
                            rtn.dst_behavior_note = note;
                        }
                        if let TriggerDefinition::OneTime { executed, .. } = &mut rtn.trigger {
                            if !due_empty || rec.skipped_missed_count > 0 {
                                *executed = true;
                            }
                        }
                        rtn.updated_at = now.to_rfc3339();
                        let _ = self.store.update_routine(&rtn);
                    }
                    for occ in rec.due_timestamps_utc {
                        let occ_s = occ.to_rfc3339();
                        let accuracy_ms = (now - occ).num_milliseconds().max(0) as f64;
                        self.metrics
                            .record("scheduler.accuracy_delay_ms", accuracy_ms);
                        let idem = format!("{}:{}:sched:{occ_s}", rtn.routine_id, rtn.version);
                        if self
                            .dispatch_trigger(
                                &rtn.routine_id,
                                &format!("sched_{occ_s}"),
                                "scheduler",
                                &idem,
                                Some(occ_s),
                                json!({ "scheduled_utc": occ.to_rfc3339() }),
                                0,
                                false,
                                wait,
                            )
                            .await
                            .is_ok()
                        {
                            fired += 1;
                        }
                    }
                }
                TriggerDefinition::Filesystem { debounce_ms, .. } => {
                    let ready = self
                        .fs_tracker
                        .drain_debounced(&rtn.routine_id, *debounce_ms, now);
                    for ev in ready {
                        if self
                            .dispatch_fs_event_if_ready(&rtn.routine_id, ev, wait)
                            .await
                            .is_ok()
                        {
                            fired += 1;
                        }
                    }
                }
                TriggerDefinition::Process { .. } => {
                    let evs = self.proc_monitor.evaluate_routine(
                        &rtn.routine_id,
                        &rtn.trigger,
                        self.process_probe.as_ref(),
                    )?;
                    for pev in evs {
                        let idem = format!("{}:{}:{}", rtn.routine_id, rtn.version, pev.event_id);
                        if self
                            .dispatch_trigger(
                                &rtn.routine_id,
                                &pev.event_id,
                                "process_monitor",
                                &idem,
                                None,
                                json!({
                                    "process_name": pev.process_name,
                                    "kind": pev.kind,
                                    "pid": pev.pid,
                                }),
                                0,
                                false,
                                wait,
                            )
                            .await
                            .is_ok()
                        {
                            fired += 1;
                        }
                    }
                }
                TriggerDefinition::Condition { rule, config } => {
                    let crashed = self.crashed_browser_sessions.load(Ordering::Relaxed);
                    let failed_wf_count = match rule {
                        crate::ConditionRule::WorkflowFailedRecently {
                            objective_contains,
                            window_seconds,
                        } => self
                            .workflow
                            .store()
                            .count_recent_failed_workflows(
                                *window_seconds,
                                objective_contains.as_deref(),
                            )
                            .ok(),
                        _ => None,
                    };
                    let snap = self.health.snapshot();
                    let unavailable_services: Vec<String> = snap
                        .components
                        .values()
                        .filter(|c| !c.readiness || !c.liveness)
                        .map(|c| c.component_id.clone())
                        .collect();
                    let t_cond = Instant::now();
                    if let Some(outcome) = self.condition_monitor.evaluate_routine_condition(
                        &rtn.routine_id,
                        rule,
                        config,
                        now,
                        self.process_probe.as_ref(),
                        &self.store,
                        failed_wf_count,
                        crashed,
                        &unavailable_services,
                        None,
                    )? {
                        self.metrics.record(
                            "automation.condition_eval_ms",
                            t_cond.elapsed().as_secs_f64() * 1000.0,
                        );
                        let _ = self.store.upsert_source_health(&EventSourceHealth {
                            source_id: format!("cond_{}", rtn.routine_id),
                            routine_id: Some(rtn.routine_id.clone()),
                            source_kind: "condition_monitor".to_string(),
                            healthy: outcome.healthy,
                            status: if outcome.healthy {
                                "Healthy"
                            } else {
                                "Degraded"
                            }
                            .to_string(),
                            detail: outcome.detail.clone(),
                            updated_at: now_utc_rfc3339(),
                        });
                        if outcome.triggered {
                            let idem =
                                format!("{}:{}:{}", rtn.routine_id, rtn.version, outcome.event_id);
                            if self
                                .dispatch_trigger(
                                    &rtn.routine_id,
                                    &outcome.event_id,
                                    "condition_monitor",
                                    &idem,
                                    None,
                                    json!({ "detail": outcome.detail, "snapshot": outcome.snapshot }),
                                    0,
                                    false,
                                    wait,
                                )
                                .await
                                .is_ok()
                            {
                                fired += 1;
                            }
                        }
                    }
                }
                TriggerDefinition::Manual | TriggerDefinition::InternalEvent { .. } => {}
            }
        }

        Ok(fired)
    }

    /// Background OS runtime loop: runs live `notify` directory watchers (only reconciled when
    /// routines mutate), `EventBus` subscriber, and adaptive schedule/process/condition ticks
    /// governed by `AdaptiveResourceGovernor` to keep idle CPU & SQLite churn near zero.
    pub async fn run_background_loop(self: Arc<Self>, cancel: CancellationToken) {
        let (fs_tx, mut fs_rx) =
            tokio::sync::mpsc::channel::<(String, Result<notify::Event, notify::Error>)>(256);
        let mut active_watchers: HashMap<String, (PathBuf, RecommendedWatcher)> = HashMap::new();
        let mut bus_rx = self.events.subscribe();
        let wakeup = self.store.wakeup_handle();
        let mut last_reconciled_seq = u64::MAX;

        loop {
            let cur_seq = self.store.mutation_seq();
            if cur_seq != last_reconciled_seq {
                last_reconciled_seq = cur_seq;
                if let Ok(routines) = self.store.list_routines() {
                    let mut desired_fs: HashMap<String, PathBuf> = HashMap::new();
                    for r in &routines {
                        if r.enabled
                            && !matches!(r.state, RoutineState::Paused | RoutineState::Disabled)
                        {
                            if let TriggerDefinition::Filesystem { root_dir, .. } = &r.trigger {
                                desired_fs.insert(r.routine_id.clone(), PathBuf::from(root_dir));
                            }
                        }
                    }
                    active_watchers.retain(|id, (p, _)| desired_fs.get(id) == Some(p));
                    for (id, root_path) in desired_fs {
                        if active_watchers.contains_key(&id) {
                            continue;
                        }
                        let tx_clone = fs_tx.clone();
                        let rid_clone = id.clone();
                        let watcher_res = RecommendedWatcher::new(
                            move |res| {
                                let _ = tx_clone.try_send((rid_clone.clone(), res));
                            },
                            NotifyConfig::default(),
                        );
                        match watcher_res {
                            Ok(mut w) => match w.watch(&root_path, RecursiveMode::NonRecursive) {
                                Ok(()) => {
                                    active_watchers.insert(id.clone(), (root_path.clone(), w));
                                    let _ = self.store.upsert_source_health(&EventSourceHealth {
                                        source_id: format!("fs_{id}"),
                                        routine_id: Some(id),
                                        source_kind: "filesystem".to_string(),
                                        healthy: true,
                                        status: "Watching".to_string(),
                                        detail: format!(
                                            "OS watcher active on '{}'",
                                            root_path.display()
                                        ),
                                        updated_at: now_utc_rfc3339(),
                                    });
                                }
                                Err(e) => {
                                    let _ = self.store.upsert_source_health(&EventSourceHealth {
                                        source_id: format!("fs_{id}"),
                                        routine_id: Some(id.clone()),
                                        source_kind: "filesystem".to_string(),
                                        healthy: false,
                                        status: "WatchError".to_string(),
                                        detail: e.to_string(),
                                        updated_at: now_utc_rfc3339(),
                                    });
                                }
                            },
                            Err(e) => {
                                let _ = self.store.upsert_source_health(&EventSourceHealth {
                                    source_id: format!("fs_{id}"),
                                    routine_id: Some(id),
                                    source_kind: "filesystem".to_string(),
                                    healthy: false,
                                    status: "WatchInitError".to_string(),
                                    detail: e.to_string(),
                                    updated_at: now_utc_rfc3339(),
                                });
                            }
                        }
                    }
                }
            }

            let sleep_dur = self.compute_adaptive_idle_delay();

            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = wakeup.notified() => {}
                Some((rid, res)) = fs_rx.recv() => {
                    match res {
                        Ok(ev) => {
                            if ev.need_rescan() {
                                let _ = self.simulate_watcher_overflow_and_rescan(&rid, false).await;
                            } else if let Some(kind) = map_notify_kind(&ev.kind) {
                                for p in ev.paths {
                                    if let Ok(Some(ready)) = self.submit_raw_fs_event(&rid, kind, &p) {
                                        let _ = self.dispatch_fs_event_if_ready(&rid, ready, false).await;
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            let _ = self.store.upsert_source_health(&EventSourceHealth {
                                source_id: format!("fs_{rid}"),
                                routine_id: Some(rid),
                                source_kind: "filesystem".to_string(),
                                healthy: false,
                                status: "Error".to_string(),
                                detail: e.to_string(),
                                updated_at: now_utc_rfc3339(),
                            });
                        }
                    }
                }
                Ok(son_ev) = bus_rx.recv() => {
                    let _ = self.process_internal_event(&son_ev, false).await;
                }
                _ = tokio::time::sleep(sleep_dur) => {
                    self.bg_tick_count.fetch_add(1, Ordering::Relaxed);
                    let _ = self.tick_once(false).await;
                }
            }
        }
    }

    // Compute next sleep duration from governor limits, queued runs, fast-poll triggers, or earliest due schedule.
    fn compute_adaptive_idle_delay(&self) -> Duration {
        let (max_poll_ms, battery_saver) = match self.governor.lock().as_ref() {
            Some(gov) => {
                let lim = gov.evaluate_current();
                (
                    lim.background_polling_interval_ms.clamp(1_000, 60_000),
                    lim.effective_mode == RuntimeMode::BatterySaver,
                )
            }
            None => (10_000, false),
        };

        if self.store.is_global_paused().unwrap_or(false) {
            return Duration::from_millis(max_poll_ms.max(15_000));
        }

        if let Ok(queued) = self.store.list_queued_triggers() {
            if !queued.is_empty() {
                return Duration::from_millis(500);
            }
        }

        let routines = match self.store.list_routines() {
            Ok(r) => r,
            Err(_) => return Duration::from_millis(max_poll_ms),
        };

        let mut any_needs_fast_poll = false;
        let mut earliest_ms: Option<u64> = None;
        let now = self.clock.now_utc();

        for r in routines {
            if !r.enabled
                || matches!(
                    r.state,
                    RoutineState::Paused | RoutineState::Disabled | RoutineState::RecoveryRequired
                )
            {
                continue;
            }
            match &r.trigger {
                TriggerDefinition::Process { .. }
                | TriggerDefinition::Condition { .. }
                | TriggerDefinition::Filesystem { .. } => {
                    any_needs_fast_poll = true;
                }
                TriggerDefinition::OneTime { .. }
                | TriggerDefinition::Interval { .. }
                | TriggerDefinition::Calendar { .. } => {
                    if let Some(ref next_s) = r.next_run_at {
                        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(next_s) {
                            let ms =
                                (dt.with_timezone(&Utc) - now).num_milliseconds().max(250) as u64;
                            earliest_ms = Some(earliest_ms.map_or(ms, |cur| cur.min(ms)));
                        }
                    }
                }
                TriggerDefinition::Manual | TriggerDefinition::InternalEvent { .. } => {}
            }
        }

        if any_needs_fast_poll {
            return Duration::from_millis(if battery_saver { 2_000 } else { 750 });
        }

        match earliest_ms {
            Some(due_in_ms) => Duration::from_millis(due_in_ms.clamp(500, max_poll_ms)),
            // Zero active periodic/process routines: sleep quietly until awakened by mutation/event.
            None => Duration::from_millis(max_poll_ms.max(15_000)),
        }
    }

    // Sliding 1-hour window cap on dynamic LLM planning calls across background routines.
    fn try_record_model_call(&self, per_routine_cap: u32) -> bool {
        let now = self.clock.now_utc();
        let cutoff = now - ChronoDuration::hours(1);
        let mut guard = self.model_call_timestamps.lock();
        guard.retain(|ts| *ts >= cutoff);
        let cap = (self.config.max_model_calls_per_hour_global as usize)
            .min(per_routine_cap.max(1) as usize);
        if guard.len() >= cap {
            return false;
        }
        guard.push(now);
        true
    }

    // Filter notifications by user category preferences, quiet hours, and lock-screen privacy redaction.
    fn emit_respecting_quiet_hours(
        &self,
        routine_id: Option<&str>,
        run_id: Option<&str>,
        category: &str,
        title: &str,
        message: &str,
        severity: &str,
    ) -> Result<(), AutomationError> {
        let prefs = self.store.get_notification_preferences()?;
        let suppress_by_type = match category {
            "approval_required" => !prefs.notify_approvals,
            "routine_failed" => !prefs.notify_failures,
            "routine_completed" => !prefs.notify_completions,
            _ => false,
        };
        if suppress_by_type {
            return Ok(());
        }
        if prefs.quiet_hours_enabled && category != "approval_required" {
            let local_hour = chrono::Local::now().hour() as u8;
            let in_quiet = if prefs.quiet_start_hour <= prefs.quiet_end_hour {
                local_hour >= prefs.quiet_start_hour && local_hour < prefs.quiet_end_hour
            } else {
                local_hour >= prefs.quiet_start_hour || local_hour < prefs.quiet_end_hour
            };
            if in_quiet {
                return Ok(());
            }
        }
        let body = if prefs.hide_sensitive_content_on_lock_screen && category == "approval_required"
        {
            "Protected routine action awaiting your review inside SON Desktop."
        } else {
            message
        };
        self.store
            .add_notification(routine_id, run_id, category, title, body, severity)?;
        Ok(())
    }

    pub fn get_status(&self) -> Result<AutomationEngineStatus, AutomationError> {
        let routines = self.store.list_routines()?;
        let active_runs = self.store.list_active_runs()?;
        let queued = self.store.list_queued_triggers()?;
        let recent_runs = self.store.list_recent_runs(50)?;
        let global_paused = self.store.is_global_paused()?;
        let source_health = self.store.list_source_health()?;

        let waiting_approvals = active_runs
            .iter()
            .filter(|r| r.state == RoutineRunState::AwaitingApproval)
            .count();
        let failed_runs = recent_runs
            .iter()
            .filter(|r| r.state == RoutineRunState::Failed)
            .count();
        let recovery_required_count = routines
            .iter()
            .filter(|r| r.state == RoutineState::RecoveryRequired)
            .count();
        let last_ok = recent_runs
            .iter()
            .find(|r| r.state == RoutineRunState::Completed)
            .and_then(|r| r.completed_at.clone());

        Ok(AutomationEngineStatus {
            scheduler_state: if global_paused {
                "Paused".to_string()
            } else {
                "Active".to_string()
            },
            global_paused,
            total_routines: routines.len(),
            enabled_routines: routines.iter().filter(|r| r.enabled).count(),
            disabled_routines: routines.iter().filter(|r| !r.enabled).count(),
            active_runs: active_runs.len(),
            waiting_approvals,
            failed_runs,
            queued_triggers: queued.len(),
            dropped_or_coalesced_events: self.dropped_or_coalesced.load(Ordering::Relaxed),
            dedup_suppressed_count: self.dedup_suppressed.load(Ordering::Relaxed),
            recovery_required_count,
            last_successful_execution: last_ok,
            host_timezone: crate::scheduler::host_iana_timezone(),
            startup_recovery_done: self.startup_recovery_done.load(Ordering::Relaxed),
            source_health,
        })
    }

    pub fn list_routines(&self) -> Result<Vec<BackgroundRoutineRecord>, AutomationError> {
        self.store.list_routines()
    }

    pub fn get_routine_detail(&self, routine_id: &str) -> Result<RoutineDetail, AutomationError> {
        let routine = self.store.get_routine(routine_id)?;
        let recent_runs = self.store.list_runs_for_routine(routine_id, 25)?;
        let source_health = self
            .store
            .list_source_health()?
            .into_iter()
            .filter(|h| h.routine_id.as_deref() == Some(routine_id))
            .collect();
        let next_run_at = routine.next_run_at.clone();
        Ok(RoutineDetail {
            routine,
            recent_runs,
            next_run_at,
            source_health,
        })
    }

    pub fn get_notification_preferences(&self) -> Result<NotificationPreferences, AutomationError> {
        self.store.get_notification_preferences()
    }

    pub fn set_notification_preferences(
        &self,
        prefs: &NotificationPreferences,
    ) -> Result<(), AutomationError> {
        self.store.set_notification_preferences(prefs)
    }

    pub fn list_notifications(
        &self,
        limit: usize,
    ) -> Result<Vec<RoutineNotification>, AutomationError> {
        self.store.list_notifications(limit)
    }
}

fn map_notify_kind(k: &NotifyEventKind) -> Option<FsEventKind> {
    match k {
        NotifyEventKind::Create(_) => Some(FsEventKind::Created),
        NotifyEventKind::Modify(ModifyKind::Name(_)) => Some(FsEventKind::Renamed),
        NotifyEventKind::Modify(_) => Some(FsEventKind::Modified),
        NotifyEventKind::Remove(_) => Some(FsEventKind::Removed),
        _ => None,
    }
}

fn substitute_literal_in_json(val: &mut Value, token: &str, replacement: &str) {
    match val {
        Value::Object(map) => {
            for (_k, v) in map.iter_mut() {
                substitute_literal_in_json(v, token, replacement);
            }
        }
        Value::Array(arr) => {
            for item in arr.iter_mut() {
                substitute_literal_in_json(item, token, replacement);
            }
        }
        Value::String(s) if s.contains(token) => {
            *s = s.replace(token, replacement);
        }
        _ => {}
    }
}

impl Clone for AutomationEngine {
    fn clone(&self) -> Self {
        Self {
            config: self.config.clone(),
            store: Arc::clone(&self.store),
            clock: Arc::clone(&self.clock),
            process_probe: Arc::clone(&self.process_probe),
            fs_tracker: Arc::clone(&self.fs_tracker),
            proc_monitor: Arc::clone(&self.proc_monitor),
            condition_monitor: Arc::clone(&self.condition_monitor),
            workflow: Arc::clone(&self.workflow),
            registry: self.registry.clone(),
            policy: Arc::clone(&self.policy),
            identity: Arc::clone(&self.identity),
            sessions: Arc::clone(&self.sessions),
            audit: Arc::clone(&self.audit),
            events: Arc::clone(&self.events),
            metrics: Arc::clone(&self.metrics),
            health: Arc::clone(&self.health),
            startup_recovery_done: AtomicBool::new(
                self.startup_recovery_done.load(Ordering::Relaxed),
            ),
            dropped_or_coalesced: AtomicU64::new(self.dropped_or_coalesced.load(Ordering::Relaxed)),
            dedup_suppressed: AtomicU64::new(self.dedup_suppressed.load(Ordering::Relaxed)),
            active_run_sem: Arc::clone(&self.active_run_sem),
            run_tokens: DashMap::new(),
            model_call_timestamps: Mutex::new(Vec::new()),
            crashed_browser_sessions: AtomicUsize::new(
                self.crashed_browser_sessions.load(Ordering::Relaxed),
            ),
            governor: Mutex::new(self.governor.lock().clone()),
            bg_tick_count: AtomicU64::new(self.bg_tick_count.load(Ordering::Relaxed)),
        }
    }
}

trait TimelikeHour {
    fn hour(&self) -> u32;
}

impl<Tz: chrono::TimeZone> TimelikeHour for chrono::DateTime<Tz> {
    fn hour(&self) -> u32 {
        chrono::Timelike::hour(self)
    }
}
