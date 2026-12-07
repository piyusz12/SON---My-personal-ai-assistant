//! IPC sub-dispatcher for `routine.*` and `automation.*` actions.
//!
//! Role in SON: Invoked by `ProtocolDispatcher::route_action` to manage scheduled routines,
//! run history, approval/rejection gates, global pause/resume, and notification preferences
//! on `orch.automation`.
//! Invariants:
//! - Validates `schema_version` against `CURRENT_ROUTINE_SCHEMA_VERSION` when supplied.
//! - Resolves and authorizes the caller actor via `orch.identity` + `orch.policy` before execution.
//! - Enforces bounded ID/reason lengths and tokio timeouts on synchronous run/approve operations.

use serde_json::{json, Value};
use son_automation::{
    CreateRoutineRequest, NotificationPreferences, UpdateRoutineRequest,
    CURRENT_ROUTINE_SCHEMA_VERSION,
};
use son_core::SonOrchestrator;
use son_security::audit::AuditEventInput;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

const MAX_ID_LEN: usize = 128;
const MAX_REASON_LEN: usize = 512;

/// Dispatches `routine.*` and `automation.*` IPC envelopes against `orch.automation`.
pub async fn dispatch_automation_action(
    orch: &Arc<SonOrchestrator>,
    action: &str,
    payload: &Value,
    request_id: &str,
) -> Result<Value, String> {
    // Reject mismatched client schema versions early so payload parsing cannot silently drift.
    if let Some(ver) = payload.get("schema_version").and_then(|v| v.as_str()) {
        if ver != CURRENT_ROUTINE_SCHEMA_VERSION {
            return Err(format!(
                "Unsupported routine IPC schema_version '{ver}' (expected '{CURRENT_ROUTINE_SCHEMA_VERSION}')."
            ));
        }
    }

    let actor = resolve_authorized_actor(orch, payload)?;
    let correlation_id = format!("corr_{request_id}");

    match action {
        "routine.create" => {
            let raw_req = payload.get("routine").unwrap_or(payload);
            let mut req: CreateRoutineRequest = serde_json::from_value(raw_req.clone())
                .map_err(|e| format!("Invalid routine specification: {e}"))?;
            // Always bind routine ownership to the verified IPC actor rather than trusting client JSON.
            req.user_id = actor.clone();
            let rec = orch
                .automation
                .create_routine(req)
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "routine": rec,
            }))
        }

        "routine.update" => {
            let routine_id = required_id(payload, "routine_id")?;
            let raw_upd = payload.get("patch").unwrap_or(payload);
            let upd: UpdateRoutineRequest = serde_json::from_value(raw_upd.clone())
                .map_err(|e| format!("Invalid routine update payload: {e}"))?;
            let rec = orch
                .automation
                .update_routine(routine_id, upd, &actor)
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "routine": rec,
            }))
        }

        "routine.delete" => {
            let routine_id = required_id(payload, "routine_id")?;
            let deleted = orch
                .automation
                .delete_routine(routine_id, &actor)
                .map_err(|e| e.to_string())?;
            log_audit(
                orch,
                "ROUTINE_DELETED",
                &actor,
                request_id,
                routine_id,
                "LOW",
                "SUCCESS",
            );
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "routine_id": routine_id,
                "deleted": deleted,
            }))
        }

        "routine.enable" => {
            let routine_id = required_id(payload, "routine_id")?;
            let rec = orch
                .automation
                .enable_routine(routine_id, &actor)
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "routine": rec,
            }))
        }

        "routine.disable" => {
            let routine_id = required_id(payload, "routine_id")?;
            let rec = orch
                .automation
                .disable_routine(routine_id, &actor)
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "routine": rec,
            }))
        }

        "routine.pause" => {
            let routine_id = required_id(payload, "routine_id")?;
            let rec = orch
                .automation
                .pause_routine(routine_id, &actor)
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "routine": rec,
            }))
        }

        "routine.resume" => {
            let routine_id = required_id(payload, "routine_id")?;
            let rec = orch
                .automation
                .resume_routine(routine_id, &actor)
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "routine": rec,
            }))
        }

        "routine.duplicate" => {
            let routine_id = required_id(payload, "routine_id")?;
            let rec = orch
                .automation
                .duplicate_routine(routine_id, &actor)
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "routine": rec,
            }))
        }

        "routine.run_now" => {
            let routine_id = required_id(payload, "routine_id")?;
            let wait = payload
                .get("wait")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let run_override = payload.get("payload").cloned();
            // Wait-mode blocks up to 90s for completion; fire-and-forget uses a 15s enqueue timeout.
            let timeout_secs = if wait { 90 } else { 15 };
            let fut = orch
                .automation
                .run_now(routine_id, &actor, run_override, wait);
            let run = tokio::time::timeout(Duration::from_secs(timeout_secs), fut)
                .await
                .map_err(|_| format!("routine.run_now timed out after {timeout_secs}s"))?
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "run": run,
            }))
        }

        "routine.list" => {
            let routines = orch.automation.list_routines().map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "count": routines.len(),
                "routines": routines,
            }))
        }

        "routine.get" => {
            let routine_id = required_id(payload, "routine_id")?;
            let detail = orch
                .automation
                .get_routine_detail(routine_id)
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "detail": detail,
            }))
        }

        "routine.get_runs" => {
            let routine_id = str_field(payload, "routine_id")
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let limit = payload
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(40)
                .clamp(1, 200) as usize;
            let runs = match routine_id {
                Some(rid) => orch
                    .automation
                    .store
                    .list_runs_for_routine(rid, limit)
                    .map_err(|e| e.to_string())?,
                None => orch
                    .automation
                    .store
                    .list_recent_runs(limit)
                    .map_err(|e| e.to_string())?,
            };
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "count": runs.len(),
                "runs": runs,
            }))
        }

        "routine.get_events" => {
            let routine_id = required_id(payload, "routine_id")?;
            let since_id = payload
                .get("since_id")
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            let limit = payload
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(100)
                .clamp(1, 500) as usize;
            let events = orch
                .automation
                .store
                .list_events_for_routine(routine_id, since_id, limit)
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "count": events.len(),
                "events": events,
            }))
        }

        "routine.get_next_run" => {
            let routine_id = required_id(payload, "routine_id")?;
            let rec = orch
                .automation
                .store
                .get_routine(routine_id)
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "routine_id": routine_id,
                "enabled": rec.enabled,
                "state": rec.state,
                "timezone": rec.timezone,
                "resolved_iana_timezone": rec.resolved_iana_timezone,
                "dst_behavior_note": rec.dst_behavior_note,
                "next_run_at": rec.next_run_at,
                "last_run_at": rec.last_run_at,
            }))
        }

        "routine.approve" => {
            let routine_id = required_id(payload, "routine_id")?;
            let run_id = required_id(payload, "run_id")?;
            let approval_id = required_id(payload, "approval_id")?;
            let auto_resume = payload
                .get("auto_resume")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let fut =
                orch.automation
                    .approve_run(routine_id, run_id, approval_id, &actor, auto_resume);
            let run = tokio::time::timeout(Duration::from_secs(90), fut)
                .await
                .map_err(|_| "routine.approve timed out after 90s".to_string())?
                .map_err(|e| e.to_string())?;
            log_audit(
                orch,
                "ROUTINE_APPROVAL_GRANTED",
                &actor,
                request_id,
                routine_id,
                "HIGH",
                "APPROVED",
            );
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "run": run,
            }))
        }

        "routine.reject" => {
            let routine_id = required_id(payload, "routine_id")?;
            let run_id = required_id(payload, "run_id")?;
            let approval_id = required_id(payload, "approval_id")?;
            let reason = str_field(payload, "reason")
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(r) = reason {
                if r.len() > MAX_REASON_LEN {
                    return Err(format!("reason exceeds max length ({MAX_REASON_LEN})."));
                }
            }
            let run = orch
                .automation
                .reject_run(routine_id, run_id, approval_id, &actor, reason)
                .map_err(|e| e.to_string())?;
            log_audit(
                orch,
                "ROUTINE_APPROVAL_REJECTED",
                &actor,
                request_id,
                routine_id,
                "HIGH",
                "DENIED",
            );
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "run": run,
            }))
        }

        "automation.pause_all" => {
            orch.automation
                .pause_all(&actor)
                .map_err(|e| e.to_string())?;
            log_audit(
                orch,
                "AUTOMATION_PAUSE_ALL",
                &actor,
                request_id,
                "all",
                "MEDIUM",
                "PAUSED",
            );
            let status = orch.automation.get_status().map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "automation_status": status,
            }))
        }

        "automation.resume_all" => {
            orch.automation
                .resume_all(&actor)
                .map_err(|e| e.to_string())?;
            log_audit(
                orch,
                "AUTOMATION_RESUME_ALL",
                &actor,
                request_id,
                "all",
                "MEDIUM",
                "RESUMED",
            );
            let status = orch.automation.get_status().map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "automation_status": status,
            }))
        }

        "automation.stop_active" => {
            let stopped = orch
                .automation
                .stop_active_runs(&actor)
                .map_err(|e| e.to_string())?;
            log_audit(
                orch,
                "AUTOMATION_STOP_ACTIVE",
                &actor,
                request_id,
                "active_runs",
                "HIGH",
                "STOPPED",
            );
            let status = orch.automation.get_status().map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "stopped_count": stopped,
                "automation_status": status,
            }))
        }

        "automation.get_status" => {
            let status = orch.automation.get_status().map_err(|e| e.to_string())?;
            let prefs = orch
                .automation
                .get_notification_preferences()
                .map_err(|e| e.to_string())?;
            let notifications = orch
                .automation
                .list_notifications(30)
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "automation_status": status,
                "notification_preferences": prefs,
                "notifications": notifications,
            }))
        }

        "automation.set_preferences" => {
            let prefs_val = payload.get("preferences").unwrap_or(payload);
            let prefs: NotificationPreferences = serde_json::from_value(prefs_val.clone())
                .map_err(|e| format!("Invalid notification preferences: {e}"))?;
            orch.automation
                .set_notification_preferences(&prefs)
                .map_err(|e| e.to_string())?;
            Ok(json!({
                "status": "SUCCESS",
                "correlation_id": correlation_id,
                "notification_preferences": prefs,
            }))
        }

        _ => Err(format!("Unknown routine/automation IPC action: '{action}'")),
    }
}

fn str_field<'a>(val: &'a Value, key: &str) -> Option<&'a str> {
    val.get(key).and_then(|v| v.as_str())
}

/// Validates and extracts a non-empty bounded identifier field from `val`.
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

/// Resolves the caller's canonical user ID and checks policy authorization for routine/automation IPC.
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
            "Unauthorized actor '{canon}' for automation/routine IPC operation."
        ));
    }
    Ok(canon)
}

/// Appends a security audit event for high-impact routine/automation state changes.
fn log_audit(
    orch: &SonOrchestrator,
    event_type: &str,
    actor: &str,
    request_id: &str,
    routine_id: &str,
    risk: &str,
    status: &str,
) {
    orch.audit.log_event(AuditEventInput {
        event_type,
        actor,
        session_id: "",
        request_id: Some(request_id),
        tool_name: None,
        arguments: None,
        risk_level: Some(risk),
        approval_id: None,
        status,
        details: BTreeMap::from([("routine_id".to_string(), json!(routine_id))]),
    });
}
