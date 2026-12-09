//! Central policy-gated tool executor (`ActionExecutor`).
//!
//! Role in SON: Invoked by `ExecutionRouter` (and directly in tests) as the mandatory gate
//! before any tool registered in `DefensiveToolRegistry` runs.
//! Invariants:
//! - Order of checks: registry lookup -> JSON schema argument validation ->
//!   `SecurityPolicyEngine::evaluate_action` -> 1.5s per-session call deduplication ->
//!   optional `windows_lock` serialization for GUI/desktop tools -> bounded `tokio::time::timeout`.
//! - All successful tool outputs are scrubbed with `redact_secrets` before returning.

use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use son_security::policy::RiskTier;
use son_security::{canonical_args_hash, redact_secrets, SecurityContext, SecurityPolicyEngine};
use son_tools::DefensiveToolRegistry;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

const DEDUP_WINDOW_SECS: f64 = 1.5;

/// Windows desktop/UIA tools that mutate shared foreground/OS state and must not run concurrently.
const WINDOWS_SERIALIZED_TOOLS: &[&str] = &[
    "open_application",
    "close_application",
    "set_volume",
    "set_brightness",
    "shutdown_pc",
    "restart_pc",
    "take_screenshot",
    "type_message",
    "minimize_window",
    "maximize_window",
    "snap_window",
    "uia_invoke_element",
    "uia_set_element_value",
    "uia_toggle_element",
    "uia_select_element",
    "uia_expand_element",
    "uia_collapse_element",
    "uia_scroll_element",
    "notepad_write_text",
    "calculator_click_button",
    "visual_ground_and_click",
    "visual_ground_and_type",
    "visual_hotkey",
    "computer.click",
    "computer.type",
    "computer.hotkey",
    "computer.press_key",
];

/// Terminal outcome state of a single `ActionExecutor::execute` call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionStatus {
    Executed,
    Blocked,
    PendingApproval,
    Timeout,
    Error,
}

/// Complete execution record returned by `ActionExecutor::execute`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionOutcome {
    pub tool: String,
    pub status: ActionStatus,
    pub risk: RiskTier,
    pub result: Option<Value>,
    pub error: Option<String>,
    pub approval_id: Option<String>,
    pub duration_ms: f64,
    pub deduplicated: bool,
}

/// Central gated execution gateway enforcing PolicyEngine, HITL approvals,
/// Windows action serialization, deduplication, timeouts, and secret redaction.
pub struct ActionExecutor {
    registry: DefensiveToolRegistry,
    policy_engine: Arc<SecurityPolicyEngine>,
    windows_lock: Mutex<()>,
    recent_calls: DashMap<String, (Instant, ActionOutcome)>,
}

impl std::fmt::Debug for ActionExecutor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActionExecutor")
            .field("registry", &self.registry)
            .finish()
    }
}

impl ActionExecutor {
    pub fn new(registry: DefensiveToolRegistry, policy_engine: Arc<SecurityPolicyEngine>) -> Self {
        Self {
            registry,
            policy_engine,
            windows_lock: Mutex::new(()),
            recent_calls: DashMap::new(),
        }
    }

    /// Validates, authorizes, deduplicates, optionally serializes, and runs `tool_name` with timeout.
    pub async fn execute(
        &self,
        tool_name: &str,
        arguments: Value,
        ctx: &SecurityContext,
        approval_id: Option<&str>,
    ) -> ActionOutcome {
        let start = Instant::now();
        // 1. Registry check: fail closed on unknown/hallucinated tool names.
        let def = match self.registry.get_definition(tool_name) {
            Some(d) => d,
            None => {
                return ActionOutcome {
                    tool: tool_name.to_string(),
                    status: ActionStatus::Blocked,
                    risk: RiskTier::High,
                    result: None,
                    error: Some(format!(
                        "Security Error: Tool '{tool_name}' is not registered in DefensiveToolRegistry."
                    )),
                    approval_id: None,
                    duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                    deduplicated: false,
                };
            }
        };

        // 2. Schema validation: coerce defaults and reject missing/mistyped arguments.
        let validated_args = match def.validate_arguments(&arguments) {
            Ok(v) => v,
            Err(e) => {
                return ActionOutcome {
                    tool: tool_name.to_string(),
                    status: ActionStatus::Error,
                    risk: def.risk_tier,
                    result: None,
                    error: Some(e.to_string()),
                    approval_id: None,
                    duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                    deduplicated: false,
                };
            }
        };

        // 3. Zero-trust policy + HMAC approval check (consumes approval_id on High-risk calls).
        let decision = self.policy_engine.evaluate_action(
            tool_name,
            &validated_args,
            &ctx.user_id,
            &ctx.session_id,
            approval_id,
            Some(def.risk_tier),
        );

        if !decision.allowed {
            return ActionOutcome {
                tool: tool_name.to_string(),
                status: if decision.requires_approval {
                    ActionStatus::PendingApproval
                } else {
                    ActionStatus::Blocked
                },
                risk: decision.risk_tier,
                result: None,
                error: Some(decision.reason),
                approval_id: decision.approval_id,
                duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                deduplicated: false,
            };
        }

        // 4. Short-window deduplication suppresses accidental double-fires within the same session.
        let args_hash = canonical_args_hash(&validated_args);
        let dedup_key = format!("{}:{tool_name}:{args_hash}", ctx.session_id);
        if let Some(entry) = self.recent_calls.get(&dedup_key) {
            if entry.0.elapsed().as_secs_f64() < DEDUP_WINDOW_SECS {
                let mut cached = entry.1.clone();
                cached.deduplicated = true;
                return cached;
            }
        }

        // 5. Serialize GUI/OS-mutating tools under `windows_lock` and enforce tool timeout.
        // Forward PolicyEngine approval_id cleanly to connector tools so replay-bound ledger verification succeeds.
        let mut dispatch_args = validated_args;
        if tool_name.starts_with("conn.") {
            if let Some(aid) = decision.approval_id.as_deref() {
                if let Some(obj) = dispatch_args.as_object_mut() {
                    obj.insert("_approval_id".to_string(), Value::String(aid.to_string()));
                }
            }
        }
        let needs_lock = WINDOWS_SERIALIZED_TOOLS.contains(&tool_name);
        let timeout_secs = if def.timeout_seconds.is_finite() {
            def.timeout_seconds.clamp(1.0, 300.0)
        } else {
            30.0
        };
        let timeout_dur = Duration::from_secs_f64(timeout_secs);

        let exec_res = if needs_lock {
            let _guard = self.windows_lock.lock().await;
            tokio::time::timeout(
                timeout_dur,
                self.registry.dispatch(tool_name, dispatch_args),
            )
            .await
        } else {
            tokio::time::timeout(
                timeout_dur,
                self.registry.dispatch(tool_name, dispatch_args),
            )
            .await
        };

        // 6. Redact any credentials in tool output and cache successful calls for dedup window.
        let outcome = match exec_res {
            Ok(Ok(val)) => ActionOutcome {
                tool: tool_name.to_string(),
                status: ActionStatus::Executed,
                risk: decision.risk_tier,
                result: Some(redact_secrets(&val)),
                error: None,
                approval_id: decision.approval_id,
                duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                deduplicated: false,
            },
            Ok(Err(e)) => ActionOutcome {
                tool: tool_name.to_string(),
                status: ActionStatus::Error,
                risk: decision.risk_tier,
                result: None,
                error: Some(
                    redact_secrets(&Value::String(e.to_string()))
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                ),
                approval_id: decision.approval_id,
                duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                deduplicated: false,
            },
            Err(_) => ActionOutcome {
                tool: tool_name.to_string(),
                status: ActionStatus::Timeout,
                risk: decision.risk_tier,
                result: None,
                error: Some(format!(
                    "Tool '{tool_name}' exceeded timeout ({}s).",
                    def.timeout_seconds
                )),
                approval_id: decision.approval_id,
                duration_ms: start.elapsed().as_secs_f64() * 1000.0,
                deduplicated: false,
            },
        };

        if outcome.status == ActionStatus::Executed {
            if self.recent_calls.len() >= 128 {
                self.recent_calls
                    .retain(|_, v| v.0.elapsed().as_secs_f64() < DEDUP_WINDOW_SECS * 4.0);
            }
            self.recent_calls
                .insert(dedup_key, (Instant::now(), outcome.clone()));
        }

        outcome
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use son_security::{
        create_trusted_context, ApprovalManager, IdentityManager, SecurityAuditLogger,
        SessionManager,
    };
    use son_tools::{ToolCategory, ToolDefinition};
    use std::collections::{BTreeMap, HashMap};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn blocks_unregistered_tools_and_deduplicates_safe_calls() {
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
        let reg = DefensiveToolRegistry::new();
        let counter = Arc::new(AtomicUsize::new(0));
        let c2 = Arc::clone(&counter);

        reg.register(
            ToolDefinition {
                name: "get_system_info".to_string(),
                description: "Get info".to_string(),
                category: ToolCategory::Monitoring,
                execution_tier: "tier1_native".to_string(),
                risk_tier: RiskTier::Low,
                timeout_seconds: 5.0,
                requires_approval: false,
                parameters: HashMap::new(),
                required: Vec::new(),
                enabled: true,
                is_mcp: false,
                mcp_server: None,
            },
            Some(Arc::new(move |_| {
                let c = Arc::clone(&c2);
                Box::pin(async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    Ok(serde_json::json!({"ok": true, "token": "sk-secret1234567890abcd"}))
                })
            })),
        );

        let exec = ActionExecutor::new(reg, policy);
        let ctx = create_trusted_context(
            "dad",
            "cli",
            Some("sess-exec"),
            None,
            BTreeMap::new(),
            &identity,
            &sessions,
        )
        .unwrap();

        let unreg = exec
            .execute("nope", serde_json::json!({}), &ctx, None)
            .await;
        assert_eq!(unreg.status, ActionStatus::Blocked);

        let first = exec
            .execute("get_system_info", serde_json::json!({}), &ctx, None)
            .await;
        assert_eq!(first.status, ActionStatus::Executed);
        assert!(!first.deduplicated);

        let second = exec
            .execute("get_system_info", serde_json::json!({}), &ctx, None)
            .await;
        assert!(second.deduplicated);
        assert_eq!(counter.load(Ordering::SeqCst), 1);
    }
}
