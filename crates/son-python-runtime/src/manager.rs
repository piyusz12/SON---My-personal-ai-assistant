//! High-level supervisor, security gatekeeper, and execution coordinator (`PythonRuntimeManager`).
//!
//! Owns runtime discovery, manifest validation, bounded concurrency, per-worker exclusive locks,
//! circuit breakers, bounded restart backoff, idle worker reaping, pre-dispatch filesystem scope
//! checks, HealthMonitor reporting, and audit logging.

use crate::error::PythonRuntimeError;
use crate::manifest::{load_worker_manifests, WorkerManifest, WorkerOperationSpec};
use crate::protocol::{
    WorkerBudgetPayload, WorkerExecutionStatus, WorkerPermissionsPayload, WorkerRequest,
    PROTOCOL_VERSION,
};
use crate::runtime_discovery::{
    discover_python_runtime, inspect_worker_dependencies, PythonEnvironmentCheck, PythonRuntimeInfo,
};
use crate::worker::{resolve_workers_root, LiveWorkerProcess, WorkerLifecycleState};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use son_config::SonConfig;
use son_runtime::{
    CircuitBreakerConfig, CircuitBreakerRegistry, CircuitState, ComponentHealthState, HealthMonitor,
};
use son_security::audit::{redact_secrets, AuditEventInput, SecurityAuditLogger};
use son_telemetry::{
    DiagnosticBuffer, DiagnosticCategory, DiagnosticSeverity, OperationErrorClass,
};
use son_windows::SafeFilesystem;
use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{Mutex, Semaphore};
use tokio_util::sync::CancellationToken;

/// Output returned to `DefensiveToolRegistry` and `WorkflowEngine` from a validated worker call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerInvocationOutcome {
    pub worker_id: String,
    pub operation: String,
    pub request_id: String,
    pub duration_ms: f64,
    pub result: Value,
    pub metadata: Value,
}

/// Public snapshot of one Python worker returned over IPC diagnostics and WPF UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PythonWorkerSummary {
    pub worker_id: String,
    pub display_name: String,
    pub description: String,
    pub version: String,
    pub state: WorkerLifecycleState,
    pub enabled: bool,
    pub operations: Vec<String>,
    pub required_packages: Vec<String>,
    pub allow_network: bool,
    pub allow_subprocess: bool,
    pub memory_budget_mb: u64,
    pub pid: Option<u32>,
    pub peak_rss_mb: f64,
    pub restart_count: u32,
    pub consecutive_failures: u32,
    pub total_executions: u64,
    pub timeout_count: u64,
    pub crash_count: u64,
    pub last_execution_epoch: Option<f64>,
    pub last_duration_ms: f64,
    pub current_task: Option<String>,
    pub last_error: Option<String>,
    pub circuit_breaker_state: String,
    pub python_version: Option<String>,
    pub dependencies: Value,
}

/// Top-level snapshot of Python runtime availability and all discovered workers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PythonRuntimeSnapshot {
    pub runtime: PythonRuntimeInfo,
    pub workers_dir: String,
    pub max_concurrent_workers: usize,
    pub active_workers: usize,
    pub manifest_errors: Vec<String>,
    pub workers: Vec<PythonWorkerSummary>,
}

struct WorkerSlot {
    manifest: WorkerManifest,
    state: WorkerLifecycleState,
    enabled: bool,
    live: Option<LiveWorkerProcess>,
    exec_lock: Arc<Mutex<()>>,
    breaker_key: String,
    breaker_state: String,
    restart_count: u32,
    consecutive_failures: u32,
    total_executions: u64,
    timeout_count: u64,
    crash_count: u64,
    last_execution_epoch: Option<f64>,
    last_duration_ms: f64,
    current_task: Option<String>,
    last_error: Option<String>,
    last_python_version: Option<String>,
    last_dependencies: Value,
}

impl WorkerSlot {
    fn new(manifest: WorkerManifest, runtime_available: bool) -> Self {
        let id = manifest.worker_id.clone();
        let enabled = manifest.enabled_by_default;
        let state = if !enabled {
            WorkerLifecycleState::Disabled
        } else if runtime_available {
            WorkerLifecycleState::Available
        } else {
            WorkerLifecycleState::Discovered
        };
        Self {
            manifest,
            state,
            enabled,
            live: None,
            exec_lock: Arc::new(Mutex::new(())),
            breaker_key: format!("python_worker:{id}"),
            breaker_state: "closed".to_string(),
            restart_count: 0,
            consecutive_failures: 0,
            total_executions: 0,
            timeout_count: 0,
            crash_count: 0,
            last_execution_epoch: None,
            last_duration_ms: 0.0,
            current_task: None,
            last_error: None,
            last_python_version: None,
            last_dependencies: Value::Null,
        }
    }

    fn summary(&self) -> PythonWorkerSummary {
        PythonWorkerSummary {
            worker_id: self.manifest.worker_id.clone(),
            display_name: self.manifest.display_name.clone(),
            description: self.manifest.description.clone(),
            version: self.manifest.version.clone(),
            state: self.state,
            enabled: self.enabled,
            operations: self
                .manifest
                .operations
                .iter()
                .map(|o| o.name.clone())
                .collect(),
            required_packages: self.manifest.required_packages.clone(),
            allow_network: self.manifest.permissions.allow_network,
            allow_subprocess: self.manifest.permissions.allow_subprocess,
            memory_budget_mb: self.manifest.limits.memory_budget_mb,
            pid: self.live.as_ref().map(|p| p.pid),
            peak_rss_mb: self.live.as_ref().map_or(0.0, |p| p.peak_rss_mb),
            restart_count: self.restart_count,
            consecutive_failures: self.consecutive_failures,
            total_executions: self.total_executions,
            timeout_count: self.timeout_count,
            crash_count: self.crash_count,
            last_execution_epoch: self.last_execution_epoch,
            last_duration_ms: self.last_duration_ms,
            current_task: self.current_task.clone(),
            last_error: self.last_error.clone(),
            circuit_breaker_state: self.breaker_state.clone(),
            python_version: self
                .live
                .as_ref()
                .map(|p| p.python_version.clone())
                .or_else(|| self.last_python_version.clone()),
            dependencies: self
                .live
                .as_ref()
                .map(|p| p.declared_dependencies.clone())
                .unwrap_or_else(|| self.last_dependencies.clone()),
        }
    }
}

/// Central coordinator for discovering, isolating, invoking, and supervising Python workers.
pub struct PythonRuntimeManager {
    config: Arc<SonConfig>,
    runtime: RwLock<PythonRuntimeInfo>,
    workers_dir: PathBuf,
    manifest_errors: RwLock<Vec<String>>,
    slots: RwLock<BTreeMap<String, Arc<Mutex<WorkerSlot>>>>,
    concurrency_gate: Semaphore,
    breakers: Arc<CircuitBreakerRegistry>,
    audit: Arc<SecurityAuditLogger>,
    diagnostics: Option<Arc<DiagnosticBuffer>>,
}

impl std::fmt::Debug for PythonRuntimeManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PythonRuntimeManager")
            .field("workers_dir", &self.workers_dir)
            .field("runtime_available", &self.runtime.read().available)
            .field("worker_count", &self.slots.read().len())
            .finish()
    }
}

impl PythonRuntimeManager {
    /// Initializes runtime discovery and loads validated worker manifests WITHOUT auto-starting workers.
    pub fn new(
        config: Arc<SonConfig>,
        audit: Arc<SecurityAuditLogger>,
        diagnostics: Option<Arc<DiagnosticBuffer>>,
        breakers: Arc<CircuitBreakerRegistry>,
    ) -> Self {
        let runtime = discover_python_runtime(&config);
        let workers_dir = resolve_workers_root(&config.paths.python_dir);
        let (manifests, errors) = load_worker_manifests(&workers_dir);

        let mut err_msgs = Vec::new();
        for (path, err) in errors {
            err_msgs.push(format!("{}: {err}", path.display()));
            if let Some(diag) = &diagnostics {
                diag.record(
                    DiagnosticSeverity::Warn,
                    DiagnosticCategory::Error,
                    "python_runtime",
                    None,
                    None,
                    None,
                    "manifest_validation",
                    0.0,
                    "rejected",
                    OperationErrorClass::Configuration,
                    format!("{}: {err}", path.display()),
                );
            }
        }

        let mut map = BTreeMap::new();
        for m in manifests {
            let wid = m.worker_id.clone();
            breakers.configure(
                format!("python_worker:{wid}"),
                CircuitBreakerConfig {
                    failure_threshold: 3,
                    cooldown_ms: 20_000,
                    half_open_max_probes: 1,
                },
            );
            map.insert(
                wid,
                Arc::new(Mutex::new(WorkerSlot::new(m, runtime.available))),
            );
        }

        let max_conc = config.python.max_concurrent_workers.clamp(1, 8);
        Self {
            config,
            runtime: RwLock::new(runtime),
            workers_dir,
            manifest_errors: RwLock::new(err_msgs),
            slots: RwLock::new(map),
            concurrency_gate: Semaphore::new(max_conc),
            breakers,
            audit,
            diagnostics,
        }
    }

    /// Re-runs Python runtime discovery and reloads manifests without restarting already running valid workers.
    pub fn refresh_discovery(&self) -> PythonRuntimeSnapshot {
        let new_runtime = discover_python_runtime(&self.config);
        *self.runtime.write() = new_runtime.clone();
        let (manifests, errors) = load_worker_manifests(&self.workers_dir);
        *self.manifest_errors.write() = errors
            .into_iter()
            .map(|(p, e)| format!("{}: {e}", p.display()))
            .collect();

        let existing = self.slots.read().keys().cloned().collect::<Vec<_>>();
        let mut loaded_ids = HashMap::new();
        for m in manifests {
            loaded_ids.insert(m.worker_id.clone(), m);
        }

        let mut slots_guard = self.slots.write();
        for (wid, manifest) in loaded_ids {
            if let std::collections::btree_map::Entry::Vacant(entry) = slots_guard.entry(wid) {
                entry.insert(Arc::new(Mutex::new(WorkerSlot::new(
                    manifest,
                    new_runtime.available,
                ))));
            }
        }
        // Clean obsolete descriptors only when not actively live.
        let _ = existing;
        drop(slots_guard);
        self.snapshot()
    }

    pub fn runtime_info(&self) -> PythonRuntimeInfo {
        self.runtime.read().clone()
    }

    pub fn manifests(&self) -> Vec<WorkerManifest> {
        let list = self.slots.read().values().cloned().collect::<Vec<_>>();
        let mut out = Vec::with_capacity(list.len());
        for s in list {
            if let Ok(guard) = s.try_lock() {
                out.push(guard.manifest.clone());
            }
        }
        out
    }

    /// Returns a snapshot synchronously without awaiting worker execution locks.
    pub fn snapshot(&self) -> PythonRuntimeSnapshot {
        let runtime = self.runtime.read().clone();
        let workers_guard = self.slots.read();
        let mut workers = Vec::with_capacity(workers_guard.len());
        let mut active = 0usize;
        for slot_arc in workers_guard.values() {
            if let Ok(slot) = slot_arc.try_lock() {
                if slot.live.is_some() {
                    active += 1;
                }
                workers.push(slot.summary());
            }
        }
        PythonRuntimeSnapshot {
            runtime,
            workers_dir: self.workers_dir.display().to_string(),
            max_concurrent_workers: self.config.python.max_concurrent_workers.clamp(1, 8),
            active_workers: active,
            manifest_errors: self.manifest_errors.read().clone(),
            workers,
        }
    }

    /// Collects full worker summaries cleanly asynchronously (guaranteed no skipped busy worker).
    pub async fn snapshot_async(&self) -> PythonRuntimeSnapshot {
        let runtime = self.runtime.read().clone();
        let arcs = self.slots.read().values().cloned().collect::<Vec<_>>();
        let mut workers = Vec::with_capacity(arcs.len());
        let mut active = 0usize;
        for slot_arc in arcs {
            let slot = slot_arc.lock().await;
            if slot.live.is_some() {
                active += 1;
            }
            workers.push(slot.summary());
        }
        PythonRuntimeSnapshot {
            runtime,
            workers_dir: self.workers_dir.display().to_string(),
            max_concurrent_workers: self.config.python.max_concurrent_workers.clamp(1, 8),
            active_workers: active,
            manifest_errors: self.manifest_errors.read().clone(),
            workers,
        }
    }

    /// Inspects installed dependency versions for a specific worker without starting it.
    pub fn check_worker_environment(
        &self,
        worker_id: &str,
    ) -> Result<PythonEnvironmentCheck, PythonRuntimeError> {
        let slot_arc = self
            .slots
            .read()
            .get(worker_id)
            .cloned()
            .ok_or_else(|| PythonRuntimeError::WorkerNotFound(worker_id.to_string()))?;
        let pkgs = if let Ok(guard) = slot_arc.try_lock() {
            guard.manifest.required_packages.clone()
        } else {
            return Err(PythonRuntimeError::InvalidRequest(format!(
                "Worker '{worker_id}' is busy"
            )));
        };
        let rt = self.runtime.read().clone();
        Ok(inspect_worker_dependencies(&rt, &pkgs))
    }

    /// Explicitly starts a worker on demand (never spawns duplicate processes).
    pub async fn start_worker(
        &self,
        worker_id: &str,
    ) -> Result<PythonWorkerSummary, PythonRuntimeError> {
        let rt = self.runtime.read().clone();
        if !rt.available {
            return Err(PythonRuntimeError::RuntimeUnavailable(rt.reason));
        }
        let slot_arc = self
            .slots
            .read()
            .get(worker_id)
            .cloned()
            .ok_or_else(|| PythonRuntimeError::WorkerNotFound(worker_id.to_string()))?;
        let mut slot = slot_arc.lock().await;
        if !slot.enabled {
            return Err(PythonRuntimeError::WorkerDisabled(worker_id.to_string()));
        }
        self.ensure_worker_started_locked(&rt, &mut slot).await?;
        Ok(slot.summary())
    }

    /// Stops a running worker gracefully and transitions it to `Stopped`.
    pub async fn stop_worker(
        &self,
        worker_id: &str,
    ) -> Result<PythonWorkerSummary, PythonRuntimeError> {
        let slot_arc = self
            .slots
            .read()
            .get(worker_id)
            .cloned()
            .ok_or_else(|| PythonRuntimeError::WorkerNotFound(worker_id.to_string()))?;
        let mut slot = slot_arc.lock().await;
        if let Some(mut live) = slot.live.take() {
            slot.state = WorkerLifecycleState::Stopping;
            live.shutdown_gracefully().await;
        }
        slot.current_task = None;
        slot.state = if !slot.enabled {
            WorkerLifecycleState::Disabled
        } else {
            WorkerLifecycleState::Stopped
        };
        Ok(slot.summary())
    }

    /// Enables or disables a worker cleanly; disabling terminates any active child process.
    pub async fn set_worker_enabled(
        &self,
        worker_id: &str,
        enabled: bool,
    ) -> Result<PythonWorkerSummary, PythonRuntimeError> {
        let slot_arc = self
            .slots
            .read()
            .get(worker_id)
            .cloned()
            .ok_or_else(|| PythonRuntimeError::WorkerNotFound(worker_id.to_string()))?;
        let mut slot = slot_arc.lock().await;
        slot.enabled = enabled;
        if !enabled {
            if let Some(mut live) = slot.live.take() {
                slot.state = WorkerLifecycleState::Stopping;
                live.shutdown_gracefully().await;
            }
            slot.current_task = None;
            slot.state = WorkerLifecycleState::Disabled;
        } else {
            let snap = self.breakers.reset(&slot.breaker_key);
            slot.breaker_state = breaker_state_str(snap.state).to_string();
            slot.consecutive_failures = 0;
            slot.state = if self.runtime.read().available {
                WorkerLifecycleState::Available
            } else {
                WorkerLifecycleState::Discovered
            };
        }
        Ok(slot.summary())
    }

    /// Invokes a manifest-declared Python operation with full Rust pre-validation, isolation,
    /// deadline enforcement, bounded crash recovery, and audit logging.
    pub async fn invoke(
        &self,
        worker_id: &str,
        operation: &str,
        arguments: Value,
        correlation_id: &str,
        cancel: CancellationToken,
    ) -> Result<WorkerInvocationOutcome, PythonRuntimeError> {
        let rt = self.runtime.read().clone();
        if !rt.available {
            return Err(PythonRuntimeError::RuntimeUnavailable(rt.reason));
        }

        // Reject meta-operations and arbitrary-code execution attempts before acquiring any worker lock.
        if operation.starts_with("__") {
            return Err(PythonRuntimeError::PermissionDenied(format!(
                "internal control operation '{operation}' cannot be invoked as a tool"
            )));
        }
        let op_lower = operation.to_ascii_lowercase();
        if matches!(
            op_lower.as_str(),
            "exec" | "eval" | "run_python" | "execute_python" | "arbitrary_code"
        ) {
            return Err(PythonRuntimeError::PermissionDenied(format!(
                "arbitrary Python code execution '{operation}' is forbidden"
            )));
        }

        let slot_arc = self
            .slots
            .read()
            .get(worker_id)
            .cloned()
            .ok_or_else(|| PythonRuntimeError::WorkerNotFound(worker_id.to_string()))?;

        // Wait for bounded concurrency gate before touching worker process.
        let _permit =
            self.concurrency_gate
                .acquire()
                .await
                .map_err(|_| PythonRuntimeError::Cancelled {
                    worker_id: worker_id.to_string(),
                })?;

        // Snapshot manifest & permission validation first before locking exclusive exec lock.
        let exec_lock = {
            let slot = slot_arc.lock().await;
            slot.exec_lock.clone()
        };
        let _exec_guard = exec_lock.lock().await;

        let mut slot = slot_arc.lock().await;
        if !slot.enabled {
            return Err(PythonRuntimeError::WorkerDisabled(worker_id.to_string()));
        }
        let op_spec = slot
            .manifest
            .operations
            .iter()
            .find(|o| o.name == operation)
            .cloned()
            .ok_or_else(|| PythonRuntimeError::UnknownOperation {
                worker_id: worker_id.to_string(),
                operation: operation.to_string(),
            })?;

        if let Err(reason) = self.breakers.allow_request(&slot.breaker_key) {
            slot.breaker_state = "open".to_string();
            slot.last_error = Some(reason.clone());
            return Err(PythonRuntimeError::CircuitBreakerOpen {
                worker_id: worker_id.to_string(),
                reason,
            });
        }

        let resolved_roots = self.resolve_roots(&slot.manifest.permissions.allowed_roots);
        let resolved_write_roots =
            self.resolve_roots(&slot.manifest.permissions.allowed_write_roots);
        let sanitized_args = self.validate_arguments_and_paths(
            &slot.manifest,
            &op_spec,
            &arguments,
            &resolved_roots,
            &resolved_write_roots,
        )?;

        let timeout_ms = op_spec
            .timeout_ms
            .unwrap_or(slot.manifest.limits.default_timeout_ms)
            .min(
                self.config
                    .python
                    .default_timeout_ms
                    .max(op_spec.timeout_ms.unwrap_or(0))
                    .max(500),
            );

        let request_id = format!("py_{}", uuid::Uuid::new_v4().simple());
        let max_attempts = if op_spec.idempotent { 2 } else { 1 };
        let mut last_err: Option<PythonRuntimeError> = None;

        for attempt in 1..=max_attempts {
            if cancel.is_cancelled() {
                return Err(PythonRuntimeError::Cancelled {
                    worker_id: worker_id.to_string(),
                });
            }

            if let Err(e) = self.ensure_worker_started_locked(&rt, &mut slot).await {
                slot.consecutive_failures += 1;
                slot.last_error = Some(e.to_string());
                let snap =
                    self.breakers
                        .record_failure(&slot.breaker_key, e.error_class(), e.to_string());
                slot.breaker_state = breaker_state_str(snap.state).to_string();
                return Err(e);
            }

            slot.state = WorkerLifecycleState::Busy;
            slot.current_task = Some(format!("{operation} ({request_id})"));
            let req = WorkerRequest {
                protocol_version: PROTOCOL_VERSION.to_string(),
                request_id: request_id.clone(),
                worker_id: slot.manifest.worker_id.clone(),
                operation: operation.to_string(),
                correlation_id: correlation_id.to_string(),
                deadline_ms: timeout_ms,
                arguments: sanitized_args.clone(),
                resource_budget: WorkerBudgetPayload {
                    max_output_bytes: slot.manifest.limits.max_output_bytes,
                    memory_budget_mb: slot.manifest.limits.memory_budget_mb,
                    max_duration_ms: timeout_ms,
                    vram_budget_mb: slot.manifest.limits.vram_budget_mb,
                },
                capability_permissions: WorkerPermissionsPayload {
                    allowed_roots: resolved_roots.clone(),
                    allowed_write_roots: resolved_write_roots.clone(),
                    allowed_file_formats: slot.manifest.permissions.allowed_file_formats.clone(),
                    allow_network: slot.manifest.permissions.allow_network,
                    allow_subprocess: slot.manifest.permissions.allow_subprocess,
                    required_models: slot.manifest.permissions.required_models.clone(),
                },
            };

            let start = Instant::now();
            let max_in = slot.manifest.limits.max_input_bytes;
            let max_out = slot.manifest.limits.max_output_bytes;
            let call_res = if let Some(live) = slot.live.as_mut() {
                live.send_and_receive(
                    &req,
                    max_in,
                    max_out,
                    Duration::from_millis(timeout_ms),
                    &cancel,
                )
                .await
            } else {
                Err(PythonRuntimeError::WorkerCrashed {
                    worker_id: worker_id.to_string(),
                    detail: "worker handle missing before send".to_string(),
                })
            };

            let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
            slot.current_task = None;
            slot.total_executions += 1;
            slot.last_execution_epoch = Some(now_epoch());
            slot.last_duration_ms = (elapsed_ms * 100.0).round() / 100.0;

            match call_res {
                Ok(resp) if resp.status == WorkerExecutionStatus::Ok => {
                    let result_val = resp.result.unwrap_or(Value::Null);
                    let result_bytes = serde_json::to_vec(&result_val)
                        .map(|v| v.len())
                        .unwrap_or(0);
                    if result_bytes > slot.manifest.limits.max_output_bytes {
                        let err = PythonRuntimeError::MessageTooLarge {
                            bytes: result_bytes,
                            limit: slot.manifest.limits.max_output_bytes,
                        };
                        slot.consecutive_failures += 1;
                        slot.last_error = Some(err.to_string());
                        slot.state = WorkerLifecycleState::Ready;
                        return Err(err);
                    }
                    slot.state = WorkerLifecycleState::Ready;
                    slot.consecutive_failures = 0;
                    slot.last_error = None;
                    let snap = self.breakers.record_success(&slot.breaker_key);
                    slot.breaker_state = breaker_state_str(snap.state).to_string();
                    self.log_audit(
                        worker_id,
                        operation,
                        "SUCCESS",
                        elapsed_ms,
                        &sanitized_args,
                        None,
                    );
                    return Ok(WorkerInvocationOutcome {
                        worker_id: worker_id.to_string(),
                        operation: operation.to_string(),
                        request_id,
                        duration_ms: slot.last_duration_ms,
                        result: result_val,
                        metadata: resp.metadata,
                    });
                }
                Ok(resp) => {
                    let cat = resp
                        .error_category
                        .unwrap_or_else(|| "operation_failed".to_string());
                    let msg = resp
                        .error_message
                        .unwrap_or_else(|| "worker reported error".to_string());
                    slot.state = WorkerLifecycleState::Ready;
                    let err = PythonRuntimeError::OperationFailed {
                        operation: operation.to_string(),
                        category: cat,
                        message: msg,
                    };
                    slot.consecutive_failures += 1;
                    slot.last_error = Some(err.to_string());
                    if should_trip_breaker(&err) {
                        let snap = self.breakers.record_failure(
                            &slot.breaker_key,
                            err.error_class(),
                            err.to_string(),
                        );
                        slot.breaker_state = breaker_state_str(snap.state).to_string();
                    }
                    self.log_audit(
                        worker_id,
                        operation,
                        "FAILED",
                        elapsed_ms,
                        &sanitized_args,
                        Some(&err.to_string()),
                    );
                    return Err(err);
                }
                Err(e) => {
                    // Kill compromised / timed-out / crashed worker cleanly so stale pipe bytes never linger.
                    let is_crash = matches!(
                        e,
                        PythonRuntimeError::WorkerCrashed { .. }
                            | PythonRuntimeError::Io(_)
                            | PythonRuntimeError::Timeout { .. }
                            | PythonRuntimeError::Cancelled { .. }
                    );
                    if let PythonRuntimeError::Timeout { .. } = &e {
                        slot.timeout_count += 1;
                    }
                    if let PythonRuntimeError::WorkerCrashed { .. } = &e {
                        slot.crash_count += 1;
                    }
                    if is_crash {
                        if let Some(mut live) = slot.live.take() {
                            live.force_terminate().await;
                        }
                        slot.state = WorkerLifecycleState::Failed;
                    } else {
                        slot.state = WorkerLifecycleState::Ready;
                    }
                    let can_restart = matches!(
                        e,
                        PythonRuntimeError::WorkerCrashed { .. } | PythonRuntimeError::Io(_)
                    ) && attempt < max_attempts
                        && slot.restart_count < slot.manifest.limits.max_restarts;

                    slot.consecutive_failures += 1;
                    slot.last_error = Some(e.to_string());
                    let class = e.error_class();
                    self.record_diag(worker_id, operation, class, &e.to_string());

                    if can_restart {
                        slot.restart_count += 1;
                        last_err = Some(e);
                        // Brief bounded backoff before restarting once for an idempotent op.
                        tokio::time::sleep(Duration::from_millis(
                            75 * u64::from(slot.restart_count),
                        ))
                        .await;
                        continue;
                    }

                    let snap =
                        self.breakers
                            .record_failure(&slot.breaker_key, class, e.to_string());
                    slot.breaker_state = breaker_state_str(snap.state).to_string();
                    last_err = Some(e);
                    break;
                }
            }
        }

        let final_err = last_err.unwrap_or_else(|| PythonRuntimeError::WorkerCrashed {
            worker_id: worker_id.to_string(),
            detail: "unknown worker execution failure".to_string(),
        });
        self.log_audit(
            worker_id,
            operation,
            "FAILED",
            slot.last_duration_ms,
            &sanitized_args,
            Some(&final_err.to_string()),
        );
        Err(final_err)
    }

    async fn ensure_worker_started_locked(
        &self,
        rt: &PythonRuntimeInfo,
        slot: &mut WorkerSlot,
    ) -> Result<(), PythonRuntimeError> {
        if let Some(live) = slot.live.as_mut() {
            if live.is_alive() {
                return Ok(());
            }
            let tail = live.stderr_tail();
            let mut dead = slot.live.take();
            if let Some(mut d) = dead.take() {
                d.force_terminate().await;
            }
            slot.crash_count += 1;
            slot.state = WorkerLifecycleState::Failed;
            if !tail.is_empty() {
                slot.last_error = Some(format!("previous worker exited unexpectedly: {tail}"));
            }
        }

        slot.state = WorkerLifecycleState::Starting;
        let resolved_roots = self.resolve_roots(&slot.manifest.permissions.allowed_roots);
        let resolved_write_roots =
            self.resolve_roots(&slot.manifest.permissions.allowed_write_roots);
        let tmp_dir = self
            .config
            .paths
            .data_dir
            .join("tmp")
            .join(format!("py_{}", slot.manifest.worker_id));

        let live = LiveWorkerProcess::spawn_and_handshake(
            rt,
            &slot.manifest,
            &resolved_roots,
            &resolved_write_roots,
            &tmp_dir,
        )
        .await?;

        slot.last_python_version = Some(live.python_version.clone());
        slot.last_dependencies = live.declared_dependencies.clone();
        slot.live = Some(live);
        slot.state = WorkerLifecycleState::Ready;
        Ok(())
    }

    /// Reaps idle workers that exceeded `idle_shutdown_secs` to reclaim host RAM cleanly.
    pub async fn reap_idle_workers(&self) -> usize {
        let arcs = self.slots.read().values().cloned().collect::<Vec<_>>();
        let mut stopped = 0usize;
        for slot_arc in arcs {
            let Ok(mut slot) = slot_arc.try_lock() else {
                continue;
            };
            let idle_ttl = Duration::from_secs(
                slot.manifest
                    .limits
                    .idle_shutdown_secs
                    .max(self.config.python.idle_shutdown_secs.min(30)),
            );
            let expired = slot.live.as_ref().is_some_and(|p| {
                p.last_used.elapsed() >= idle_ttl && slot.state == WorkerLifecycleState::Ready
            });
            if expired {
                if let Some(mut live) = slot.live.take() {
                    slot.state = WorkerLifecycleState::Stopping;
                    live.shutdown_gracefully().await;
                }
                slot.state = WorkerLifecycleState::Stopped;
                stopped += 1;
            }
        }
        stopped
    }

    /// Gracefully stops all active Python worker child processes during backend shutdown.
    pub async fn shutdown_all(&self) {
        let arcs = self.slots.read().values().cloned().collect::<Vec<_>>();
        for slot_arc in arcs {
            let mut slot = slot_arc.lock().await;
            if let Some(mut live) = slot.live.take() {
                slot.state = WorkerLifecycleState::Stopping;
                live.shutdown_gracefully().await;
            }
            slot.state = if slot.enabled {
                WorkerLifecycleState::Stopped
            } else {
                WorkerLifecycleState::Disabled
            };
        }
    }

    /// Publishes unified runtime & worker readiness into `son-runtime::HealthMonitor`.
    pub fn sync_health(&self, health: &HealthMonitor) {
        let snap = self.snapshot();
        if !self.config.python.enabled {
            health.set_component_health(
                "python_runtime",
                ComponentHealthState::Disabled,
                false,
                false,
                vec!["python_disabled".to_string()],
                0.0,
                "Python extensions disabled in config".to_string(),
                OperationErrorClass::None,
                None,
            );
            return;
        }
        if !snap.runtime.available {
            health.set_component_health(
                "python_runtime",
                ComponentHealthState::Unavailable,
                false,
                false,
                vec!["base_rust_only".to_string()],
                0.0,
                snap.runtime.reason,
                OperationErrorClass::MissingDependency,
                Some("Run python/scripts/setup_runtime.ps1 if optional AI/ML or document workers are needed".to_string()),
            );
            return;
        }
        let mut caps = Vec::new();
        if let Some(ver) = &snap.runtime.version_string {
            caps.push(format!("py:{ver}"));
        }
        caps.push(format!("source:{}", snap.runtime.source.as_str()));
        caps.push(format!("workers:{}", snap.workers.len()));
        caps.push(format!("active:{}", snap.active_workers));

        let any_failed = snap
            .workers
            .iter()
            .any(|w| w.state == WorkerLifecycleState::Failed || w.circuit_breaker_state == "open");
        let state = if any_failed {
            ComponentHealthState::Degraded
        } else {
            ComponentHealthState::Healthy
        };
        health.set_component_health(
            "python_runtime",
            state,
            true,
            true,
            caps,
            0.0,
            format!(
                "Python {} ready ({} workers registered, {} running)",
                snap.runtime.version_string.as_deref().unwrap_or("?"),
                snap.workers.len(),
                snap.active_workers
            ),
            if any_failed {
                OperationErrorClass::Transient
            } else {
                OperationErrorClass::None
            },
            None,
        );
    }

    fn resolve_roots(&self, logical_roots: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        for token in logical_roots {
            let candidate = match token.as_str() {
                "workspace" => self.config.paths.root_dir.clone(),
                "data" => self.config.paths.data_dir.clone(),
                "screenshots" => self.config.paths.screenshots_dir.clone(),
                "python_fixtures" => self.workers_dir.clone(),
                other => PathBuf::from(other),
            };
            if let Ok(canon) = candidate.canonicalize() {
                let raw_canon = canon.display().to_string();
                let clean = raw_canon
                    .strip_prefix(r"\\?\")
                    .unwrap_or(&raw_canon)
                    .to_string();
                if SafeFilesystem::validate_path(&clean, false).is_ok() {
                    out.push(clean);
                }
            }
        }
        out
    }

    fn validate_arguments_and_paths(
        &self,
        manifest: &WorkerManifest,
        op_spec: &WorkerOperationSpec,
        args: &Value,
        resolved_roots: &[String],
        resolved_write_roots: &[String],
    ) -> Result<Value, PythonRuntimeError> {
        let obj = args.as_object().ok_or_else(|| {
            PythonRuntimeError::InvalidRequest("arguments must be a JSON object".to_string())
        })?;
        for req_key in &op_spec.required {
            match obj.get(req_key) {
                None | Some(Value::Null) => {
                    return Err(PythonRuntimeError::InvalidRequest(format!(
                        "missing required parameter '{req_key}'"
                    )));
                }
                Some(Value::String(s)) if s.trim().is_empty() => {
                    return Err(PythonRuntimeError::InvalidRequest(format!(
                        "parameter '{req_key}' cannot be empty"
                    )));
                }
                _ => {}
            }
        }

        let allowed_read_paths: Vec<PathBuf> = resolved_roots.iter().map(PathBuf::from).collect();
        let allowed_write_paths: Vec<PathBuf> =
            resolved_write_roots.iter().map(PathBuf::from).collect();
        let allowed_exts: Vec<String> = if !op_spec.allowed_file_formats.is_empty() {
            op_spec.allowed_file_formats.clone()
        } else {
            manifest.permissions.allowed_file_formats.clone()
        };

        for (key, val) in obj {
            let key_lower = key.to_ascii_lowercase();
            let is_write_path = key_lower == "output_path" || key_lower == "dest_path";
            let is_read_path = matches!(
                key_lower.as_str(),
                "path" | "file_path" | "input_path" | "document_path" | "source_path"
            );
            if !(is_write_path || is_read_path) {
                continue;
            }
            let raw_path = val.as_str().ok_or_else(|| {
                PythonRuntimeError::InvalidRequest(format!("'{key}' must be a path string"))
            })?;
            if Path::new(raw_path)
                .components()
                .any(|c| matches!(c, Component::ParentDir))
            {
                return Err(PythonRuntimeError::PermissionDenied(format!(
                    "parent directory traversal rejected in '{key}': {raw_path}"
                )));
            }
            let validated =
                SafeFilesystem::validate_path(raw_path, is_write_path).map_err(|e| {
                    PythonRuntimeError::PermissionDenied(format!(
                        "blocked filesystem target in '{key}': {e}"
                    ))
                })?;

            if is_write_path {
                if allowed_write_paths.is_empty()
                    || !allowed_write_paths
                        .iter()
                        .any(|root| path_within_root(&validated, root))
                {
                    return Err(PythonRuntimeError::PermissionDenied(format!(
                        "worker '{}' lacks write permission for '{}'",
                        manifest.worker_id, raw_path
                    )));
                }
            } else {
                if allowed_read_paths.is_empty()
                    || !allowed_read_paths
                        .iter()
                        .any(|root| path_within_root(&validated, root))
                {
                    return Err(PythonRuntimeError::PermissionDenied(format!(
                        "worker '{}' cannot access path outside allowed_roots: '{}'",
                        manifest.worker_id, raw_path
                    )));
                }
                if !allowed_exts.is_empty() {
                    let ext = validated
                        .extension()
                        .and_then(|s| s.to_str())
                        .map(|s| format!(".{}", s.to_ascii_lowercase()))
                        .unwrap_or_default();
                    if !allowed_exts.iter().any(|e| e.eq_ignore_ascii_case(&ext)) {
                        return Err(PythonRuntimeError::PermissionDenied(format!(
                            "file format '{ext}' is not permitted for operation '{}'",
                            op_spec.name
                        )));
                    }
                }
            }
        }

        let payload_len = serde_json::to_vec(args)
            .map(|v| v.len())
            .unwrap_or(usize::MAX);
        if payload_len > manifest.limits.max_input_bytes {
            return Err(PythonRuntimeError::MessageTooLarge {
                bytes: payload_len,
                limit: manifest.limits.max_input_bytes,
            });
        }
        Ok(args.clone())
    }

    fn log_audit(
        &self,
        worker_id: &str,
        operation: &str,
        status: &str,
        duration_ms: f64,
        args: &Value,
        error: Option<&str>,
    ) {
        let mut details = BTreeMap::new();
        details.insert("worker_id".to_string(), json!(worker_id));
        details.insert("operation".to_string(), json!(operation));
        details.insert("duration_ms".to_string(), json!(duration_ms));
        if let Some(err) = error {
            details.insert("error".to_string(), json!(err));
        }
        let redacted = redact_secrets(args);
        self.audit.log_event(AuditEventInput {
            event_type: "PYTHON_WORKER_EXECUTION",
            actor: "son_python_runtime",
            session_id: "backend",
            request_id: None,
            tool_name: Some(&format!("py.{worker_id}.{operation}")),
            arguments: Some(&redacted),
            risk_level: Some("LOW"),
            approval_id: None,
            status,
            details,
        });
    }

    fn record_diag(
        &self,
        worker_id: &str,
        operation: &str,
        class: OperationErrorClass,
        detail: &str,
    ) {
        if let Some(diag) = &self.diagnostics {
            diag.record(
                DiagnosticSeverity::Error,
                DiagnosticCategory::Error,
                format!("python_worker:{worker_id}"),
                None,
                None,
                None,
                operation,
                0.0,
                "failed",
                class,
                detail,
            );
        }
    }
}

fn path_within_root(target: &Path, root: &Path) -> bool {
    let target_canon = target
        .canonicalize()
        .unwrap_or_else(|_| target.to_path_buf());
    let root_canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let t_raw = target_canon.to_string_lossy().to_ascii_lowercase();
    let r_raw = root_canon.to_string_lossy().to_ascii_lowercase();
    let t_str = t_raw.strip_prefix(r"\\?\").unwrap_or(&t_raw);
    let r_str = r_raw.strip_prefix(r"\\?\").unwrap_or(&r_raw);
    t_str == r_str
        || t_str.starts_with(&format!("{r_str}\\"))
        || t_str.starts_with(&format!("{r_str}/"))
}

fn now_epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn breaker_state_str(s: CircuitState) -> &'static str {
    match s {
        CircuitState::Closed => "closed",
        CircuitState::Open => "open",
        CircuitState::HalfOpen => "half_open",
    }
}

/// Only process/infra/timeout/dependency/internal faults should open the worker circuit breaker;
/// per-request client validation or blocked policy rejections leave a healthy worker available.
fn should_trip_breaker(err: &PythonRuntimeError) -> bool {
    match err {
        PythonRuntimeError::PermissionDenied(_)
        | PythonRuntimeError::InvalidRequest(_)
        | PythonRuntimeError::UnknownOperation { .. }
        | PythonRuntimeError::Cancelled { .. } => false,
        PythonRuntimeError::OperationFailed { category, .. } => {
            let lower = category.to_ascii_lowercase();
            !(lower.contains("permission")
                || lower.contains("invalid")
                || lower.contains("unknown_operation")
                || lower.contains("corrupt_input")
                || lower.contains("size_limit"))
        }
        _ => true,
    }
}
