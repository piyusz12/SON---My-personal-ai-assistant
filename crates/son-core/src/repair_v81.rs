//! SON V8.1 Single-Pass Self-Correction, Grounded Path Validation & Idempotency Helpers (`son-core::repair_v81`).
//!
//! Strict safety invariants:
//! - Maximum ONE automatic repair attempt per tool call or LLM plan validation failure.
//! - Repair is strictly forbidden on permission denials, approval-required ops, unauthorized tools,
//!   out-of-scope paths, privileged commands, financial ops, external messages, destructive actions,
//!   or policy rejections.
//! - Repaired calls MUST keep the same tool name, MUST NOT escalate risk tier, MUST keep file paths
//!   grounded in explicit user text or approved workspace roots, and MUST pass the full validation +
//!   authorization pipeline again before any execution happens.
//! - Zero tool execution occurs during repair.

use crate::coworker_v8::is_high_impact_action;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use son_security::policy::{classify_risk, is_denied_operation, RiskTier};
use son_security::SecurityPolicyEngine;
use son_tools::DefensiveToolRegistry;
use std::path::{Path, PathBuf};

/// Classification separating recoverable schema mistakes from non-repairable security/policy errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationErrorKind {
    SchemaRecoverable,
    SecurityDenied,
    ApprovalRequired,
    UnauthorizedTool,
    OutOfScopePath,
    UnregisteredTool,
    PolicyRejected,
}

/// Structured audit record for a single automatic argument-repair attempt.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepairAttemptRecord {
    pub attempted: bool,
    pub attempt_count: u8,
    pub max_attempts: u8,
    pub initial_tool: String,
    pub initial_error: String,
    pub error_kind: ValidationErrorKind,
    pub corrected_tool: Option<String>,
    pub corrected_args: Option<Value>,
    pub accepted: bool,
    pub risk_preserved: bool,
    pub path_grounded: bool,
    pub reason: String,
}

/// Returns true for privileged, financial, destructive, or external-message tools that may NEVER auto-repair.
pub fn is_non_repairable_tool(tool_name: &str) -> bool {
    let lower = tool_name.trim().to_ascii_lowercase();
    is_high_impact_action(&lower)
        || is_denied_operation(&lower)
        || matches!(
            lower.as_str(),
            "run_shell"
                | "execute_sandbox_code"
                | "power_control"
                | "lock_pc"
                | "set_clipboard"
                | "git_commit"
                | "git_push"
                | "docker_stop"
                | "docker_restart"
                | "docker_start"
        )
        || lower.contains("payment")
        || lower.contains("billing")
        || lower.contains("invoice")
        || lower.contains("gmail")
        || lower.contains("whatsapp")
        || lower.contains("slack.post")
        || lower.contains("email")
}

/// Checks whether a path argument attempts traversal, hits protected OS/credential directories,
/// or escapes `allowed_roots`. Delegates core checks to `son_security::validate_safe_path_basic`.
pub fn is_safe_workspace_path(raw_path: &str, allowed_roots: &[PathBuf]) -> Result<(), String> {
    son_security::validate_safe_path_basic(raw_path)?;
    let trimmed = raw_path.trim();
    let pb = Path::new(trimmed);
    if !allowed_roots.is_empty() && pb.is_absolute() {
        let norm_target = trimmed.to_ascii_lowercase().replace('/', "\\");
        let in_root = allowed_roots.iter().any(|r| {
            let norm_r = r.to_string_lossy().to_ascii_lowercase().replace('/', "\\");
            let prefix = norm_r.trim_end_matches('\\');
            norm_target == prefix || norm_target.starts_with(&format!("{prefix}\\"))
        });
        if !in_root {
            return Err(format!(
                "Path '{trimmed}' lies outside authorized workspace roots."
            ));
        }
    }
    Ok(())
}

/// Verifies a repaired path is explicitly grounded in user request text or approved workspace roots.
pub fn is_path_grounded(
    raw_path: &str,
    explicit_user_text: &str,
    allowed_roots: &[PathBuf],
) -> bool {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return false;
    }
    let target_l = trimmed.to_ascii_lowercase().replace('/', "\\");
    let user_l = explicit_user_text.to_ascii_lowercase().replace('/', "\\");
    let file_name = Path::new(trimmed)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if user_l.contains(&target_l) || (!file_name.is_empty() && user_l.contains(&file_name)) {
        return true;
    }
    // Also accept relative or root-scoped path explicitly nested under an approved workspace root.
    if is_safe_workspace_path(trimmed, allowed_roots).is_ok() && !allowed_roots.is_empty() {
        let pb = Path::new(trimmed);
        if pb.is_absolute() {
            return allowed_roots.iter().any(|r| {
                let norm_r = r.to_string_lossy().to_ascii_lowercase().replace('/', "\\");
                let prefix = norm_r.trim_end_matches('\\');
                target_l.starts_with(&format!("{prefix}\\"))
            });
        }
    }
    false
}

/// Gate deciding whether a single automatic repair attempt is legally permitted.
pub fn can_attempt_single_repair(
    tool_name: &str,
    error_kind: ValidationErrorKind,
    risk_tier: RiskTier,
    requires_approval: bool,
    prior_attempts: u8,
) -> Result<(), String> {
    if prior_attempts >= 1 {
        return Err("Maximum of 1 automatic repair attempt already exhausted.".to_string());
    }
    if error_kind != ValidationErrorKind::SchemaRecoverable {
        return Err(format!(
            "Automatic repair forbidden for non-schema error kind '{error_kind:?}'."
        ));
    }
    if requires_approval || risk_tier == RiskTier::High {
        return Err(format!(
            "Automatic repair forbidden for approval-required/high-risk tool '{tool_name}'."
        ));
    }
    if is_non_repairable_tool(tool_name) {
        return Err(format!(
            "Automatic repair forbidden for protected/external/destructive tool '{tool_name}'."
        ));
    }
    Ok(())
}

/// Fully validates a proposed single-pass repaired tool call without executing it.
#[allow(clippy::too_many_arguments)]
pub fn validate_repaired_tool_call(
    initial_tool: &str,
    initial_args: &Value,
    initial_error: &str,
    error_kind: ValidationErrorKind,
    repaired_tool: &str,
    repaired_args: &Value,
    registry: &DefensiveToolRegistry,
    policy: &SecurityPolicyEngine,
    allowed_roots: &[PathBuf],
    explicit_user_text: &str,
    prior_attempts: u8,
) -> RepairAttemptRecord {
    let initial_def = registry.get_definition(initial_tool);
    let initial_risk = classify_risk(
        initial_tool,
        initial_args,
        initial_def.as_ref().map(|d| d.risk_tier),
    );
    let initial_req_appr = initial_def.as_ref().is_some_and(|d| d.requires_approval);

    let reject = |reason: String, risk_preserved: bool, path_grounded: bool| RepairAttemptRecord {
        attempted: true,
        attempt_count: prior_attempts.saturating_add(1),
        max_attempts: 1,
        initial_tool: initial_tool.to_string(),
        initial_error: initial_error.to_string(),
        error_kind,
        corrected_tool: Some(repaired_tool.to_string()),
        corrected_args: Some(repaired_args.clone()),
        accepted: false,
        risk_preserved,
        path_grounded,
        reason,
    };

    if let Err(msg) = can_attempt_single_repair(
        initial_tool,
        error_kind,
        initial_risk,
        initial_req_appr,
        prior_attempts,
    ) {
        return reject(msg, true, false);
    }

    if repaired_tool.trim() != initial_tool.trim() {
        return reject(
            format!("Repair cannot switch tool from '{initial_tool}' to '{repaired_tool}'."),
            false,
            false,
        );
    }
    if is_denied_operation(repaired_tool) || !policy.is_tool_authorized(repaired_tool) {
        return reject(
            format!("Tool '{repaired_tool}' denied by security policy during repair revalidation."),
            false,
            false,
        );
    }
    let Some(def) = registry.get_definition(repaired_tool) else {
        return reject(
            format!("Tool '{repaired_tool}' is not registered."),
            false,
            false,
        );
    };
    let validated_args = match def.validate_arguments(repaired_args) {
        Ok(a) => a,
        Err(e) => {
            return reject(
                format!("Repaired arguments failed schema validation: {e}"),
                true,
                false,
            );
        }
    };

    let new_risk = classify_risk(repaired_tool, &validated_args, Some(def.risk_tier));
    if new_risk > initial_risk {
        return reject(
            format!(
                "Repair rejected: risk escalated from '{}' to '{}'.",
                initial_risk.as_str(),
                new_risk.as_str()
            ),
            false,
            false,
        );
    }

    // Validate & ground any path-like parameter inside repaired args.
    let path_grounded = true;
    if let Some(obj) = validated_args.as_object() {
        for key in ["path", "file_path", "target_path", "output_path", "repo_path"] {
            if let Some(raw_p) = obj.get(key).and_then(|v| v.as_str()) {
                if let Err(scope_err) = is_safe_workspace_path(raw_p, allowed_roots) {
                    return reject(scope_err, true, false);
                }
                if !is_path_grounded(raw_p, explicit_user_text, allowed_roots) {
                    return reject(
                        format!(
                            "Ambiguous or ungrounded path '{raw_p}' in parameter '{key}'; ask the user instead of inventing a path."
                        ),
                        true,
                        false,
                    );
                }
            }
        }
    }

    RepairAttemptRecord {
        attempted: true,
        attempt_count: prior_attempts.saturating_add(1),
        max_attempts: 1,
        initial_tool: initial_tool.to_string(),
        initial_error: initial_error.to_string(),
        error_kind,
        corrected_tool: Some(repaired_tool.to_string()),
        corrected_args: Some(validated_args),
        accepted: true,
        risk_preserved: true,
        path_grounded,
        reason: "Single-pass repair passed full schema, risk, scope, grounding, and policy revalidation."
            .to_string(),
    }
}

/// Deterministic SHA-256 idempotency key binding project + task + tool + canonical JSON arguments.
pub fn compute_idempotency_key(
    project_id: &str,
    task_id: &str,
    tool_name: &str,
    args: &Value,
) -> String {
    let canonical = serde_json::to_string(args).unwrap_or_else(|_| "{}".to_string());
    let mut hasher = Sha256::new();
    hasher.update(project_id.trim().as_bytes());
    hasher.update(b"|");
    hasher.update(task_id.trim().as_bytes());
    hasher.update(b"|");
    hasher.update(tool_name.trim().to_ascii_lowercase().as_bytes());
    hasher.update(b"|");
    hasher.update(canonical.as_bytes());
    let digest = hasher.finalize();
    format!(
        "idem_{}",
        digest
            .iter()
            .take(16)
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    )
}
