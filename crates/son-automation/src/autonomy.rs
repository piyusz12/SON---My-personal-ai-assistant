//! Autonomy profile enforcement, path-root containment, and trigger-payload isolation.
//!
//! # Role in SON
//! Enforces strict capability boundaries for background routines at both definition time
//! (`validate_routine_definition_security`) and plan/execution time (`enforce_routine_plan_security`,
//! `enforce_routine_planned_steps`), ensuring autonomous routines cannot escalate privileges or
//! escape configured directories.
//!
//! # Security Invariants
//! - `PROHIBITED_ROUTINE_TOOLS` (raw shells, `delete_path`, `confirm_whatsapp_draft`, etc.) are
//!   permanently blocked in background routines under all autonomy profiles.
//! - `AutonomyProfile::ObserveOnly` rejects any mutating or non-Low-risk tool; `Assisted` forces
//!   approval on mutating/non-Low actions under `AlwaysAskProtected`; `BoundedAutonomous` allows
//!   pre-approved Low/Medium tools while still gating `RiskTier::High`.
//! - When `allowed_roots` is non-empty, every file/directory argument (unless a `{{...}}` template
//!   resolved later) is canonicalized (including existing parent for new files) and verified to stay
//!   within an allowed root.
//! - `wrap_trigger_payload_untrusted` redacts secrets and wraps external trigger payloads via
//!   `son_security::wrap_untrusted_content` to prevent prompt injection via filenames or event text.

use crate::error::AutomationError;
use crate::model::{ApprovalPolicy, AutonomyProfile, BackgroundRoutineRecord};
use serde_json::Value;
use son_security::audit::redact_secrets_str;
use son_security::policy::{classify_risk, is_denied_operation, RiskTier};
use son_security::{wrap_untrusted_content, SecurityAuditLogger, SecurityPolicyEngine};
use son_tools::DefensiveToolRegistry;
use son_workflow::{WorkflowPlan, WorkflowStepRecord};
use std::fs;
use std::path::PathBuf;

/// Tools never authorized for autonomous routine execution under any autonomy profile.
const PROHIBITED_ROUTINE_TOOLS: &[&str] = &[
    "delete_path",
    "power_control",
    "confirm_whatsapp_draft",
    "run_powershell",
    "powershell",
    "cmd",
    "bash",
    "e2b_execute",
    "download_and_execute",
    "disable_security",
];

// Conservative list of tools that mutate local files, desktop UI, containers, browser state, or external state.
fn is_mutating_tool(tool: &str) -> bool {
    let lower = tool.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "create_file"
            | "write_file"
            | "append_file"
            | "move_file"
            | "copy_file"
            | "copy_path"
            | "move_path"
            | "create_directory"
            | "delete_path"
            | "compress_zip"
            | "compress_folder"
            | "extract_zip"
            | "create_excel_spreadsheet"
            | "create_office_document"
            | "create_powerpoint_presentation"
            | "open_application"
            | "close_application"
            | "restore_window"
            | "activate_window"
            | "minimize_window"
            | "maximize_window"
            | "snap_window"
            | "set_volume"
            | "set_mute"
            | "adjust_volume"
            | "media_control"
            | "set_brightness"
            | "lock_pc"
            | "power_control"
            | "send_hotkey"
            | "click_screen"
            | "scroll_screen"
            | "set_clipboard"
            | "open_website"
            | "uia_invoke_element"
            | "uia_set_element_value"
            | "uia_toggle_element"
            | "visual_interact"
            | "docker_start"
            | "docker_stop"
            | "docker_restart"
            | "browser.click"
            | "browser.fill"
            | "browser.select"
            | "browser.download"
            | "browser.upload"
            | "browser.close"
            | "computer.launch_app"
            | "computer.click_element"
            | "computer.type_text"
            | "run_shell"
            | "git_commit"
            | "git_push"
            | "create_whatsapp_draft"
            | "confirm_whatsapp_draft"
            | "whatsapp_confirm"
            | "execute_sandbox_code"
    )
}

/// Validate a routine's tool allowlist against prohibited tools and `ObserveOnly` rules,
/// and canonicalize existing `allowed_roots`.
pub fn validate_routine_definition_security(
    allowed_tools: &[String],
    allowed_roots: &[String],
    autonomy_profile: AutonomyProfile,
) -> Result<Vec<String>, AutomationError> {
    for t in allowed_tools {
        let lower = t.trim().to_ascii_lowercase();
        if is_denied_operation(&lower) || PROHIBITED_ROUTINE_TOOLS.iter().any(|p| *p == lower) {
            return Err(AutomationError::PolicyDenied(format!(
                "Tool '{t}' is permanently prohibited for automated routines."
            )));
        }
        if autonomy_profile == AutonomyProfile::ObserveOnly && is_mutating_tool(&lower) {
            return Err(AutomationError::PolicyDenied(format!(
                "ObserveOnly routine cannot allow mutating tool '{t}'."
            )));
        }
    }

    let mut canonical_roots = Vec::with_capacity(allowed_roots.len());
    for raw_root in allowed_roots {
        let trimmed = raw_root.trim();
        if trimmed.is_empty() {
            continue;
        }
        let pb = PathBuf::from(trimmed);
        if pb.exists() {
            let canon = fs::canonicalize(&pb).map_err(|e| {
                AutomationError::PathBoundary(format!(
                    "Invalid allowed_root '{}': {e}",
                    pb.display()
                ))
            })?;
            canonical_roots.push(canon.to_string_lossy().to_string());
        } else {
            canonical_roots.push(trimmed.to_string());
        }
    }
    Ok(canonical_roots)
}

/// Validate a generated or predefined `WorkflowPlan` against the routine's autonomy profile,
/// allowed tools, allowed filesystem roots, and existing `SecurityPolicyEngine`.
/// Returns an adjusted plan with authoritative `requires_approval` flags enforced.
pub fn enforce_routine_plan_security(
    routine: &BackgroundRoutineRecord,
    plan: &WorkflowPlan,
    registry: &DefensiveToolRegistry,
    policy: &SecurityPolicyEngine,
) -> Result<WorkflowPlan, AutomationError> {
    let mut adjusted = plan.clone();

    for step in &mut adjusted.steps {
        let req_appr = validate_single_step_against_routine(
            routine,
            &step.step_id,
            &step.tool_name,
            &step.arguments,
            step.requires_approval,
            registry,
            policy,
        )?;
        step.requires_approval = req_appr;
    }

    Ok(adjusted)
}

/// Validate persisted planned `WorkflowStepRecord`s when planning happened via LLM,
/// returning any step IDs that require human approval under routine policy.
pub fn enforce_routine_planned_steps(
    routine: &BackgroundRoutineRecord,
    steps: &[WorkflowStepRecord],
    registry: &DefensiveToolRegistry,
    policy: &SecurityPolicyEngine,
) -> Result<Vec<String>, AutomationError> {
    let mut approval_step_ids = Vec::new();
    for step in steps {
        let req_appr = validate_single_step_against_routine(
            routine,
            &step.step_id,
            &step.tool_name,
            &step.arguments,
            step.requires_approval,
            registry,
            policy,
        )?;
        if req_appr && !step.requires_approval {
            approval_step_ids.push(step.step_id.clone());
        }
    }
    Ok(approval_step_ids)
}

// Check a single step against prohibited tools, routine allowlist, autonomy profile, approval policy, and root boundaries.
fn validate_single_step_against_routine(
    routine: &BackgroundRoutineRecord,
    step_id: &str,
    raw_tool: &str,
    arguments: &Value,
    existing_requires_approval: bool,
    registry: &DefensiveToolRegistry,
    policy: &SecurityPolicyEngine,
) -> Result<bool, AutomationError> {
    let tool = raw_tool.trim();
    let lower = tool.to_ascii_lowercase();

    if is_denied_operation(&lower)
        || PROHIBITED_ROUTINE_TOOLS.iter().any(|p| *p == lower)
        || !policy.is_tool_authorized(tool)
    {
        return Err(AutomationError::PolicyDenied(format!(
            "Tool '{tool}' is denied by security policy for routine '{}'.",
            routine.name
        )));
    }

    if !routine.allowed_tools.is_empty()
        && !routine
            .allowed_tools
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(tool))
    {
        return Err(AutomationError::PolicyDenied(format!(
            "Tool '{tool}' is outside routine '{}' tool allowlist.",
            routine.name
        )));
    }

    let def_risk = registry.get_definition(tool).map(|d| d.risk_tier);
    let effective_risk = classify_risk(tool, arguments, def_risk);

    let mut requires_approval = existing_requires_approval;
    match routine.autonomy_profile {
        AutonomyProfile::ObserveOnly => {
            if is_mutating_tool(&lower) || effective_risk != RiskTier::Low {
                return Err(AutomationError::PolicyDenied(format!(
                    "ObserveOnly autonomy profile rejected mutating or non-Low-risk step '{step_id}' ({tool})."
                )));
            }
            requires_approval = false;
        }
        AutonomyProfile::Assisted => {
            if effective_risk == RiskTier::High
                || routine.approval_policy == ApprovalPolicy::AlwaysAskEveryRun
                || (routine.approval_policy == ApprovalPolicy::AlwaysAskProtected
                    && (is_mutating_tool(&lower) || effective_risk != RiskTier::Low))
            {
                requires_approval = true;
            }
        }
        AutonomyProfile::BoundedAutonomous => {
            if effective_risk == RiskTier::High
                || routine.approval_policy == ApprovalPolicy::AlwaysAskEveryRun
            {
                requires_approval = true;
            }
        }
    }

    if !routine.allowed_roots.is_empty() {
        validate_step_paths_within_roots(tool, arguments, &routine.allowed_roots)?;
    }

    Ok(requires_approval)
}

// Canonicalize path-bearing tool arguments (or their existing parent directory) and verify they stay inside `allowed_roots`.
fn validate_step_paths_within_roots(
    tool: &str,
    args: &Value,
    allowed_roots: &[String],
) -> Result<(), AutomationError> {
    let Some(obj) = args.as_object() else {
        return Ok(());
    };
    let path_keys = [
        "path",
        "local_file_path",
        "source",
        "destination",
        "output_path",
        "folder_path",
        "zip_path",
        "extract_to",
        "directory",
        "image_path",
    ];
    for k in path_keys {
        let Some(raw) = obj.get(k).and_then(|v| v.as_str()).map(str::trim) else {
            continue;
        };
        if raw.is_empty() || raw.contains("{{") {
            continue;
        }
        let candidate = PathBuf::from(raw);
        let norm_cand = if candidate.exists() {
            fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone())
        } else if let Some(parent) = candidate.parent().filter(|p| p.exists()) {
            let cp = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
            match candidate.file_name() {
                Some(fname) => cp.join(fname),
                None => cp,
            }
        } else {
            candidate
        };

        let in_scope = allowed_roots.iter().any(|r| {
            let root_pb = PathBuf::from(r);
            let norm_root = if root_pb.exists() {
                fs::canonicalize(&root_pb).unwrap_or(root_pb)
            } else {
                root_pb
            };
            norm_cand.starts_with(&norm_root)
        });

        if !in_scope {
            return Err(AutomationError::PathBoundary(format!(
                "Tool '{tool}' argument '{k}' path '{}' is outside routine's configured allowed_roots.",
                raw
            )));
        }
    }
    Ok(())
}

/// Safely isolate untrusted trigger payloads (filenames, process metadata, external events)
/// so LLM planners or templates cannot be hijacked by event strings.
pub fn wrap_trigger_payload_untrusted(
    source: &str,
    trigger_payload: &Value,
    audit: Option<&SecurityAuditLogger>,
) -> String {
    let serialized = serde_json::to_string(trigger_payload).unwrap_or_else(|_| "{}".to_string());
    let redacted = redact_secrets_str(&serialized);
    wrap_untrusted_content(
        &redacted,
        source,
        "automation_trigger_payload",
        "automation",
        audit,
    )
}
