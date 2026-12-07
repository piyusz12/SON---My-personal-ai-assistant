//! IPC sub-dispatcher for `workflow.*` durable workflow actions.
//!
//! Role in SON: Invoked by `ProtocolDispatcher::route_action` to create, plan, list,
//! inspect, approve/reject, pause/resume, cancel, retry, and stream events for `orch.workflow`.
//! Invariants:
//! - Enforces `CURRENT_PLAN_SCHEMA_VERSION`, `MAX_OBJECTIVE_BYTES` (16 KiB), and `MAX_ID_LEN` (128).
//! - Authorizes actors through `orch.identity` + `orch.policy` for state-mutating operations.
//! - Supports optional `auto_plan` / `auto_execute` / `wait` orchestration flags.

use serde_json::{json, Value};
use son_core::SonOrchestrator;
use son_workflow::{compute_progress, WorkflowPlan, WorkflowState, CURRENT_PLAN_SCHEMA_VERSION};
use std::sync::Arc;

const MAX_OBJECTIVE_BYTES: usize = 16_384;
const MAX_ID_LEN: usize = 128;

/// Dispatches `workflow.*` IPC actions to `orch.workflow`.
pub async fn dispatch_workflow_action(
    orch: &Arc<SonOrchestrator>,
    action: &str,
    payload: &Value,
    request_id: &str,
) -> Result<Value, String> {
    // Reject mismatched workflow schema versions before parsing action-specific fields.
    if let Some(ver) = payload.get("schema_version").and_then(|v| v.as_str()) {
        if ver != CURRENT_PLAN_SCHEMA_VERSION {
            return Err(format!(
                "Unsupported workflow IPC schema_version '{ver}' (expected '{CURRENT_PLAN_SCHEMA_VERSION}')."
            ));
        }
    }

    match action {
        "workflow.create" => {
            let objective = str_field(payload, "objective")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "objective is required".to_string())?;
            if objective.len() > MAX_OBJECTIVE_BYTES {
                return Err(format!(
                    "objective exceeds maximum length ({} > {MAX_OBJECTIVE_BYTES} bytes).",
                    objective.len()
                ));
            }

            let raw_user = str_field(payload, "user_id").unwrap_or("usr_primary");
            let user_id = orch
                .identity
                .resolve_user_id(raw_user)
                .unwrap_or_else(|| raw_user.to_string());
            let session_id =
                resolve_or_create_session(orch, &user_id, str_field(payload, "session_id"))?;

            let rec = orch
                .workflow
                .create_workflow(objective, &user_id, &session_id)
                .map_err(|e| e.to_string())?;

            let auto_plan = payload
                .get("auto_plan")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let auto_execute = payload
                .get("auto_execute")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            // Optionally chain planning and execution in one IPC call when auto_plan/auto_execute are set.
            if auto_plan {
                let preferred_model = str_field(payload, "preferred_model");
                let detail = orch
                    .workflow
                    .plan_workflow(&rec.workflow_id, None, preferred_model, &user_id, false)
                    .await
                    .map_err(|e| e.to_string())?;
                if auto_execute && detail.workflow.state == WorkflowState::Ready {
                    let wait = payload
                        .get("wait")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if wait {
                        let done = orch
                            .workflow
                            .execute_workflow_blocking(&rec.workflow_id)
                            .await
                            .map_err(|e| e.to_string())?;
                        return Ok(detail_payload("SUCCESS", &done, request_id));
                    }
                    orch.workflow
                        .spawn_execution(&rec.workflow_id)
                        .map_err(|e| e.to_string())?;
                }
                let latest = orch
                    .workflow
                    .get_workflow(&rec.workflow_id)
                    .map_err(|e| e.to_string())?;
                return Ok(detail_payload("SUCCESS", &latest, request_id));
            }

            Ok(json!({
                "status": "SUCCESS",
                "schema_version": CURRENT_PLAN_SCHEMA_VERSION,
                "request_id": request_id,
                "workflow": rec,
            }))
        }

        "workflow.plan" => {
            let wf_id = required_id(payload, "workflow_id")?;
            let actor = resolve_authorized_actor(orch, payload)?;
            let preferred_model = str_field(payload, "preferred_model");
            let is_revision = payload
                .get("is_revision")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            let override_plan: Option<WorkflowPlan> = match payload.get("plan") {
                Some(v) if !v.is_null() => Some(
                    serde_json::from_value(v.clone())
                        .map_err(|e| format!("Invalid plan JSON schema: {e}"))?,
                ),
                _ => None,
            };

            let detail = orch
                .workflow
                .plan_workflow(wf_id, override_plan, preferred_model, &actor, is_revision)
                .await
                .map_err(|e| e.to_string())?;

            let auto_execute = payload
                .get("auto_execute")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if auto_execute && detail.workflow.state == WorkflowState::Ready {
                let wait = payload
                    .get("wait")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if wait {
                    let done = orch
                        .workflow
                        .execute_workflow_blocking(wf_id)
                        .await
                        .map_err(|e| e.to_string())?;
                    return Ok(detail_payload("SUCCESS", &done, request_id));
                }
                orch.workflow
                    .spawn_execution(wf_id)
                    .map_err(|e| e.to_string())?;
            }

            let latest = orch
                .workflow
                .get_workflow(wf_id)
                .map_err(|e| e.to_string())?;
            Ok(detail_payload("SUCCESS", &latest, request_id))
        }

        "workflow.list" => {
            let state_filter = str_field(payload, "state").and_then(WorkflowState::parse);
            let limit = payload
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(50)
                .clamp(1, 100) as usize;
            let items = orch
                .workflow
                .list_workflows(state_filter, limit)
                .map_err(|e| e.to_string())?;

            let mut enriched = Vec::with_capacity(items.len());
            for wf in items {
                let detail = orch.workflow.get_workflow(&wf.workflow_id).ok();
                let progress = detail
                    .as_ref()
                    .map(|d| d.progress.clone())
                    .unwrap_or_else(|| compute_progress(&[]));
                let pending_approvals = detail
                    .as_ref()
                    .map(|d| d.approvals.iter().filter(|a| a.status == "PENDING").count())
                    .unwrap_or(0);
                enriched.push(json!({
                    "workflow": wf,
                    "progress": progress,
                    "pending_approvals": pending_approvals,
                }));
            }

            Ok(json!({
                "status": "SUCCESS",
                "schema_version": CURRENT_PLAN_SCHEMA_VERSION,
                "request_id": request_id,
                "count": enriched.len(),
                "workflows": enriched,
                "telemetry": orch.workflow.telemetry_snapshot(),
            }))
        }

        "workflow.get" => {
            let wf_id = required_id(payload, "workflow_id")?;
            let detail = orch
                .workflow
                .get_workflow(wf_id)
                .map_err(|e| e.to_string())?;
            Ok(detail_payload("SUCCESS", &detail, request_id))
        }

        "workflow.approve" => {
            let wf_id = required_id(payload, "workflow_id")?;
            let appr_id = required_id(payload, "approval_id")?;
            let actor = resolve_authorized_actor(orch, payload)?;
            let session_id = str_field(payload, "session_id");
            let detail = orch
                .workflow
                .approve_step(wf_id, appr_id, &actor, session_id)
                .map_err(|e| e.to_string())?;

            let auto_resume = payload
                .get("auto_resume")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            if auto_resume && detail.workflow.state == WorkflowState::Ready {
                let wait = payload
                    .get("wait")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if wait {
                    let done = orch
                        .workflow
                        .execute_workflow_blocking(wf_id)
                        .await
                        .map_err(|e| e.to_string())?;
                    return Ok(detail_payload("APPROVED", &done, request_id));
                }
                orch.workflow
                    .spawn_execution(wf_id)
                    .map_err(|e| e.to_string())?;
            }

            let latest = orch
                .workflow
                .get_workflow(wf_id)
                .map_err(|e| e.to_string())?;
            Ok(detail_payload("APPROVED", &latest, request_id))
        }

        "workflow.reject" => {
            let wf_id = required_id(payload, "workflow_id")?;
            let appr_id = required_id(payload, "approval_id")?;
            let actor = resolve_authorized_actor(orch, payload)?;
            let reason = str_field(payload, "reason");
            let detail = orch
                .workflow
                .reject_step(wf_id, appr_id, &actor, reason)
                .map_err(|e| e.to_string())?;
            Ok(detail_payload("REJECTED", &detail, request_id))
        }

        "workflow.pause" => {
            let wf_id = required_id(payload, "workflow_id")?;
            let actor = resolve_authorized_actor(orch, payload)?;
            let detail = orch
                .workflow
                .pause_workflow(wf_id, &actor)
                .map_err(|e| e.to_string())?;
            Ok(detail_payload("PAUSED", &detail, request_id))
        }

        "workflow.resume" => {
            let wf_id = required_id(payload, "workflow_id")?;
            let actor = resolve_authorized_actor(orch, payload)?;
            let wait = payload
                .get("wait")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let detail = orch
                .workflow
                .resume_workflow(wf_id, &actor, wait)
                .await
                .map_err(|e| e.to_string())?;
            Ok(detail_payload("RESUMED", &detail, request_id))
        }

        "workflow.cancel" => {
            let wf_id = required_id(payload, "workflow_id")?;
            let actor = resolve_authorized_actor(orch, payload)?;
            let detail = orch
                .workflow
                .cancel_workflow(wf_id, &actor)
                .map_err(|e| e.to_string())?;
            Ok(detail_payload("CANCELLED", &detail, request_id))
        }

        "workflow.retry_step" => {
            let wf_id = required_id(payload, "workflow_id")?;
            let step_id = required_id(payload, "step_id")?;
            let actor = resolve_authorized_actor(orch, payload)?;
            let detail = orch
                .workflow
                .retry_step(wf_id, step_id, &actor)
                .map_err(|e| e.to_string())?;

            let auto_resume = payload
                .get("auto_resume")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if auto_resume && detail.workflow.state == WorkflowState::Ready {
                let wait = payload
                    .get("wait")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if wait {
                    let done = orch
                        .workflow
                        .execute_workflow_blocking(wf_id)
                        .await
                        .map_err(|e| e.to_string())?;
                    return Ok(detail_payload("RETRY_QUEUED", &done, request_id));
                }
                orch.workflow
                    .spawn_execution(wf_id)
                    .map_err(|e| e.to_string())?;
            }

            let latest = orch
                .workflow
                .get_workflow(wf_id)
                .map_err(|e| e.to_string())?;
            Ok(detail_payload("RETRY_QUEUED", &latest, request_id))
        }

        "workflow.get_events" => {
            let wf_id = required_id(payload, "workflow_id")?;
            let since_seq = payload
                .get("since_seq")
                .and_then(|v| v.as_i64())
                .unwrap_or(0)
                .max(0);
            let limit = payload
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(200)
                .clamp(1, 500) as usize;
            let events = orch
                .workflow
                .get_events(wf_id, since_seq, limit)
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "schema_version": CURRENT_PLAN_SCHEMA_VERSION,
                "request_id": request_id,
                "workflow_id": wf_id,
                "events": events,
                "count": events.len(),
            }))
        }

        "workflow.telemetry" => Ok(json!({
            "status": "SUCCESS",
            "schema_version": CURRENT_PLAN_SCHEMA_VERSION,
            "request_id": request_id,
            "telemetry": orch.workflow.telemetry_snapshot(),
            "gpu": orch.gpu.snapshot(),
        })),

        _ => Err(format!("Unknown workflow IPC action: '{action}'")),
    }
}

/// Formats a `WorkflowDetail` into the standard versioned workflow IPC response object.
fn detail_payload(status: &str, detail: &son_workflow::WorkflowDetail, request_id: &str) -> Value {
    json!({
        "status": status,
        "schema_version": CURRENT_PLAN_SCHEMA_VERSION,
        "request_id": request_id,
        "workflow": detail.workflow,
        "steps": detail.steps,
        "approvals": detail.approvals,
        "latest_checkpoint": detail.latest_checkpoint,
        "progress": detail.progress,
    })
}

fn str_field<'a>(val: &'a Value, key: &str) -> Option<&'a str> {
    val.get(key).and_then(|v| v.as_str())
}

/// Extracts and length-checks a required workflow/step/approval ID from `val`.
fn required_id<'a>(val: &'a Value, key: &str) -> Result<&'a str, String> {
    let raw = str_field(val, key)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{key} is required"))?;
    if raw.len() > MAX_ID_LEN {
        return Err(format!("{key} exceeds max length ({MAX_ID_LEN})."));
    }
    Ok(raw)
}

/// Resolves the canonical actor ID and enforces policy authorization for workflow mutations.
fn resolve_authorized_actor(orch: &SonOrchestrator, payload: &Value) -> Result<String, String> {
    let raw = str_field(payload, "decision_by")
        .or_else(|| str_field(payload, "actor"))
        .or_else(|| str_field(payload, "user_id"))
        .unwrap_or("usr_primary");
    let canon = orch
        .identity
        .resolve_user_id(raw)
        .unwrap_or_else(|| raw.to_string());
    if !orch.policy.is_user_authorized(&canon, "") {
        return Err(format!(
            "Unauthorized actor '{canon}' for workflow operation."
        ));
    }
    Ok(canon)
}

/// Attaches to an existing session ID or creates a new desktop session when none is provided.
fn resolve_or_create_session(
    orch: &SonOrchestrator,
    user_id: &str,
    requested: Option<&str>,
) -> Result<String, String> {
    match requested.map(str::trim).filter(|s| !s.is_empty()) {
        Some(sid) => {
            let rec = orch
                .sessions
                .ensure_session(sid, user_id, "desktop", &orch.identity)?;
            Ok(rec.session_id)
        }
        None => {
            let rec = orch.sessions.create_session(
                user_id,
                "desktop",
                None,
                &orch.identity,
                Some(&orch.audit),
            )?;
            Ok(rec.session_id)
        }
    }
}
