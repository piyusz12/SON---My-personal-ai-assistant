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
