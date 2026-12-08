//! Structured startup readiness graph, bounded-restart task supervision, and graceful shutdown.
//!
//! Role in SON architecture:
//! - Owns shared runtime singletons (`EventBus`, `HealthMonitor`, `PerformanceMetrics`,
//!   `DiagnosticBuffer`, `CircuitBreakerRegistry`, `SupervisionRegistry`) and a Tokio
//!   `JoinSet` of managed background tasks cancelled via one root `CancellationToken`.
//! - Enforces prerequisite ordering across `StartupStage` milestones during boot.
//!
//! Crucial invariants:
//! - `spawn_supervised` never retries `Permanent` or user-intervention errors (`Configuration`,
//!   `Authentication`, `MissingDependency`); instead it marks the task `Disabled` and flags
//!   `manual_restart_required`.
//! - Transient faults use capped exponential backoff with deterministic jitter; exceeding
//!   `max_restarts` trips the component's circuit breaker open.
//! - `shutdown` cancels all child tokens and aborts stragglers if `grace_period` expires.

use crate::circuit_breaker::CircuitBreakerRegistry;
use crate::event_bus::{EventBus, EventType};
use crate::health::{ComponentHealthState, HealthMonitor, ServiceStatus};
use crate::lease_store::{RuntimeLeaseRecord, RuntimeLeaseStore, TaskHeartbeatRecord};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use son_config::SonConfig;
use son_telemetry::{
    scrub_sensitive_text, DiagnosticBuffer, DiagnosticCategory, DiagnosticSeverity,
    OperationErrorClass, PerformanceMetrics,
};
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use thiserror::Error;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

/// Runtime lifecycle and supervision errors.
#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error("Configuration failure: {0}")]
    Config(#[from] son_config::ConfigError),

    #[error("Telemetry failure: {0}")]
    Telemetry(#[from] son_telemetry::TelemetryError),

    #[error("Startup dependency '{missing}' incomplete before stage '{stage}'")]
    DependencyViolation { stage: String, missing: String },

    #[error("Shutdown timed out while waiting for managed background tasks")]
    ShutdownTimeout,

    #[error("Runtime storage failure: {0}")]
    Storage(String),
}

/// Explicit UI vs. background daemon lifecycle posture for desktop & tray transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UiLifecyclePosture {
    #[default]
    DesktopUiActive,
    UiClosedTrayResidentBackgroundActive,
    BackgroundRuntimePaused,
    FullShutdownRequested,
}

impl UiLifecyclePosture {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DesktopUiActive => "desktop_ui_active",
            Self::UiClosedTrayResidentBackgroundActive => "ui_closed_tray_resident_background_active",
            Self::BackgroundRuntimePaused => "background_runtime_paused",
            Self::FullShutdownRequested => "full_shutdown_requested",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "desktop_ui_active" | "active" | "ui_open" => Some(Self::DesktopUiActive),
            "ui_closed_tray_resident_background_active" | "tray" | "ui_closed" | "background_active" => {
                Some(Self::UiClosedTrayResidentBackgroundActive)
            }
            "background_runtime_paused" | "paused" => Some(Self::BackgroundRuntimePaused),
            "full_shutdown_requested" | "shutdown" | "exit" => Some(Self::FullShutdownRequested),
            _ => None,
        }
    }
}

/// Consolidated runtime health, lease, heartbeat, and UI lifecycle snapshot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeLifecycleReport {
    pub boot_id: String,
    pub posture: UiLifecyclePosture,
    pub background_continuing_when_ui_closed: bool,
    pub active_leases: Vec<RuntimeLeaseRecord>,
    pub persisted_heartbeats: Vec<TaskHeartbeatRecord>,
    pub stale_recovered_tasks: Vec<TaskHeartbeatRecord>,
    pub supervised_tasks: Vec<SupervisedTaskRecord>,
    pub startup_stages: Vec<StartupStageStatus>,
}

/// Ordered boot readiness milestones checked via `required_prerequisite`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartupStage {
    CoreConfigLoaded = 1,
    SecurityInitialized = 2,
    StorageInitialized = 3,
    BackendServicesReady = 4,
    IpcReady = 5,
    WorkflowRecoveryComplete = 6,
    OptionalCapabilitiesAvailable = 7,
}

impl StartupStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CoreConfigLoaded => "core_config_loaded",
            Self::SecurityInitialized => "security_initialized",
            Self::StorageInitialized => "storage_initialized",
            Self::BackendServicesReady => "backend_services_ready",
            Self::IpcReady => "ipc_ready",
            Self::WorkflowRecoveryComplete => "workflow_recovery_complete",
            Self::OptionalCapabilitiesAvailable => "optional_capabilities_available",
        }
    }

    /// Returns the immediate prerequisite stage that must be completed before advancing to `self`.
    pub fn required_prerequisite(self) -> Option<Self> {
        match self {
            Self::CoreConfigLoaded => None,
            Self::SecurityInitialized => Some(Self::CoreConfigLoaded),
            Self::StorageInitialized => Some(Self::SecurityInitialized),
            Self::BackendServicesReady => Some(Self::StorageInitialized),
            Self::IpcReady => Some(Self::BackendServicesReady),
            Self::WorkflowRecoveryComplete => Some(Self::StorageInitialized),
            Self::OptionalCapabilitiesAvailable => Some(Self::BackendServicesReady),
        }
    }
}

/// Completion status of a single `StartupStage` in the boot graph.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StartupStageStatus {
    pub stage: StartupStage,
    pub completed: bool,
    pub completed_at_epoch: Option<f64>,
    pub details: String,
}

/// Lifecycle state machine for tasks managed by `RuntimeSupervisor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskLifecycleState {
    Created,
    Starting,
    Running,
    Degraded,
    Stopping,
    Stopped,
    Failed,
    Restarting,
    Disabled,
}

/// Bounded exponential-backoff retry configuration for supervised tasks.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TaskRetryPolicy {
    pub max_restarts: u32,
    pub base_backoff_ms: u64,
    pub max_backoff_ms: u64,
    pub jitter_ms: u64,
    pub shutdown_deadline_ms: u64,
}

impl Default for TaskRetryPolicy {
    fn default() -> Self {
        Self {
            max_restarts: 5,
            base_backoff_ms: 500,
            max_backoff_ms: 30_000,
            jitter_ms: 250,
            shutdown_deadline_ms: 3_000,
        }
    }
}

/// Observable status record for a registered background task.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SupervisedTaskRecord {
    pub task_id: String,
    pub task_type: String,
    pub dependencies: Vec<String>,
    pub state: TaskLifecycleState,
    pub started_at_epoch: Option<f64>,
    pub last_heartbeat_epoch: Option<f64>,
    pub last_success_epoch: Option<f64>,
    pub last_failure_epoch: Option<f64>,
    pub last_failure: Option<String>,
    pub failure_class: OperationErrorClass,
    pub restart_count: u32,
    pub next_retry_at_epoch: Option<f64>,
    pub manual_restart_required: bool,
    pub retry_policy: TaskRetryPolicy,
}

/// Audit record of one phase during the graceful shutdown sequence.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ShutdownStepRecord {
    pub step: String,
    pub timestamp_epoch: f64,
    pub duration_ms: f64,
    pub outcome: String,
}

fn now_epoch_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn deterministic_jitter_ms(attempt: u32, max_jitter_ms: u64) -> u64 {
    if max_jitter_ms == 0 {
        return 0;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0u64, |d| d.subsec_nanos() as u64);
    (nanos.wrapping_add(u64::from(attempt) * 97)) % (max_jitter_ms + 1)
}

/// Thread-safe shared registry of supervised tasks, startup readiness graph, and shutdown steps.
#[derive(Debug)]
pub struct SupervisionRegistry {
    tasks: RwLock<BTreeMap<String, SupervisedTaskRecord>>,
    stages: RwLock<BTreeMap<StartupStage, StartupStageStatus>>,
    shutdown_steps: RwLock<Vec<ShutdownStepRecord>>,
}

impl Default for SupervisionRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl SupervisionRegistry {
    pub fn new() -> Self {
        let mut stages = BTreeMap::new();
        for st in [
            StartupStage::CoreConfigLoaded,
            StartupStage::SecurityInitialized,
            StartupStage::StorageInitialized,
            StartupStage::BackendServicesReady,
            StartupStage::IpcReady,
            StartupStage::WorkflowRecoveryComplete,
            StartupStage::OptionalCapabilitiesAvailable,
        ] {
            stages.insert(
                st,
                StartupStageStatus {
                    stage: st,
                    completed: false,
                    completed_at_epoch: None,
                    details: "pending".to_string(),
                },
            );
        }
        Self {
            tasks: RwLock::new(BTreeMap::new()),
            stages: RwLock::new(stages),
            shutdown_steps: RwLock::new(Vec::new()),
        }
    }

    /// Mark `stage` completed only if its `required_prerequisite` has already completed.
    pub fn advance_stage(
        &self,
        stage: StartupStage,
        details: impl Into<String>,
    ) -> Result<(), RuntimeError> {
        let mut stages = self.stages.write();
        if let Some(prereq) = stage.required_prerequisite() {
            if !stages.get(&prereq).is_some_and(|s| s.completed) {
                return Err(RuntimeError::DependencyViolation {
                    stage: stage.as_str().to_string(),
                    missing: prereq.as_str().to_string(),
                });
            }
        }
        if let Some(entry) = stages.get_mut(&stage) {
            entry.completed = true;
            entry.completed_at_epoch = Some(now_epoch_secs());
            entry.details = scrub_sensitive_text(&details.into());
        }
        Ok(())
    }

    pub fn startup_stages(&self) -> Vec<StartupStageStatus> {
        self.stages.read().values().cloned().collect()
    }

    pub fn register_task(
        &self,
        task_id: impl Into<String>,
        task_type: impl Into<String>,
        dependencies: Vec<String>,
        retry_policy: TaskRetryPolicy,
    ) {
        let id = task_id.into();
        let now = now_epoch_secs();
        let rec = SupervisedTaskRecord {
            task_id: id.clone(),
            task_type: task_type.into(),
            dependencies,
            state: TaskLifecycleState::Created,
            started_at_epoch: Some(now),
            last_heartbeat_epoch: Some(now),
            last_success_epoch: None,
            last_failure_epoch: None,
            last_failure: None,
            failure_class: OperationErrorClass::None,
            restart_count: 0,
            next_retry_at_epoch: None,
            manual_restart_required: false,
            retry_policy,
        };
        self.tasks.write().insert(id, rec);
    }

    /// Update task lifecycle state, scrubbing any failure message and flagging manual intervention when required.
    pub fn update_task_state(
        &self,
        task_id: &str,
        state: TaskLifecycleState,
        failure: Option<(OperationErrorClass, String)>,
        increment_restart: bool,
        next_retry_at_epoch: Option<f64>,
    ) {
        let now = now_epoch_secs();
        let mut map = self.tasks.write();
        if let Some(rec) = map.get_mut(task_id) {
            rec.state = state;
            rec.last_heartbeat_epoch = Some(now);
            rec.next_retry_at_epoch = next_retry_at_epoch;
            if state == TaskLifecycleState::Running {
                rec.last_success_epoch = Some(now);
                rec.manual_restart_required = false;
            }
            if increment_restart {
                rec.restart_count = rec.restart_count.saturating_add(1);
            }
            if let Some((cls, msg)) = failure {
                rec.last_failure_epoch = Some(now);
                rec.last_failure = Some(scrub_sensitive_text(&msg));
                rec.failure_class = cls;
                if cls.requires_user_action() {
                    rec.manual_restart_required = true;
                }
            }
        }
    }

    pub fn heartbeat(&self, task_id: &str) {
        if let Some(rec) = self.tasks.write().get_mut(task_id) {
            rec.last_heartbeat_epoch = Some(now_epoch_secs());
            if rec.state == TaskLifecycleState::Starting {
                rec.state = TaskLifecycleState::Running;
            }
        }
    }

    pub fn disable_task(&self, task_id: &str, reason: impl Into<String>) {
        self.update_task_state(
            task_id,
            TaskLifecycleState::Disabled,
            Some((OperationErrorClass::UserInterventionRequired, reason.into())),
            false,
            None,
        );
    }

    pub fn tasks_snapshot(&self) -> Vec<SupervisedTaskRecord> {
        self.tasks.read().values().cloned().collect()
    }

    pub fn record_shutdown_step(
        &self,
        step: impl Into<String>,
        duration_ms: f64,
        outcome: impl Into<String>,
    ) {
        let mut steps = self.shutdown_steps.write();
        steps.push(ShutdownStepRecord {
            step: step.into(),
            timestamp_epoch: now_epoch_secs(),
            duration_ms: (duration_ms * 100.0).round() / 100.0,
            outcome: outcome.into(),
        });
    }

    pub fn shutdown_steps(&self) -> Vec<ShutdownStepRecord> {
        self.shutdown_steps.read().clone()
    }
}

/// Structured runtime supervisor owning shared services, managed tasks, circuit breakers, diagnostics, and clean cancellation.
#[derive(Debug)]
pub struct RuntimeSupervisor {
    pub boot_id: String,
    pub config: Arc<SonConfig>,
    pub event_bus: Arc<EventBus>,
    pub health: Arc<HealthMonitor>,
    pub metrics: Arc<PerformanceMetrics>,
    pub diagnostics: Arc<DiagnosticBuffer>,
    pub circuit_breakers: Arc<CircuitBreakerRegistry>,
    pub registry: Arc<SupervisionRegistry>,
    pub lease_store: Arc<RuntimeLeaseStore>,
    pub ui_posture: RwLock<UiLifecyclePosture>,
    stale_recovered_on_boot: RwLock<Vec<TaskHeartbeatRecord>>,
    shutdown_token: CancellationToken,
    tasks: JoinSet<(&'static str, Result<(), String>)>,
}

impl RuntimeSupervisor {
    /// Build a supervisor from validated `SonConfig`, recovering stale leases/heartbeats from prior boots.
    pub fn new(config: SonConfig) -> Result<Self, RuntimeError> {
        config.paths.ensure_directories()?;
        let boot_id = format!("boot_{}", uuid::Uuid::new_v4().simple());
        let lease_db_path = config.paths.data_dir.join("son_runtime_leases.db");
        let lease_store =
            Arc::new(RuntimeLeaseStore::open(lease_db_path).map_err(RuntimeError::Storage)?);
        let stale_recovered = lease_store
            .recover_stale_heartbeats(&boot_id, 60.0, now_epoch_secs())
            .unwrap_or_default();
        let _ = lease_store.acquire_or_renew_lease(
            "runtime_supervisor",
            &boot_id,
            &boot_id,
            120.0,
            now_epoch_secs(),
            serde_json::json!({ "recovered_stale": stale_recovered.len() }),
        );
        let event_bus = Arc::new(EventBus::new(config.runtime.event_bus_capacity));
        let health = Arc::new(HealthMonitor::new());
        let metrics = Arc::new(PerformanceMetrics::new());
        let diagnostics = Arc::new(DiagnosticBuffer::default());
        diagnostics.attach_log_dir(&config.paths.logs_dir);
        let circuit_breakers = Arc::new(CircuitBreakerRegistry::new());
        let registry = Arc::new(SupervisionRegistry::new());
        let _ = registry.advance_stage(StartupStage::CoreConfigLoaded, "configuration validated");

        health.set_component_health(
            "rust_backend",
            ComponentHealthState::Healthy,
            true,
            false,
            vec!["configuration".to_string()],
            0.0,
            "supervisor initialized",
            OperationErrorClass::None,
            None,
        );
        health.set_component_health(
            "background_supervisor",
            ComponentHealthState::Healthy,
            true,
            true,
            vec![
                "bounded_restart".to_string(),
                "circuit_breaker".to_string(),
                "sqlite_leases".to_string(),
            ],
            0.0,
            format!(
                "supervision registry & durable lease store active (recovered_stale={})",
                stale_recovered.len()
            ),
            OperationErrorClass::None,
            None,
        );

        let mut start_payload = BTreeMap::new();
        start_payload.insert(
            "engine".to_string(),
            serde_json::Value::String(
                format!("{:?}", config.runtime.backend_engine).to_lowercase(),
            ),
        );
        start_payload.insert(
            "boot_id".to_string(),
            serde_json::Value::String(boot_id.clone()),
        );
        event_bus.publish(EventType::SonStarted, "runtime", start_payload, None, None);

        Ok(Self {
            boot_id,
            config: Arc::new(config),
            event_bus,
            health,
            metrics,
            diagnostics,
            circuit_breakers,
            registry,
            lease_store,
            ui_posture: RwLock::new(UiLifecyclePosture::DesktopUiActive),
            stale_recovered_on_boot: RwLock::new(stale_recovered),
            shutdown_token: CancellationToken::new(),
            tasks: JoinSet::new(),
        })
    }

    pub fn set_ui_posture(&self, posture: UiLifecyclePosture) {
        *self.ui_posture.write() = posture;
    }

    pub fn ui_posture(&self) -> UiLifecyclePosture {
        *self.ui_posture.read()
    }

    /// Persist a supervised task heartbeat into `son_runtime_leases.db` as well as in-memory registry.
    pub fn record_task_heartbeat(&self, task_id: &str, detail: &str) {
        self.registry.heartbeat(task_id);
        let snap = self.registry.tasks_snapshot();
        if let Some(t) = snap.into_iter().find(|r| r.task_id == task_id) {
            let _ = self.lease_store.record_heartbeat(
                &t.task_id,
                &t.task_type,
                &format!("{:?}", t.state),
                &self.boot_id,
                now_epoch_secs(),
                t.restart_count,
                detail,
            );
        }
    }

    /// Renew coordinator lease and return complete runtime lifecycle snapshot.
    pub fn lifecycle_report(&self) -> RuntimeLifecycleReport {
        let _ = self.lease_store.acquire_or_renew_lease(
            "runtime_supervisor",
            &self.boot_id,
            &self.boot_id,
            120.0,
            now_epoch_secs(),
            serde_json::json!({ "posture": self.ui_posture().as_str() }),
        );
        let posture = self.ui_posture();
        RuntimeLifecycleReport {
            boot_id: self.boot_id.clone(),
            posture,
            background_continuing_when_ui_closed: !matches!(
                posture,
                UiLifecyclePosture::FullShutdownRequested | UiLifecyclePosture::BackgroundRuntimePaused
            ),
            active_leases: self.lease_store.list_leases().unwrap_or_default(),
            persisted_heartbeats: self.lease_store.list_heartbeats().unwrap_or_default(),
            stale_recovered_tasks: self.stale_recovered_on_boot.read().clone(),
            supervised_tasks: self.registry.tasks_snapshot(),
            startup_stages: self.registry.startup_stages(),
        }
    }

    /// Child cancellation token passed to every managed subsystem task.
    pub fn child_token(&self) -> CancellationToken {
        self.shutdown_token.child_token()
    }

    /// Spawn a simple managed background task tracked by the supervisor's `JoinSet`.
    pub fn spawn_managed<F>(
        &mut self,
        name: &'static str,
        fut_factory: impl FnOnce(CancellationToken) -> F,
    ) where
        F: Future<Output = Result<(), String>> + Send + 'static,
    {
        self.registry
            .register_task(name, "managed", Vec::new(), TaskRetryPolicy::default());
        self.registry
            .update_task_state(name, TaskLifecycleState::Running, None, false, None);
        let reg = Arc::clone(&self.registry);
        let diag = Arc::clone(&self.diagnostics);
        let token = self.child_token();
        let fut = fut_factory(token);
        self.tasks.spawn(async move {
            let res = fut.await;
            match &res {
                Ok(()) => {
                    reg.update_task_state(name, TaskLifecycleState::Stopped, None, false, None)
                }
                Err(err) => {
                    reg.update_task_state(
                        name,
                        TaskLifecycleState::Failed,
                        Some((OperationErrorClass::Transient, err.clone())),
                        false,
                        None,
                    );
                    diag.record(
                        DiagnosticSeverity::Error,
                        DiagnosticCategory::Error,
                        name,
                        None,
                        None,
                        None,
                        "task_exit",
                        0.0,
                        "failed",
                        OperationErrorClass::Transient,
                        err,
                    );
                }
            }
            (name, res)
        });
    }

    /// Spawn a V4.5 bounded-restart supervised task with exponential backoff, jitter, and non-retryable error classification.
    pub fn spawn_supervised<F, Fut>(
        &mut self,
        task_id: &'static str,
        task_type: &'static str,
        dependencies: Vec<String>,
        retry_policy: TaskRetryPolicy,
        mut factory: F,
    ) where
        F: FnMut(CancellationToken) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), (OperationErrorClass, String)>> + Send + 'static,
    {
        self.registry
            .register_task(task_id, task_type, dependencies, retry_policy.clone());
        let token = self.child_token();
        let reg = Arc::clone(&self.registry);
        let health = Arc::clone(&self.health);
        let diag = Arc::clone(&self.diagnostics);
        let cb = Arc::clone(&self.circuit_breakers);
        let events = Arc::clone(&self.event_bus);

        self.tasks.spawn(async move {
            let mut attempt: u32 = 0;
            loop {
                if token.is_cancelled() {
                    reg.update_task_state(task_id, TaskLifecycleState::Stopped, None, false, None);
                    return (task_id, Ok(()));
                }

                reg.update_task_state(task_id, TaskLifecycleState::Starting, None, false, None);
                reg.update_task_state(task_id, TaskLifecycleState::Running, None, false, None);

                let child = token.child_token();
                match factory(child).await {
                    Ok(()) => {
                        reg.update_task_state(
                            task_id,
                            TaskLifecycleState::Stopped,
                            None,
                            false,
                            None,
                        );
                        return (task_id, Ok(()));
                    }
                    Err((cls, msg)) => {
                        // Halt immediately without retry on non-transient/user-action errors.
                        if cls.requires_user_action() || cls == OperationErrorClass::Permanent {
                            reg.update_task_state(
                                task_id,
                                TaskLifecycleState::Disabled,
                                Some((cls, msg.clone())),
                                false,
                                None,
                            );
                            health.set_component_health(
                                "background_supervisor",
                                ComponentHealthState::Degraded,
                                true,
                                true,
                                vec!["bounded_restart".to_string()],
                                0.0,
                                format!("Task '{task_id}' halted pending user intervention: {msg}"),
                                cls,
                                Some(format!("Inspect and reconfigure '{task_id}' before restarting.")),
                            );
                            diag.record(
                                DiagnosticSeverity::Error,
                                DiagnosticCategory::Error,
                                task_id,
                                None,
                                None,
                                None,
                                "supervised_task_run",
                                0.0,
                                "halted_user_action",
                                cls,
                                &msg,
                            );
                            return (task_id, Err(msg));
                        }

                        attempt = attempt.saturating_add(1);
                        diag.increment_restart(task_id);
                        health.record_restart("background_supervisor");

                        // Exhausted restart budget: trip circuit breaker open so callers fail fast.
                        if attempt > retry_policy.max_restarts {
                            cb.force_open(
                                task_id,
                                format!("Max restarts ({}) exceeded: {msg}", retry_policy.max_restarts),
                            );
                            reg.update_task_state(
                                task_id,
                                TaskLifecycleState::Failed,
                                Some((cls, msg.clone())),
                                false,
                                None,
                            );
                            diag.record(
                                DiagnosticSeverity::Critical,
                                DiagnosticCategory::CircuitBreaker,
                                task_id,
                                None,
                                None,
                                None,
                                "supervised_task_budget_exhausted",
                                0.0,
                                "failed",
                                cls,
                                &msg,
                            );
                            return (task_id, Err(msg));
                        }

                        // Capped exponential backoff (`base * 2^(attempt-1)`) + jitter, interruptible by shutdown.
                        let exp = retry_policy
                            .base_backoff_ms
                            .saturating_mul(1u64.checked_shl(attempt.saturating_sub(1).min(10)).unwrap_or(1024));
                        let capped = exp.min(retry_policy.max_backoff_ms);
                        let wait_ms = capped + deterministic_jitter_ms(attempt, retry_policy.jitter_ms);
                        let retry_at = now_epoch_secs() + (wait_ms as f64 / 1000.0);

                        reg.update_task_state(
                            task_id,
                            TaskLifecycleState::Restarting,
                            Some((cls, msg.clone())),
                            true,
                            Some(retry_at),
                        );
                        diag.record(
                            DiagnosticSeverity::Warn,
                            DiagnosticCategory::Recovery,
                            task_id,
                            None,
                            None,
                            None,
                            "supervised_task_restart",
                            wait_ms as f64,
                            "restarting",
                            cls,
                            &msg,
                        );
                        events.publish(
                            EventType::BackendRecovered,
                            task_id,
                            BTreeMap::from([(
                                "restart_attempt".to_string(),
                                serde_json::json!(attempt),
                            )]),
                            None,
                            None,
                        );

                        tokio::select! {
                            _ = token.cancelled() => {
                                reg.update_task_state(task_id, TaskLifecycleState::Stopped, None, false, None);
                                return (task_id, Ok(()));
                            }
                            _ = tokio::time::sleep(Duration::from_millis(wait_ms)) => {}
                        }
                    }
                }
            }
        });
    }

    /// Emit `SON_READY` telemetry once initialization completes.
    pub fn mark_ready(&self) {
        self.health
            .set_status("runtime", ServiceStatus::Online, 0.0, "ready");
        self.event_bus
            .publish(EventType::SonReady, "runtime", BTreeMap::new(), None, None);
    }

    /// Trigger cancellation and wait cleanly up to `grace_period` for all supervised tasks.
    pub async fn shutdown(mut self, grace_period: Duration) -> Result<(), RuntimeError> {
        tracing::info!("Initiating graceful SON Rust runtime shutdown...");
        self.registry
            .record_shutdown_step("cancel_signal_sent", 0.0, "ok");
        self.event_bus.publish(
            EventType::SonShutdown,
            "runtime",
            BTreeMap::new(),
            None,
            None,
        );
        self.shutdown_token.cancel();

        let drain = async {
            while let Some(joined) = self.tasks.join_next().await {
                match joined {
                    Ok((name, Ok(()))) => {
                        self.registry.update_task_state(
                            name,
                            TaskLifecycleState::Stopped,
                            None,
                            false,
                            None,
                        );
                        tracing::debug!(task = name, "Managed task stopped cleanly")
                    }
                    Ok((name, Err(err))) => {
                        tracing::warn!(task = name, error = %err, "Managed task exited with error")
                    }
                    Err(join_err) => {
                        tracing::error!(error = %join_err, "Managed task panicked or aborted")
                    }
                }
            }
        };

        // Bound shutdown wait so a hung worker cannot block process exit indefinitely.
        if tokio::time::timeout(grace_period, drain).await.is_err() {
            self.tasks.abort_all();
            self.registry.record_shutdown_step(
                "task_drain",
                grace_period.as_secs_f64() * 1000.0,
                "timeout",
            );
            return Err(RuntimeError::ShutdownTimeout);
        }

        self.registry
            .record_shutdown_step("task_drain", 0.0, "completed");
        let _ = self.lease_store.release_all_for_boot(&self.boot_id);
        self.set_ui_posture(UiLifecyclePosture::FullShutdownRequested);
        self.health
            .set_status("runtime", ServiceStatus::Offline, 0.0, "shutdown complete");
        tracing::info!("SON Rust runtime shutdown complete.");
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use tempfile::TempDir;

    #[tokio::test]
    async fn supervisor_cancels_and_joins_managed_tasks_gracefully() {
        let dir = TempDir::new().expect("temp dir");
        let cfg = SonConfig::load_from_root(dir.path()).expect("config");
        let mut sup = RuntimeSupervisor::new(cfg).expect("supervisor");

        let mut rx = sup.event_bus.subscribe();
        sup.spawn_managed("heartbeat", |token| async move {
            token.cancelled().await;
            Ok(())
        });
        sup.mark_ready();

        let ready_ev = rx.recv().await.expect("ready event");
        assert_eq!(ready_ev.event_type, EventType::SonReady);
        sup.shutdown(Duration::from_secs(2))
            .await
            .expect("graceful shutdown");
    }

    #[tokio::test]
    async fn supervisor_bounds_retries_and_halts_on_user_intervention_errors() {
        let dir = TempDir::new().expect("temp dir");
        let cfg = SonConfig::load_from_root(dir.path()).expect("config");
        let mut sup = RuntimeSupervisor::new(cfg).expect("supervisor");

        let attempts = Arc::new(AtomicU32::new(0));
        let a_clone = Arc::clone(&attempts);
        sup.spawn_supervised(
            "flaky_worker",
            "test",
            vec![],
            TaskRetryPolicy {
                max_restarts: 2,
                base_backoff_ms: 15,
                max_backoff_ms: 50,
                jitter_ms: 5,
                shutdown_deadline_ms: 500,
            },
            move |_tok| {
                let c = Arc::clone(&a_clone);
                async move {
                    c.fetch_add(1, Ordering::Relaxed);
                    Err((OperationErrorClass::Transient, "transient boom".to_string()))
                }
            },
        );

        let config_attempts = Arc::new(AtomicU32::new(0));
        let cfg_clone = Arc::clone(&config_attempts);
        sup.spawn_supervised(
            "bad_config_worker",
            "test",
            vec![],
            TaskRetryPolicy::default(),
            move |_tok| {
                let c = Arc::clone(&cfg_clone);
                async move {
                    c.fetch_add(1, Ordering::Relaxed);
                    Err((
                        OperationErrorClass::Configuration,
                        "invalid port".to_string(),
                    ))
                }
            },
        );

        tokio::time::sleep(Duration::from_millis(250)).await;
        assert_eq!(attempts.load(Ordering::Relaxed), 3); // 1 initial + 2 bounded restarts
        assert_eq!(config_attempts.load(Ordering::Relaxed), 1); // never retries config error

        let snap = sup.registry.tasks_snapshot();
        let flaky = snap.iter().find(|t| t.task_id == "flaky_worker").unwrap();
        let bad = snap
            .iter()
            .find(|t| t.task_id == "bad_config_worker")
            .unwrap();
        assert_eq!(flaky.state, TaskLifecycleState::Failed);
        assert_eq!(flaky.restart_count, 2);
        assert_eq!(bad.state, TaskLifecycleState::Disabled);
        assert!(bad.manual_restart_required);

        sup.shutdown(Duration::from_secs(2)).await.unwrap();
    }
}
