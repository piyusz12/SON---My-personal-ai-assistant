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
    "confirm_whatsapp_draft",
    "run_powershell",
    "powershell",
    "cmd",
    "bash",
    "e2b_execute",
    "download_and_execute",
    "disable_security",
];

fn is_mutating_tool(tool: &str) -> bool {
    let lower = tool.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "create_file"
            | "write_file"
            | "append_file"
            | "move_file"
            | "copy_file"
            | "create_directory"
            | "delete_path"
            | "compress_zip"
            | "extract_zip"
            | "browser.click"
            | "browser.fill"
            | "browser.select"
            | "browser.download"
            | "browser.upload"
            | "computer.launch_app"
            | "computer.click_element"
            | "computer.type_text"
            | "run_shell"
            | "git_commit"
            | "git_push"
            | "confirm_whatsapp_draft"
            | "whatsapp_confirm"
    )
}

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

/// Validate persisted planned `WorkflowStepRecord`s when planning happened via LLM.
pub fn enforce_routine_planned_steps(
    routine: &BackgroundRoutineRecord,
    steps: &[WorkflowStepRecord],
    registry: &DefensiveToolRegistry,
    policy: &SecurityPolicyEngine,
) -> Result<(), AutomationError> {
    for step in steps {
        let _ = validate_single_step_against_routine(
            routine,
            &step.step_id,
            &step.tool_name,
            &step.arguments,
            step.requires_approval,
            registry,
            policy,
        )?;
    }
    Ok(())
}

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
