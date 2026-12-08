//! IPC sub-dispatcher for `python.*` managed Python extension actions (SON V4.7).
//!
//! Role in SON: Exposes runtime availability, worker status, bounded Start/Stop/Enable/Disable
//! lifecycle controls, offline dependency inspection, and SDK doc metadata strictly over Rust IPC.
//! WPF never spawns or configures Python interpreters directly.

use serde_json::{json, Value};
use son_core::SonOrchestrator;
use son_security::audit::AuditEventInput;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Dispatches `python.*` IPC requests to `orch.python_runtime`.
pub async fn dispatch_python_action(
    orch: &Arc<SonOrchestrator>,
    action: &str,
    payload: &Value,
    request_id: &str,
) -> Result<Value, String> {
    match action {
        "python.status" => {
            let snap = orch.python_runtime.snapshot_async().await;
            orch.python_runtime.sync_health(&orch.health);
            Ok(json!({
                "status": "SUCCESS",
                "snapshot": snap,
            }))
        }

        "python.refresh" => {
            let snap = orch.python_runtime.refresh_discovery();
            orch.python_runtime.sync_health(&orch.health);
            orch.sync_python_tool_states();
            Ok(json!({
                "status": "SUCCESS",
                "snapshot": snap,
            }))
        }

        "python.worker.start" => {
            let wid = require_worker_id(payload)?;
            let summary = orch
                .python_runtime
                .start_worker(wid)
                .await
                .map_err(|e| e.to_string())?;
            orch.python_runtime.sync_health(&orch.health);
            audit_worker_ctl(orch, "PYTHON_WORKER_STARTED", wid, request_id);
            Ok(json!({ "status": "SUCCESS", "worker": summary }))
        }

        "python.worker.stop" => {
            let wid = require_worker_id(payload)?;
            let summary = orch
                .python_runtime
                .stop_worker(wid)
                .await
                .map_err(|e| e.to_string())?;
            orch.python_runtime.sync_health(&orch.health);
            audit_worker_ctl(orch, "PYTHON_WORKER_STOPPED", wid, request_id);
            Ok(json!({ "status": "SUCCESS", "worker": summary }))
        }

        "python.worker.enable" | "python.worker.disable" => {
            let wid = require_worker_id(payload)?;
            let enabled = action == "python.worker.enable";
            let summary = orch
                .python_runtime
                .set_worker_enabled(wid, enabled)
                .await
                .map_err(|e| e.to_string())?;
            orch.python_runtime.sync_health(&orch.health);
            orch.sync_python_tool_states();
            audit_worker_ctl(
                orch,
                if enabled {
                    "PYTHON_WORKER_ENABLED"
                } else {
                    "PYTHON_WORKER_DISABLED"
                },
                wid,
                request_id,
            );
            Ok(json!({ "status": "SUCCESS", "worker": summary }))
        }

        "python.worker.inspect" => {
            let wid = require_worker_id(payload)?;
            let snap = orch.python_runtime.snapshot_async().await;
            let worker = snap
                .workers
                .into_iter()
                .find(|w| w.worker_id == wid)
                .ok_or_else(|| format!("Unknown Python worker '{wid}'"))?;
            let manifest = orch
                .python_runtime
                .manifests()
                .into_iter()
                .find(|m| m.worker_id == wid);
            let env_check = orch
                .python_runtime
                .check_worker_environment(wid)
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "worker": worker,
                "permissions": manifest.as_ref().map(|m| &m.permissions),
                "limits": manifest.as_ref().map(|m| &m.limits),
                "environment": env_check,
            }))
        }

        "python.env.check" => {
            let wid = payload.get("worker_id").and_then(|v| v.as_str());
            if let Some(worker_id) = wid.filter(|s| !s.trim().is_empty()) {
                let env_check = orch
                    .python_runtime
                    .check_worker_environment(worker_id.trim())
                    .map_err(|e| e.to_string())?;
                return Ok(json!({
                    "status": "SUCCESS",
                    "runtime": orch.python_runtime.runtime_info(),
                    "environment": env_check,
                }));
            }
            let rt = orch.python_runtime.runtime_info();
            let baseline = son_python_runtime::inspect_worker_dependencies(
                &rt,
                &[
                    "pypdf".to_string(),
                    "python-docx".to_string(),
                    "openpyxl".to_string(),
                    "numpy".to_string(),
                    "scikit-learn".to_string(),
                    "pytest".to_string(),
                    "ruff".to_string(),
                ],
            );
            Ok(json!({
                "status": "SUCCESS",
                "runtime": rt,
                "environment": baseline,
            }))
        }

        "python.docs.open" => {
            let root = &orch.config.paths.root_dir;
            let sdk_doc = root.join("docs").join("SON_V4_7_WORKER_SDK.md");
            let py_readme = orch.config.paths.python_dir.join("README.md");
            Ok(json!({
                "status": "SUCCESS",
                "sdk_doc_path": sdk_doc.display().to_string(),
                "python_readme_path": py_readme.display().to_string(),
            }))
        }

        "python.worker.invoke" => {
            let wid = require_worker_id(payload)?;
            let op = payload
                .get("operation")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "operation is required".to_string())?;
            let args = payload.get("args").cloned().unwrap_or_else(|| json!({}));
            let actor = payload
                .get("user_id")
                .and_then(|v| v.as_str())
                .unwrap_or("usr_primary");
            let session_id = payload
                .get("session_id")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);
            let approval_id = payload
                .get("approval_id")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);

            let sec_ctx = son_security::create_trusted_context(
                actor,
                "desktop",
                session_id.as_deref(),
                None,
                BTreeMap::new(),
                &orch.identity,
                &orch.sessions,
            )
            .map_err(|e| e.to_string())?;

            let exec_ctx = son_execution::ExecutionContext {
                security: sec_ctx,
                approval_id,
                allow_visual_fallback: false,
            };
            let tool_name = format!("py.{wid}.{op}");
            let outcome = orch.router.route(&tool_name, args, &exec_ctx).await;

            match outcome.status {
                son_execution::ExecutionStatus::Success => Ok(json!({
                    "status": "SUCCESS",
                    "worker_id": wid,
                    "operation": op,
                    "tool_name": tool_name,
                    "duration_ms": outcome.duration_ms,
                    "result": outcome.output,
                })),
                son_execution::ExecutionStatus::PendingApproval => Ok(json!({
                    "status": "PENDING_APPROVAL",
                    "approval_id": outcome.approval_id,
                    "tool_name": tool_name,
                    "message": outcome.error.unwrap_or_else(|| "Approval required.".to_string()),
                })),
                _ => Ok(json!({
                    "status": "ERROR",
                    "tool_name": tool_name,
                    "error": outcome.error.unwrap_or_else(|| "Python worker execution failed.".to_string()),
                })),
            }
        }

        _ => Err(format!("Unknown python IPC action: '{action}'")),
    }
}

fn require_worker_id(payload: &Value) -> Result<&str, String> {
    payload
        .get("worker_id")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "worker_id is required".to_string())
}

fn audit_worker_ctl(orch: &Arc<SonOrchestrator>, event: &str, wid: &str, req_id: &str) {
    let mut details = BTreeMap::new();
    details.insert("worker_id".to_string(), json!(wid));
    orch.audit.log_event(AuditEventInput {
        event_type: event,
        actor: "usr_primary",
        session_id: "",
        request_id: Some(req_id),
        tool_name: Some("python.worker.control"),
        arguments: Some(&json!({ "worker_id": wid })),
        risk_level: Some("LOW"),
        approval_id: None,
        status: "SUCCESS",
        details,
    });
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use son_config::SonConfig;
    use son_runtime::EventBus;
    use std::path::PathBuf;

    #[tokio::test]
    async fn python_worker_e2e_executes_real_document_worker_and_enforces_sandbox() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = SonConfig::load_from_root(dir.path()).unwrap();

        // Point python_dir + python_runtime directly at repo's real managed uv environment + workers!
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..");
        let real_python_dir = repo_root.join("python");
        if !real_python_dir.join("workers").is_dir() {
            return;
        }
        cfg.paths.python_dir = real_python_dir.clone();
        cfg.python.enabled = true;

        let orch = SonOrchestrator::bootstrap(Arc::new(cfg), Arc::new(EventBus::new(32))).unwrap();
        let snap = orch.python_runtime.snapshot();
        assert!(
            snap.runtime.available,
            "Python venv must be discovered: {:?}",
            snap.runtime
        );

        // Create sample workspace document cleanly inside allowed workspace/data root
        let doc_path = dir.path().join("data").join("v51_test_doc.md");
        std::fs::create_dir_all(doc_path.parent().unwrap()).unwrap();
        std::fs::write(
            &doc_path,
            "# SON V5.1 Validation\n\nReal Python worker subprocess extraction works end-to-end.\nSecurity policy and Job Object sandbox verified.\n",
        )
        .unwrap();

        // 1. Real E2E invocation via SecurityPolicyEngine -> ExecutionRouter -> PythonRuntimeManager -> document_worker.py
        let t0 = std::time::Instant::now();
        let ok_resp = dispatch_python_action(
            &orch,
            "python.worker.invoke",
            &json!({
                "worker_id": "document_worker",
                "operation": "extract_structured_summary",
                "args": { "path": doc_path.to_string_lossy(), "max_sentences": 4 },
                "user_id": "usr_primary"
            }),
            "req_py_e2e_1",
        )
        .await
        .unwrap();
        let cold_ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(ok_resp["status"], json!("SUCCESS"), "got: {ok_resp}");
        assert!(ok_resp["result"]["sha256"]
            .as_str()
            .is_some_and(|s| s.len() == 64));

        // 2. Reject path traversal escape outside allowed workspace/data roots cleanly!
        let escape_resp = dispatch_python_action(
            &orch,
            "python.worker.invoke",
            &json!({
                "worker_id": "document_worker",
                "operation": "extract_text",
                "args": { "path": "C:\\Windows\\System32\\drivers\\etc\\hosts" },
                "user_id": "usr_primary"
            }),
            "req_py_e2e_escape",
        )
        .await
        .unwrap();
        assert_eq!(escape_resp["status"], json!("ERROR"));

        // 3. Reject arbitrary Python code execution attempt!
        let exec_resp = dispatch_python_action(
            &orch,
            "python.worker.invoke",
            &json!({
                "worker_id": "document_worker",
                "operation": "exec",
                "args": { "code": "import os" },
                "user_id": "usr_primary"
            }),
            "req_py_e2e_exec",
        )
        .await
        .unwrap();
        assert_eq!(exec_resp["status"], json!("ERROR"));

        // Measure peak RSS reported after real invocation and clean worker stop
        let snap_after = orch.python_runtime.snapshot_async().await;
        let doc_worker = snap_after
            .workers
            .iter()
            .find(|w| w.worker_id == "document_worker")
            .unwrap();
        assert!(doc_worker.total_executions >= 1);
        println!(
            "PYTHON_WORKER_E2E_METRICS: cold_ms={cold_ms:.1} peak_rss_mb={:.1} pid={:?}",
            doc_worker.peak_rss_mb, doc_worker.pid
        );

        // Cleanly stop spawned Python worker process before tempdir drop
        let _ = orch.python_runtime.stop_worker("document_worker").await;
    }
}
