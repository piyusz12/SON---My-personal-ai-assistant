//! Authoritative workflow plan validator (`PlanValidator`).
//!
//! # Role in SON
//! Acts as the security and correctness gate between untrusted LLM/caller plans and durable
//! persistence in `WorkflowStore`. Every plan must pass schema, authorization, DAG, tool
//! registry, argument-schema, risk-tier, and idempotency checks before any step can run.
//!
//! # Security & Correctness Invariants
//! - Risk classification is authoritative: `classify_risk` overrides any lower `risk_tier` or
//!   `requires_approval: false` emitted by the LLM, and `High` risk always forces approval.
//! - Known mutating/external-effect tools (`is_known_non_idempotent_tool` and `mcp.*`) are forced
//!   to `idempotent = false`, `retry_eligible = false`, `max_retries = 0` so crash recovery and
//!   error handling never auto-replay destructive or duplicate actions.
//! - Denied operations and tools rejected by `SecurityPolicyEngine` fail closed.

use crate::dag::validate_and_toposort;
use crate::error::WorkflowError;
use crate::model::{WorkflowPlan, WorkflowStepSpec, CURRENT_PLAN_SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use son_security::policy::{classify_risk, is_denied_operation, RiskTier};
use son_security::SecurityPolicyEngine;
use son_tools::DefensiveToolRegistry;
use std::collections::HashSet;

/// Resource and policy limits enforced by `PlanValidator`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanValidationConfig {
    pub max_steps: usize,
    pub max_step_timeout_secs: f64,
    pub max_retries_per_step: u32,
    pub require_registered_tools: bool,
}

impl Default for PlanValidationConfig {
    fn default() -> Self {
        Self {
            max_steps: 24,
            max_step_timeout_secs: 120.0,
            max_retries_per_step: 3,
            require_registered_tools: true,
        }
    }
}

/// Authoritative validator ensuring LLM-generated and deterministic plans satisfy
/// schema, registry, argument, DAG, resource, and security policy invariants.
#[derive(Debug, Clone)]
pub struct PlanValidator {
    config: PlanValidationConfig,
}

/// Returns `true` ONLY for recoverable schema/argument validation errors (`ValidationFailed`).
/// Security denials (`SecurityRejected`), RBAC denials (`Unauthorized`), DAG errors, and storage
/// or planning failures are never eligible for automatic self-repair.
pub fn is_repairable_validation_error(err: &WorkflowError) -> bool {
    matches!(err, WorkflowError::ValidationFailed(_))
}

impl Default for PlanValidator {
    fn default() -> Self {
        Self::new(PlanValidationConfig::default())
    }
}

impl PlanValidator {
    pub fn new(config: PlanValidationConfig) -> Self {
        Self { config }
    }

    /// Validate an entire `WorkflowPlan` (schema, bounds, RBAC, DAG, and every step) and return a normalized `ValidatedPlan`.
    pub fn validate(
        &self,
        plan: &WorkflowPlan,
        user_id: &str,
        session_id: &str,
        registry: &DefensiveToolRegistry,
        policy: &SecurityPolicyEngine,
    ) -> Result<ValidatedPlan, WorkflowError> {
        if plan.schema_version != CURRENT_PLAN_SCHEMA_VERSION {
            return Err(WorkflowError::ValidationFailed(format!(
                "Unsupported plan schema_version '{}' (expected '{}').",
                plan.schema_version, CURRENT_PLAN_SCHEMA_VERSION
            )));
        }

        if plan.steps.is_empty() {
            return Err(WorkflowError::ValidationFailed(
                "Plan must contain at least one step.".to_string(),
            ));
        }

        if plan.steps.len() > self.config.max_steps {
            return Err(WorkflowError::ValidationFailed(format!(
                "Plan exceeds max_steps limit ({} > {}).",
                plan.steps.len(),
                self.config.max_steps
            )));
        }

        if !policy.is_user_authorized(user_id, session_id) {
            return Err(WorkflowError::Unauthorized(format!(
                "User '{user_id}' is not authorized to plan workflows."
            )));
        }

        // Validate DAG first so duplicate/unknown/cyclic dependencies fail immediately.
        let topo_order = validate_and_toposort(&plan.steps)?;
        let mut normalized_steps = Vec::with_capacity(plan.steps.len());
        let mut requires_initial_approval = false;

        for step in &plan.steps {
            let normalized = self.validate_step(step, registry, policy)?;
            if normalized.requires_approval {
                requires_initial_approval = true;
            }
            normalized_steps.push(normalized);
        }

        Ok(ValidatedPlan {
            plan: WorkflowPlan {
                schema_version: plan.schema_version.clone(),
                planner_model: plan.planner_model.clone(),
                summary: plan.summary.clone(),
                steps: normalized_steps,
            },
            topo_order,
            requires_approval: requires_initial_approval,
        })
    }

    // Normalize and security-check a single step against registry schema and SecurityPolicyEngine.
    fn validate_step(
        &self,
        step: &WorkflowStepSpec,
        registry: &DefensiveToolRegistry,
        policy: &SecurityPolicyEngine,
    ) -> Result<WorkflowStepSpec, WorkflowError> {
        if step.description.trim().is_empty() {
            return Err(WorkflowError::ValidationFailed(format!(
                "Step '{}' must provide a non-empty description.",
                step.step_id
            )));
        }

        let tool_name = step.tool_name.trim();
        if tool_name.is_empty() {
            return Err(WorkflowError::ValidationFailed(format!(
                "Step '{}' specifies an empty tool_name.",
                step.step_id
            )));
        }

        // Fail-closed: reject denied operations and unauthorized tools before execution.
        if is_denied_operation(tool_name) {
            return Err(WorkflowError::SecurityRejected(format!(
                "Step '{}' attempts denied operation on tool '{tool_name}'.",
                step.step_id
            )));
        }
        if !policy.is_tool_authorized(tool_name) {
            return Err(WorkflowError::SecurityRejected(format!(
                "Step '{}' references unauthorized tool '{tool_name}'.",
                step.step_id
            )));
        }

        let def = registry.get_definition(tool_name).ok_or_else(|| {
            WorkflowError::ValidationFailed(format!(
                "Step '{}' references unregistered tool '{tool_name}'.",
                step.step_id
            ))
        })?;

        if !def.enabled {
            return Err(WorkflowError::ValidationFailed(format!(
                "Step '{}' references disabled or offline tool '{tool_name}'.",
                step.step_id
            )));
        }

        let validated_args = def.validate_arguments(&step.arguments).map_err(|e| {
            WorkflowError::ValidationFailed(format!(
                "Step '{}' invalid arguments for tool '{tool_name}': {e}",
                step.step_id
            ))
        })?;

        let args_obj = if validated_args.is_null() {
            Value::Object(serde_json::Map::new())
        } else {
            validated_args
        };

        // Explicit path/scope safety check — delegates to shared `son_security::validate_safe_path_basic`
        // so protected OS/credential paths and traversal are ALWAYS SecurityRejected (never auto-repaired).
        if let Some(obj) = args_obj.as_object() {
            for key in ["path", "file_path", "target_path", "output_path", "repo_path"] {
                if let Some(raw_p) = obj.get(key).and_then(|v| v.as_str()) {
                    if let Err(msg) = son_security::validate_safe_path_basic(raw_p) {
                        return Err(WorkflowError::SecurityRejected(format!(
                            "Step '{}' parameter '{key}': {msg}",
                            step.step_id
                        )));
                    }
                }
            }
        }

        // Authoritative risk classification — LLM cannot lower risk below PolicyEngine classification.
        let effective_risk = classify_risk(tool_name, &args_obj, Some(def.risk_tier));
        let requires_approval =
            step.requires_approval || def.requires_approval || effective_risk == RiskTier::High;

        // Deduplicate dependencies preserving order.
        let mut seen_deps = HashSet::new();
        let deps: Vec<String> = step
            .dependencies
            .iter()
            .filter(|d| seen_deps.insert((*d).clone()))
            .cloned()
            .collect();

        // Mutating tools default to non-idempotent and cannot be blindly auto-retried.
        let idempotent = if is_known_non_idempotent_tool(tool_name) {
            false
        } else {
            step.idempotent
        };
        let retry_eligible = if idempotent {
            step.retry_eligible
        } else {
            false
        };
        let max_retries = if retry_eligible {
            step.max_retries.min(self.config.max_retries_per_step)
        } else {
            0
        };

        let timeout_seconds = if step.timeout_seconds.is_finite() && step.timeout_seconds > 0.0 {
            step.timeout_seconds
                .clamp(1.0, self.config.max_step_timeout_secs)
        } else {
            def.timeout_seconds
                .clamp(1.0, self.config.max_step_timeout_secs)
        };

        Ok(WorkflowStepSpec {
            step_id: step.step_id.trim().to_string(),
            title: if step.title.trim().is_empty() {
                step.step_id.trim().to_string()
            } else {
                step.title.trim().to_string()
            },
            description: step.description.trim().to_string(),
            tool_name: tool_name.to_string(),
            arguments: args_obj,
            dependencies: deps,
            expected_result: if step.expected_result.trim().is_empty() {
                format!("Successful completion of {tool_name}")
            } else {
                step.expected_result.trim().to_string()
            },
            risk_tier: effective_risk.as_str().to_string(),
            requires_approval,
            retry_eligible,
            idempotent,
            max_retries,
            timeout_seconds,
            required: step.required,
            completion_condition: step.completion_condition.clone(),
        })
    }
}

/// Normalized plan alongside its topological step order and whether any step requires approval.
#[derive(Debug, Clone)]
pub struct ValidatedPlan {
    pub plan: WorkflowPlan,
    pub topo_order: Vec<String>,
    pub requires_approval: bool,
}

/// Conservative classifier identifying state-mutating / external-effect tools that must not
/// blindly retry without explicit user intervention after an interruption or timeout.
pub fn is_known_non_idempotent_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "delete_file"
            | "delete_path"
            | "write_file"
            | "create_file"
            | "create_excel_spreadsheet"
            | "create_office_document"
            | "execute_command"
            | "open_application"
            | "close_application"
            | "open_url"
            | "send_whatsapp_message"
            | "whatsapp_draft"
            | "whatsapp_confirm"
            | "confirm_whatsapp_draft"
            | "run_routine"
            | "uia_invoke_element"
            | "uia_set_element_value"
            | "uia_toggle_element"
            | "visual_interact"
            | "docker_start_container"
            | "docker_start"
            | "docker_stop_container"
            | "docker_stop"
            | "docker_restart"
            | "git_commit"
            | "git_push"
            | "set_volume"
            | "set_clipboard"
            | "browser.click"
            | "browser.fill"
            | "browser.select"
            | "browser.upload"
            | "browser.download"
            | "browser.close"
            | "computer.launch_app"
            | "computer.click_element"
            | "computer.type_text"
    ) || tool_name.starts_with("mcp.")
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::model::CompletionCondition;
    use serde_json::json;
    use son_security::{ApprovalManager, IdentityManager, SecurityAuditLogger};
    use son_tools::{ToolCategory, ToolDefinition, ToolParameterSpec};
    use std::collections::HashMap;
    use std::sync::Arc;
    use tempfile::TempDir;

    fn test_env() -> (TempDir, DefensiveToolRegistry, SecurityPolicyEngine) {
        let dir = TempDir::new().expect("tempdir");
        let id = Arc::new(IdentityManager::new());
        let appr = Arc::new(ApprovalManager::default());
        let audit = Arc::new(SecurityAuditLogger::new(dir.path().join("audit.jsonl")));
        let policy = SecurityPolicyEngine::new(id, appr, audit);

        let reg = DefensiveToolRegistry::new();
        let mut params = HashMap::new();
        params.insert(
            "path".to_string(),
            ToolParameterSpec {
                param_type: "string".to_string(),
                description: "target path".to_string(),
                default: None,
                enum_values: None,
                items: None,
            },
        );
        reg.register(
            ToolDefinition {
                name: "read_file".to_string(),
                description: "Read file".to_string(),
                category: ToolCategory::Files,
                execution_tier: "tier1_native".to_string(),
                risk_tier: RiskTier::Low,
                timeout_seconds: 15.0,
                requires_approval: false,
                parameters: params.clone(),
                required: vec!["path".to_string()],
                enabled: true,
                is_mcp: false,
                mcp_server: None,
            },
            Some(Arc::new(|_| Box::pin(async { Ok(json!({ "ok": true })) }))),
        );
        reg.register(
            ToolDefinition {
                name: "delete_file".to_string(),
                description: "Delete file".to_string(),
                category: ToolCategory::Files,
                execution_tier: "tier1_native".to_string(),
                risk_tier: RiskTier::High,
                timeout_seconds: 15.0,
                requires_approval: true,
                parameters: params,
                required: vec!["path".to_string()],
                enabled: true,
                is_mcp: false,
                mcp_server: None,
            },
            Some(Arc::new(|_| Box::pin(async { Ok(json!({ "ok": true })) }))),
        );
        policy.allow_tool("read_file");
        policy.allow_tool("delete_file");

        (dir, reg, policy)
    }

    #[test]
    fn rejects_unknown_tool_and_invalid_arguments_and_elevates_risk() {
        let (_dir, reg, policy) = test_env();
        let validator = PlanValidator::default();

        let bad_tool = WorkflowPlan {
            schema_version: "1.0".to_string(),
            planner_model: "test".to_string(),
            summary: "bad".to_string(),
            steps: vec![WorkflowStepSpec {
                step_id: "s1".to_string(),
                title: "s1".to_string(),
                description: "nonexistent".to_string(),
                tool_name: "rm_rf_everything".to_string(),
                arguments: json!({}),
                dependencies: vec![],
                expected_result: "none".to_string(),
                risk_tier: "low".to_string(),
                requires_approval: false,
                retry_eligible: true,
                idempotent: true,
                max_retries: 1,
                timeout_seconds: 10.0,
                required: true,
                completion_condition: CompletionCondition::ToolSuccess,
            }],
        };
        assert!(matches!(
            validator.validate(&bad_tool, "usr_primary", "sess_test", &reg, &policy),
            Err(WorkflowError::SecurityRejected(_) | WorkflowError::ValidationFailed(_))
        ));

        let bad_args = WorkflowPlan {
            schema_version: "1.0".to_string(),
            planner_model: "test".to_string(),
            summary: "bad args".to_string(),
            steps: vec![WorkflowStepSpec {
                step_id: "s1".to_string(),
                title: "s1".to_string(),
                description: "missing required path".to_string(),
                tool_name: "read_file".to_string(),
                arguments: json!({}),
                dependencies: vec![],
                expected_result: "text".to_string(),
                risk_tier: "low".to_string(),
                requires_approval: false,
                retry_eligible: true,
                idempotent: true,
                max_retries: 1,
                timeout_seconds: 10.0,
                required: true,
                completion_condition: CompletionCondition::ToolSuccess,
            }],
        };
        assert!(matches!(
            validator.validate(&bad_args, "usr_primary", "sess_test", &reg, &policy),
            Err(WorkflowError::ValidationFailed(_))
        ));

        // LLM tries to mark `delete_file` as low risk & no approval: validator forces High + approval + non-idempotent!
        let spoofed_risk = WorkflowPlan {
            schema_version: "1.0".to_string(),
            planner_model: "test".to_string(),
            summary: "delete test".to_string(),
            steps: vec![WorkflowStepSpec {
                step_id: "s1".to_string(),
                title: "delete".to_string(),
                description: "delete temp file".to_string(),
                tool_name: "delete_file".to_string(),
                arguments: json!({ "path": "C:/temp/x.txt" }),
                dependencies: vec![],
                expected_result: "deleted".to_string(),
                risk_tier: "low".to_string(),
                requires_approval: false,
                retry_eligible: true,
                idempotent: true,
                max_retries: 3,
                timeout_seconds: 10.0,
                required: true,
                completion_condition: CompletionCondition::ToolSuccess,
            }],
        };
        let validated = validator
            .validate(&spoofed_risk, "usr_primary", "sess_test", &reg, &policy)
            .expect("valid schema/tool/args");
        assert!(validated.requires_approval);
        assert_eq!(validated.plan.steps[0].risk_tier, "HIGH");
        assert!(validated.plan.steps[0].requires_approval);
        assert!(!validated.plan.steps[0].idempotent);
        assert!(!validated.plan.steps[0].retry_eligible);
        assert_eq!(validated.plan.steps[0].max_retries, 0);
    }
}
