//! Managed Python child worker process lifecycle, framing channel, and crash isolation.
//!
//! Tracks each worker through all V4.7 lifecycle states (`Discovered` -> `Available` ->
//! `Starting` -> `Ready` <-> `Busy` -> `Stopping` -> `Stopped` / `Failed` / `Disabled`),
//! isolates child process trees inside a `son_windows::WinJobObject`, strips parent secrets,
//! captures `stderr` diagnostics in a scrubbed ring buffer, and enforces handshake + deadlines.

use crate::error::PythonRuntimeError;
use crate::manifest::WorkerManifest;
use crate::protocol::{
    read_framed_response, write_framed_json, WorkerBudgetPayload, WorkerExecutionStatus,
    WorkerPermissionsPayload, WorkerRequest, WorkerResponse, PROTOCOL_VERSION,
};
use crate::runtime_discovery::{apply_clean_python_env, PythonRuntimeInfo};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use son_telemetry::scrub_sensitive_text;
use son_windows::{JobObjectLimits, WinJobObject};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::{Command as StdCommand, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio_util::sync::CancellationToken;

const STDERR_RING_CAP: usize = 64;
const HANDSHAKE_TIMEOUT_MS: u64 = 5_000;
const SHUTDOWN_GRACE_MS: u64 = 350;

/// Phase 3 worker lifecycle state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerLifecycleState {
    Discovered,
    Available,
    Starting,
    Ready,
    Busy,
    Stopping,
    Stopped,
    Failed,
    Disabled,
}

impl WorkerLifecycleState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Discovered => "discovered",
            Self::Available => "available",
            Self::Starting => "starting",
            Self::Ready => "ready",
            Self::Busy => "busy",
            Self::Stopping => "stopping",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
            Self::Disabled => "disabled",
        }
    }
}

/// Active OS child process handle and private stdin/stdout framing channel for a Python worker.
pub struct LiveWorkerProcess {
    pub worker_id: String,
    pub pid: u32,
    pub started_at: Instant,
    pub last_used: Instant,
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    job_object: Option<WinJobObject>,
    stderr_lines: Arc<Mutex<VecDeque<String>>>,
    pub python_version: String,
    pub declared_dependencies: Value,
    pub peak_rss_mb: f64,
}

impl std::fmt::Debug for LiveWorkerProcess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveWorkerProcess")
            .field("worker_id", &self.worker_id)
            .field("pid", &self.pid)
            .field("python_version", &self.python_version)
            .field("peak_rss_mb", &self.peak_rss_mb)
            .finish()
    }
}

impl LiveWorkerProcess {
    /// Spawns the worker process with secret-free env, Job Object containment, and completes `__handshake__`.
    pub async fn spawn_and_handshake(
        runtime: &PythonRuntimeInfo,
        manifest: &WorkerManifest,
        resolved_roots: &[String],
        resolved_write_roots: &[String],
        worker_temp_dir: &Path,
    ) -> Result<Self, PythonRuntimeError> {
        let exe = runtime
            .executable_path
            .as_ref()
            .ok_or_else(|| PythonRuntimeError::RuntimeUnavailable(runtime.reason.clone()))?;
        let _ = std::fs::create_dir_all(worker_temp_dir);

        // Construct sanitized environment first via `std::process::Command`, then convert to Tokio.
        let mut std_cmd = StdCommand::new(exe);
        apply_clean_python_env(&mut std_cmd, exe.parent(), Some(worker_temp_dir));
        std_cmd.current_dir(&manifest.worker_dir);
        std_cmd.env("SON_WORKER_ID", &manifest.worker_id);
        std_cmd.env("SON_PROTOCOL_VERSION", PROTOCOL_VERSION);
        std_cmd.env(
            "SON_ALLOW_NETWORK",
            if manifest.permissions.allow_network {
                "1"
            } else {
                "0"
            },
        );
        std_cmd.env(
            "SON_MAX_INPUT_BYTES",
            manifest.limits.max_input_bytes.to_string(),
        );
        std_cmd.env(
            "SON_MAX_OUTPUT_BYTES",
            manifest.limits.max_output_bytes.to_string(),
        );
        // `-I` isolates from user site-packages & foreign PYTHONPATH; `-B` disables `.pyc` clutter.
        std_cmd.args(["-I", "-B"]);
        std_cmd.arg(&manifest.resolved_entrypoint);
        std_cmd.stdin(Stdio::piped());
        std_cmd.stdout(Stdio::piped());
        std_cmd.stderr(Stdio::piped());

        let mut cmd = Command::from(std_cmd);
        // Ensure child does not survive dropped Tokio handle even if Job Object creation were skipped.
        cmd.kill_on_drop(true);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|e| PythonRuntimeError::WorkerCrashed {
            worker_id: manifest.worker_id.clone(),
            detail: format!("failed to spawn '{}': {e}", exe.display()),
        })?;

        let pid = child.id().unwrap_or(0);

        // Apply Windows Job Object memory + process-tree limits immediately after spawn.
        let job_object = if pid > 0 {
            let active_limit = if manifest.permissions.allow_subprocess {
                Some(8)
            } else if runtime.is_venv {
                // Virtualenv trampoline launchers on Windows hold 2 active processes (launcher + python.exe).
                Some(2)
            } else {
                Some(1)
            };
            match WinJobObject::create(JobObjectLimits {
                kill_on_job_close: true,
                memory_limit_mb: Some(manifest.limits.memory_budget_mb),
                active_process_limit: active_limit,
            }) {
                Ok(job) => {
                    if let Err(e) = job.assign_pid(pid) {
                        tracing::warn!(
                            worker_id = %manifest.worker_id,
                            pid,
                            error = %e,
                            "WinJobObject assign_pid warning; continuing with kill_on_drop"
                        );
                        None
                    } else {
                        Some(job)
                    }
                }
                Err(e) => {
                    tracing::warn!(
                        worker_id = %manifest.worker_id,
                        error = %e,
                        "WinJobObject create warning; continuing with kill_on_drop"
                    );
                    None
                }
            }
        } else {
            None
        };

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| PythonRuntimeError::WorkerCrashed {
                worker_id: manifest.worker_id.clone(),
                detail: "missing piped stdin handle".to_string(),
            })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| PythonRuntimeError::WorkerCrashed {
                worker_id: manifest.worker_id.clone(),
                detail: "missing piped stdout handle".to_string(),
            })?;
        let stderr_lines = Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_RING_CAP)));
        if let Some(stderr) = child.stderr.take() {
            let ring = Arc::clone(&stderr_lines);
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    let clean = scrub_sensitive_text(&line);
                    let mut guard = ring.lock();
                    if guard.len() >= STDERR_RING_CAP {
                        guard.pop_front();
                    }
                    guard.push_back(clean);
                }
            });
        }

        let mut proc_handle = Self {
            worker_id: manifest.worker_id.clone(),
            pid,
            started_at: Instant::now(),
            last_used: Instant::now(),
            child,
            stdin,
            stdout: BufReader::new(stdout),
            job_object,
            stderr_lines,
            python_version: runtime
                .version_string
                .clone()
                .unwrap_or_else(|| "unknown".to_string()),
            declared_dependencies: Value::Null,
            peak_rss_mb: 0.0,
        };

        let hs_req = WorkerRequest {
            protocol_version: PROTOCOL_VERSION.to_string(),
            request_id: format!("hs_{}", uuid::Uuid::new_v4().simple()),
            worker_id: manifest.worker_id.clone(),
            operation: "__handshake__".to_string(),
            correlation_id: "startup_handshake".to_string(),
            deadline_ms: HANDSHAKE_TIMEOUT_MS,
            arguments: json!({
                "worker_version": manifest.version,
                "required_packages": manifest.required_packages,
            }),
            resource_budget: WorkerBudgetPayload {
                max_output_bytes: manifest.limits.max_output_bytes,
                memory_budget_mb: manifest.limits.memory_budget_mb,
                max_duration_ms: HANDSHAKE_TIMEOUT_MS,
                vram_budget_mb: manifest.limits.vram_budget_mb,
            },
            capability_permissions: WorkerPermissionsPayload {
                allowed_roots: resolved_roots.to_vec(),
                allowed_write_roots: resolved_write_roots.to_vec(),
                allowed_file_formats: manifest.permissions.allowed_file_formats.clone(),
                allow_network: manifest.permissions.allow_network,
                allow_subprocess: manifest.permissions.allow_subprocess,
                required_models: manifest.permissions.required_models.clone(),
            },
        };

        let hs_resp = match proc_handle
            .send_and_receive(
                &hs_req,
                manifest.limits.max_input_bytes,
                manifest.limits.max_output_bytes,
                Duration::from_millis(HANDSHAKE_TIMEOUT_MS),
                &CancellationToken::new(),
            )
            .await
        {
            Ok(resp) => resp,
            Err(e) => {
                proc_handle.force_terminate().await;
                return Err(e);
            }
        };

        if hs_resp.status != WorkerExecutionStatus::Ok {
            proc_handle.force_terminate().await;
            let cat = hs_resp
                .error_category
                .unwrap_or_else(|| "handshake_failed".to_string());
            let msg = hs_resp
                .error_message
                .unwrap_or_else(|| "worker handshake rejected".to_string());
            return Err(PythonRuntimeError::OperationFailed {
                operation: "__handshake__".to_string(),
                category: cat,
                message: msg,
            });
        }

        if let Some(res) = hs_resp.result {
            if let Some(ver) = res.get("python_version").and_then(|v| v.as_str()) {
                proc_handle.python_version = ver.to_string();
            }
            if let Some(deps) = res.get("dependencies") {
                proc_handle.declared_dependencies = deps.clone();
            }
        }
        Ok(proc_handle)
    }

    /// Checks non-blockingly whether the worker child process is still alive in OS state.
    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Collects the scrubbed stderr tail for crash diagnostics.
    pub fn stderr_tail(&self) -> String {
        let guard = self.stderr_lines.lock();
        guard.iter().cloned().collect::<Vec<_>>().join(" | ")
    }

    /// Sends one framed request and awaits its correlated response under deadline + cancellation.
    pub async fn send_and_receive(
        &mut self,
        request: &WorkerRequest,
        max_input_bytes: usize,
        max_output_bytes: usize,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<WorkerResponse, PythonRuntimeError> {
        write_framed_json(&mut self.stdin, request, max_input_bytes).await?;

        let read_fut = read_framed_response(
            &mut self.stdout,
            &self.worker_id,
            &request.request_id,
            max_output_bytes,
        );

        let resp = tokio::select! {
            _ = cancel.cancelled() => {
                return Err(PythonRuntimeError::Cancelled {
                    worker_id: self.worker_id.clone(),
                });
            }
            timed = tokio::time::timeout(timeout, read_fut) => {
                match timed {
                    Ok(Ok(r)) => r,
                    Ok(Err(PythonRuntimeError::Io(io_err))) => {
                        let tail = self.stderr_tail();
                        let exit = self.child.try_wait().ok().flatten().map(|s| s.to_string()).unwrap_or_else(|| "eof".to_string());
                        let detail = if tail.is_empty() {
                            format!("pipe I/O failed ({exit}): {io_err}")
                        } else {
                            format!("pipe I/O failed ({exit}): {io_err}; stderr: {tail}")
                        };
                        return Err(PythonRuntimeError::WorkerCrashed {
                            worker_id: self.worker_id.clone(),
                            detail,
                        });
                    }
                    Ok(Err(other)) => return Err(other),
                    Err(_) => {
                        return Err(PythonRuntimeError::Timeout {
                            worker_id: self.worker_id.clone(),
                            timeout_ms: timeout.as_millis() as u64,
                        });
                    }
                }
            }
        };

        self.last_used = Instant::now();
        if let Some(rss) = resp.metadata.get("rss_mb").and_then(|v| v.as_f64()) {
            if rss > self.peak_rss_mb {
                self.peak_rss_mb = rss;
            }
        }
        Ok(resp)
    }

    /// Sends a cooperative `__shutdown__` frame, waits briefly for clean exit, then enforces Job termination.
    pub async fn shutdown_gracefully(&mut self) {
        let req = WorkerRequest {
            protocol_version: PROTOCOL_VERSION.to_string(),
            request_id: format!("sd_{}", uuid::Uuid::new_v4().simple()),
            worker_id: self.worker_id.clone(),
            operation: "__shutdown__".to_string(),
            correlation_id: "shutdown".to_string(),
            deadline_ms: SHUTDOWN_GRACE_MS,
            arguments: json!({}),
            resource_budget: WorkerBudgetPayload {
                max_output_bytes: 65_536,
                memory_budget_mb: 128,
                max_duration_ms: SHUTDOWN_GRACE_MS,
                vram_budget_mb: 0,
            },
            capability_permissions: WorkerPermissionsPayload {
                allowed_roots: Vec::new(),
                allowed_write_roots: Vec::new(),
                allowed_file_formats: Vec::new(),
                allow_network: false,
                allow_subprocess: false,
                required_models: Vec::new(),
            },
        };
        let _ = write_framed_json(&mut self.stdin, &req, 65_536).await;
        let _ =
            tokio::time::timeout(Duration::from_millis(SHUTDOWN_GRACE_MS), self.child.wait()).await;
        self.force_terminate().await;
    }

    /// Immediately terminates the worker process tree via Job Object + `child.kill()`.
    pub async fn force_terminate(&mut self) {
        if let Some(job) = &self.job_object {
            job.terminate_all(1);
        }
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
        self.job_object = None;
    }
}

/// Resolves worker script parent directory when locating `python/` cleanly alongside binaries.
pub fn resolve_workers_root(config_python_dir: &Path) -> PathBuf {
    let direct = config_python_dir.join("workers");
    if direct.is_dir() {
        return direct;
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let nearby = parent.join("python").join("workers");
            if nearby.is_dir() {
                return nearby;
            }
        }
    }
    let repo_workers = PathBuf::from(r"C:\AI\SON\python\workers");
    if repo_workers.is_dir() {
        return repo_workers;
    }
    direct
}
