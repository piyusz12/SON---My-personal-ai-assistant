//! Four-tier execution router (`ExecutionRouter`) with post-execution verification and safe hybrid GUI fallback.
//!
//! Role in SON: Called by `son-core` (`HostAgent`), `son-workflow`, and `ComputerUseRouter` to
//! classify tools into Tier 1 (Native) through Tier 4 (Visual), execute them through
//! `ActionExecutor`, and verify filesystem post-conditions.
//! Invariants:
//! - Never bypasses `ActionExecutor` or `SecurityPolicyEngine`.
//! - `route_hybrid` attempts Tier 3 UI Automation first and only falls back to Tier 4 Visual
//!   when `ctx.allow_visual_fallback` is true AND the Tier 3 error proves zero mutation occurred
//!   (`not found` / `elementnotfound` / `windownotfound`).

use crate::executor::{ActionExecutor, ActionOutcome, ActionStatus};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use son_security::SecurityContext;
use son_tools::DefensiveToolRegistry;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

/// Execution tier hierarchy from deterministic native APIs (Tier 1) to visual grounding (Tier 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TierLevel {
    Tier1Native,
    Tier2Shell,
    Tier3Uia,
    Tier4Visual,
}

/// High-level execution result status exposed to `son-core` and workflow runners.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionStatus {
    Success,
    Failure,
    Denied,
    Timeout,
    PendingApproval,
    Unavailable,
}

/// Request-scoped context passed into `ExecutionRouter::route` and `route_hybrid`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionContext {
    pub security: SecurityContext,
    pub approval_id: Option<String>,
    pub allow_visual_fallback: bool,
}

/// Unified result returned by `ExecutionRouter` with tier attribution and verification flag.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionResult {
    pub status: ExecutionStatus,
    pub output: Option<Value>,
    pub error: Option<String>,
    pub tier_used: Option<TierLevel>,
    pub tool_name: String,
    pub duration_ms: f64,
    pub approval_id: Option<String>,
    pub verified: bool,
}

/// Central Four-Tier Execution Router (Tier 1 Native -> Tier 2 Shell -> Tier 3 UIA -> Tier 4 Visual).
#[derive(Debug, Clone)]
pub struct ExecutionRouter {
    registry: DefensiveToolRegistry,
    executor: Arc<ActionExecutor>,
}

impl ExecutionRouter {
    pub fn new(registry: DefensiveToolRegistry, executor: Arc<ActionExecutor>) -> Self {
        Self { registry, executor }
    }

    /// Resolves the `TierLevel` from the registered `ToolDefinition`, or infers it from name prefixes.
    pub fn infer_tier(&self, tool_name: &str) -> TierLevel {
        if let Some(def) = self.registry.get_definition(tool_name) {
            return match def.execution_tier.as_str() {
                "tier2_shell" => TierLevel::Tier2Shell,
                "tier3_uia" => TierLevel::Tier3Uia,
                "tier4_visual" => TierLevel::Tier4Visual,
                _ => TierLevel::Tier1Native,
            };
        }
        if tool_name.starts_with("uia_") {
            TierLevel::Tier3Uia
        } else if tool_name.starts_with("visual_") || tool_name == "take_screenshot" {
            TierLevel::Tier4Visual
        } else if tool_name.starts_with("docker_")
            || tool_name.starts_with("git_")
            || tool_name.starts_with("vscode_")
        {
            TierLevel::Tier2Shell
        } else {
            TierLevel::Tier1Native
        }
    }

    /// Routes a tool call through `ActionExecutor` and performs post-execution state verification.
    pub async fn route(
        &self,
        tool_name: &str,
        arguments: Value,
        ctx: &ExecutionContext,
    ) -> ExecutionResult {
        let start = Instant::now();
        let tier = self.infer_tier(tool_name);
        let outcome = self
            .executor
            .execute(
                tool_name,
                arguments.clone(),
                &ctx.security,
                ctx.approval_id.as_deref(),
            )
            .await;

        let verified = if outcome.status == ActionStatus::Executed {
            verify_post_execution(tool_name, &arguments, &outcome)
        } else {
            false
        };

        ExecutionResult {
            status: map_status(outcome.status),
            output: outcome.result,
            error: outcome.error,
            tier_used: Some(tier),
            tool_name: tool_name.to_string(),
            duration_ms: start.elapsed().as_secs_f64() * 1000.0,
            approval_id: outcome.approval_id,
            verified,
        }
    }

    /// Hybrid GUI execution: tries Tier 3 Windows UI Automation first, and falls back to Tier 4 Visual
    /// strictly if Tier 3 guarantees zero mutation occurred (`ElementNotFound` / `WindowNotFound`).
    pub async fn route_hybrid(
        &self,
        target_description: &str,
        window_title: &str,
        action: &str,
        text_to_type: Option<&str>,
        ctx: &ExecutionContext,
    ) -> ExecutionResult {
        let uia_res = match action {
            "click" => {
                self.route(
                    "uia_invoke_element",
                    json!({ "window_title": window_title, "name": target_description }),
                    ctx,
                )
                .await
            }
            "type_text" => {
                self.route(
                    "uia_set_element_value",
                    json!({
                        "window_title": window_title,
                        "name": target_description,
                        "value": text_to_type.unwrap_or_default(),
                    }),
                    ctx,
                )
                .await
            }
            _ => {
                self.route(
                    "uia_inspect_window",
                    json!({ "window_title": window_title, "max_elements": 40 }),
                    ctx,
                )
                .await
            }
        };

        if uia_res.status == ExecutionStatus::Success {
            return uia_res;
        }

        // Only fall back to Tier 4 Visual when Tier 3 confirms the target/window was not found
        // (ambiguous errors or timeouts after click dispatch must NOT re-fire blindly).
        let err_lower = uia_res
            .error
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let safe_not_found = err_lower.contains("not found")
            || err_lower.contains("elementnotfound")
            || err_lower.contains("windownotfound");

        if !safe_not_found || !ctx.allow_visual_fallback {
            return uia_res;
        }

        // Strict safe fallback ONLY on verified non-mutating element miss.
        let visual_args = json!({
            "window_title": window_title,
            "target": target_description,
            "action": action,
            "text": text_to_type,
        });
        let mut fallback = self.route("visual_interact", visual_args, ctx).await;
        fallback.tier_used = Some(TierLevel::Tier4Visual);
        fallback
    }
}

fn map_status(status: ActionStatus) -> ExecutionStatus {
    match status {
        ActionStatus::Executed => ExecutionStatus::Success,
        ActionStatus::Blocked => ExecutionStatus::Denied,
        ActionStatus::PendingApproval => ExecutionStatus::PendingApproval,
        ActionStatus::Timeout => ExecutionStatus::Timeout,
        ActionStatus::Error => ExecutionStatus::Failure,
    }
}

/// Verifies observable post-conditions for filesystem-mutating tools after `ActionExecutor` succeeds.
fn verify_post_execution(tool_name: &str, args: &Value, outcome: &ActionOutcome) -> bool {
    if outcome.error.is_some() {
        return false;
    }
    match tool_name {
        "create_file" | "create_directory" | "copy_path" | "move_path" | "compress_folder" => {
            if let Some(p) = args
                .get("path")
                .or_else(|| args.get("destination"))
                .or_else(|| args.get("zip_path"))
                .and_then(|v| v.as_str())
            {
                return Path::new(p).exists();
            }
            true
        }
        "delete_path" => {
            if let Some(p) = args.get("path").and_then(|v| v.as_str()) {
                return !Path::new(p).exists();
            }
            true
        }
        _ => true,
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use son_security::{
        create_trusted_context, policy::RiskTier, ApprovalManager, IdentityManager,
        SecurityAuditLogger, SecurityPolicyEngine, SessionManager,
    };
    use son_tools::{ToolCategory, ToolDefinition, ToolParameterSpec, ToolRegistryError};
    use std::collections::{BTreeMap, HashMap};

    #[tokio::test]
    async fn hybrid_router_falls_back_only_on_element_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let identity = Arc::new(IdentityManager::new());
        let approvals = Arc::new(ApprovalManager::default());
        let audit = Arc::new(SecurityAuditLogger::new(dir.path().join("audit.jsonl")));
        let sessions = SessionManager::default();
        let policy = Arc::new(SecurityPolicyEngine::new(
            Arc::clone(&identity),
            approvals,
            audit,
        ));
        policy.allow_tool("uia_invoke_element");
        policy.allow_tool("visual_interact");

        let reg = DefensiveToolRegistry::new();
        reg.register(
            ToolDefinition {
                name: "uia_invoke_element".to_string(),
                description: "UIA click".to_string(),
                category: ToolCategory::Windows,
                execution_tier: "tier3_uia".to_string(),
                risk_tier: RiskTier::Medium,
                timeout_seconds: 5.0,
                requires_approval: false,
                parameters: HashMap::from([
                    (
                        "window_title".to_string(),
                        ToolParameterSpec {
                            param_type: "string".to_string(),
                            description: "Window".to_string(),
                            default: None,
                            enum_values: None,
                            items: None,
                        },
                    ),
                    (
                        "name".to_string(),
                        ToolParameterSpec {
                            param_type: "string".to_string(),
                            description: "Target".to_string(),
                            default: None,
                            enum_values: None,
                            items: None,
                        },
                    ),
                ]),
                required: vec!["window_title".to_string(), "name".to_string()],
                enabled: true,
                is_mcp: false,
                mcp_server: None,
            },
            Some(Arc::new(|args| {
                Box::pin(async move {
                    let target = args["name"].as_str().unwrap_or_default();
                    if target == "missing_btn" {
                        Err(ToolRegistryError::ExecutionFailed {
                            tool: "uia_invoke_element".to_string(),
                            message: "UI element not found".to_string(),
                        })
                    } else {
                        Err(ToolRegistryError::ExecutionFailed {
                            tool: "uia_invoke_element".to_string(),
                            message: "COM timeout after click dispatch".to_string(),
                        })
                    }
                })
            })),
        );
        reg.register(
            ToolDefinition {
                name: "visual_interact".to_string(),
                description: "Tier 4 visual".to_string(),
                category: ToolCategory::Vision,
                execution_tier: "tier4_visual".to_string(),
                risk_tier: RiskTier::Medium,
                timeout_seconds: 5.0,
                requires_approval: false,
                parameters: HashMap::new(),
                required: Vec::new(),
                enabled: true,
                is_mcp: false,
                mcp_server: None,
            },
            Some(Arc::new(|_| {
                Box::pin(async { Ok(json!({"clicked": true})) })
            })),
        );

        let exec = Arc::new(ActionExecutor::new(reg.clone(), policy));
        let router = ExecutionRouter::new(reg, exec);
        let ctx = ExecutionContext {
            security: create_trusted_context(
                "dad",
                "desktop",
                Some("sess-hyb"),
                None,
                BTreeMap::new(),
                &identity,
                &sessions,
            )
            .unwrap(),
            approval_id: None,
            allow_visual_fallback: true,
        };

        let safe_fb = router
            .route_hybrid("missing_btn", "Notepad", "click", None, &ctx)
            .await;
        assert_eq!(safe_fb.status, ExecutionStatus::Success);
        assert_eq!(safe_fb.tier_used, Some(TierLevel::Tier4Visual));

        let unsafe_no_fb = router
            .route_hybrid("ambiguous_btn", "Notepad", "click", None, &ctx)
            .await;
        assert_eq!(unsafe_no_fb.status, ExecutionStatus::Failure);
        assert_eq!(unsafe_no_fb.tier_used, Some(TierLevel::Tier3Uia));
    }
}
