//! Zero-trust authorization and approval-gating engine (`SecurityPolicyEngine`).
//!
//! Role in SON: Single enforcement point evaluated by `ActionExecutor`, `son-ipc` handlers,
//! and `son-mcp` / `son-tools` before any tool runs. Combines `IdentityManager`,
//! `ApprovalManager`, `SecurityAuditLogger`, and `policy::classify_risk`.
//! Invariants:
//! - Evaluation order is strictly fail-closed: denied operation -> user allowlist ->
//!   tool allowlist -> risk classification -> HMAC approval ticket issuance/consumption.
//! - Returned `PolicyDecision.sanitized_arguments` always has credentials redacted.

use crate::approval::ApprovalManager;
use crate::audit::{redact_secrets, AuditEventInput, SecurityAuditLogger};
use crate::identity::IdentityManager;
use crate::policy::{classify_risk, is_denied_operation, RiskTier};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

const DEFAULT_AUTHORIZED_USERS: &[&str] = &[
    "primary_user",
    "son_desktop_user",
    "user",
    "dad",
    "father",
    "usr_primary",
    "usr_admin",
    "admin",
    "usr_automation",
    "automation_scheduler",
    "automation",
    "usr_whatsapp",
    "whatsapp_user",
    "usr_system_agent",
    "desktop_agent",
    "internet_agent",
    "core_brain",
    "agent",
    "alice",
    "bob",
    "test_user",
];

const DEFAULT_AUTHORIZED_TOOLS: &[&str] = &[
    "execute_python_code",
    "execute_sandbox_command",
    "read_file",
    "write_file",
    "create_file",
    "create_directory",
    "copy_path",
    "move_path",
    "delete_path",
    "search_files",
    "move_file",
    "list_directory",
    "compress_folder",
    "extract_zip",
    "open_folder",
    "open_application",
    "close_application",
    "is_app_running",
    "list_processes",
    "get_process_list",
    "set_volume",
    "set_brightness",
    "shutdown_pc",
    "restart_pc",
    "web_search",
    "read_webpage",
    "get_weather",
    "get_weather_forecast",
    "get_news",
    "fetch_webpage",
    "docker_list_containers",
    "docker_start_container",
    "docker_stop_container",
    "docker_restart_container",
    "docker_logs",
    "docker_start",
    "docker_stop",
    "docker_restart",
    "run_routine",
    "list_routines",
    "create_routine",
    "delete_routine",
    "database_query",
    "secure_file_delete",
    "get_system_info",
    "take_screenshot",
    "send_whatsapp_message",
    "create_whatsapp_draft",
    "open_whatsapp_draft",
    "open_website",
    "search_website",
    "type_message",
    "create_office_document",
    "create_excel_spreadsheet",
    "create_powerpoint_presentation",
    "send_web_message",
    "list_open_windows",
    "minimize_window",
    "maximize_window",
    "snap_window",
    "open_vscode_project",
    "git_status",
    "git_commit_changes",
    "uia_list_windows",
    "uia_inspect_window",
    "uia_find_element",
    "uia_read_element_text",
    "uia_invoke_element",
    "uia_set_element_value",
    "uia_toggle_element",
    "uia_select_element",
    "uia_expand_element",
    "uia_collapse_element",
    "uia_scroll_element",
    "notepad_write_text",
    "notepad_read_text",
    "calculator_click_button",
    "calculator_read_result",
    "explorer_read_location",
    "visual_capture_screen",
    "visual_ocr_read_screen",
    "visual_ground_and_click",
    "visual_ground_and_type",
    "visual_hotkey",
];

/// Outcome of a `SecurityPolicyEngine::evaluate_action` check.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PolicyDecision {
    pub allowed: bool,
    pub risk_tier: RiskTier,
    pub requires_approval: bool,
    pub reason: String,
    pub approval_id: Option<String>,
    pub sanitized_arguments: Value,
}

/// Authoritative zero-trust policy evaluator for SON V3.
#[derive(Debug)]
pub struct SecurityPolicyEngine {
    authorized_users: RwLock<HashSet<String>>,
    authorized_tools: RwLock<HashSet<String>>,
    pub identity: Arc<IdentityManager>,
    pub approvals: Arc<ApprovalManager>,
    pub audit: Arc<SecurityAuditLogger>,
}

impl SecurityPolicyEngine {
    pub fn new(
        identity: Arc<IdentityManager>,
        approvals: Arc<ApprovalManager>,
        audit: Arc<SecurityAuditLogger>,
    ) -> Self {
        Self {
            authorized_users: RwLock::new(
                DEFAULT_AUTHORIZED_USERS
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect(),
            ),
            authorized_tools: RwLock::new(
                DEFAULT_AUTHORIZED_TOOLS
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect(),
            ),
            identity,
            approvals,
            audit,
        }
    }

    /// Dynamically allow a verified tool (e.g. from `DefensiveToolRegistry` or approved MCP discovery).
    pub fn allow_tool(&self, tool_name: impl Into<String>) {
        self.authorized_tools.write().insert(tool_name.into());
    }

    /// Checks whether `user_id` (or its canonical alias) is in the authorized users allowlist.
    pub fn is_user_authorized(&self, user_id: &str, session_id: &str) -> bool {
        let clean = user_id.trim();
        if clean.is_empty() {
            return false;
        }
        let canon = self
            .identity
            .resolve_user_id(clean)
            .unwrap_or_else(|| clean.to_ascii_lowercase());
        let guard = self.authorized_users.read();
        let ok = guard.contains(&clean.to_ascii_lowercase()) || guard.contains(&canon);
        if !ok {
            let mut details = BTreeMap::new();
            details.insert(
                "reason".to_string(),
                Value::String("User not in authorized desktop users set".to_string()),
            );
            self.audit.log_event(AuditEventInput {
                event_type: "UNAUTHORIZED_USER_BLOCKED",
                actor: user_id,
                session_id,
                request_id: None,
                tool_name: None,
                arguments: None,
                risk_level: Some("HIGH"),
                approval_id: None,
                status: "BLOCKED",
                details,
            });
        }
        ok
    }

    /// Checks that `tool_name` is neither permanently denied nor absent from `authorized_tools`.
    pub fn is_tool_authorized(&self, tool_name: &str) -> bool {
        !is_denied_operation(tool_name) && self.authorized_tools.read().contains(tool_name)
    }

    /// Evaluate authorization, allowlists, risk classification, and approval tickets.
    pub fn evaluate_action(
        &self,
        tool_name: &str,
        arguments: &Value,
        user_id: &str,
        session_id: &str,
        approval_id: Option<&str>,
        registered_risk: Option<RiskTier>,
    ) -> PolicyDecision {
        let sanitized_arguments = redact_secrets(arguments);

        // Step 1: Fail closed on permanently denied operations before any allowlist check.
        if is_denied_operation(tool_name) {
            self.audit.log_event(AuditEventInput {
                event_type: "DENIED_OPERATION_BLOCKED",
                actor: user_id,
                session_id,
                request_id: None,
                tool_name: Some(tool_name),
                arguments: Some(arguments),
                risk_level: Some("HIGH"),
                approval_id: None,
                status: "SECURITY_ALERT",
                details: BTreeMap::new(),
            });
            return PolicyDecision {
                allowed: false,
                risk_tier: RiskTier::High,
                requires_approval: false,
                reason: format!(
                    "Operation '{tool_name}' is in the DENIED tier and cannot execute."
                ),
                approval_id: None,
                sanitized_arguments,
            };
        }

        // Step 2: Enforce caller identity allowlist.
        if !self.is_user_authorized(user_id, session_id) {
            return PolicyDecision {
                allowed: false,
                risk_tier: RiskTier::High,
                requires_approval: false,
                reason: format!("User '{user_id}' is not authorized to invoke tools."),
                approval_id: None,
                sanitized_arguments,
            };
        }

        // Step 3: Enforce registered/approved tool allowlist (blocks unregistered tool hallucination).
        if !self.is_tool_authorized(tool_name) {
            self.audit.log_event(AuditEventInput {
                event_type: "UNREGISTERED_TOOL_BLOCKED",
                actor: user_id,
                session_id,
                request_id: None,
                tool_name: Some(tool_name),
                arguments: Some(arguments),
                risk_level: Some("HIGH"),
                approval_id: None,
                status: "BLOCKED",
                details: BTreeMap::new(),
            });
            return PolicyDecision {
                allowed: false,
                risk_tier: RiskTier::High,
                requires_approval: false,
                reason: format!("Tool '{tool_name}' is not in the authorized tools allowlist."),
                approval_id: None,
                sanitized_arguments,
            };
        }

        // Step 4: Low/Medium risk actions run autonomously; High-risk actions require an approval ticket.
        let risk = classify_risk(tool_name, arguments, registered_risk);
        if risk != RiskTier::High {
            return PolicyDecision {
                allowed: true,
                risk_tier: risk,
                requires_approval: false,
                reason: "Auto-authorized by policy (Low/Medium risk).".to_string(),
                approval_id: None,
                sanitized_arguments,
            };
        }

        // Step 5: Without an approval_id, mint a pending single-use ticket and pause execution.
        let Some(aid) = approval_id else {
            let req = self.approvals.create_request(
                tool_name,
                arguments,
                session_id,
                user_id,
                risk,
                None,
                Some(&self.audit),
            );
            return PolicyDecision {
                allowed: false,
                risk_tier: risk,
                requires_approval: true,
                approval_id: Some(req.request_id.clone()),
                reason: format!(
                    "High-risk action requires human approval. Ticket: {}",
                    req.request_id
                ),
                sanitized_arguments,
            };
        };

        // Step 6: Verify and atomically consume the supplied approval_id bound to tool/session/user/args.
        match self.approvals.verify_and_consume(
            aid,
            arguments,
            Some(tool_name),
            Some(session_id),
            Some(user_id),
            Some(&self.audit),
        ) {
            Ok(()) => PolicyDecision {
                allowed: true,
                risk_tier: risk,
                requires_approval: true,
                approval_id: Some(aid.to_string()),
                reason: "Approved and verified by authorized human user.".to_string(),
                sanitized_arguments,
            },
            Err(reason) => PolicyDecision {
                allowed: false,
                risk_tier: risk,
                requires_approval: true,
                approval_id: Some(aid.to_string()),
                reason: format!("Authorization rejected: {reason}"),
                sanitized_arguments,
            },
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::TempDir;

    #[test]
    fn gates_high_risk_requires_approval_and_blocks_denied_ops() {
        let dir = TempDir::new().expect("temp dir");
        let id = Arc::new(IdentityManager::new());
        let ap = Arc::new(ApprovalManager::new(120.0));
        let aud = Arc::new(SecurityAuditLogger::new(dir.path().join("audit.jsonl")));
        let engine = SecurityPolicyEngine::new(Arc::clone(&id), Arc::clone(&ap), Arc::clone(&aud));

        // Denied op fails closed
        let denied = engine.evaluate_action(
            "format_drive",
            &json!({"drive": "C:"}),
            "usr_primary",
            "s1",
            None,
            None,
        );
        assert!(!denied.allowed);
        assert!(!denied.requires_approval);

        // Low-risk allowed autonomously
        let ok = engine.evaluate_action(
            "read_file",
            &json!({"path": "README.md"}),
            "usr_primary",
            "s1",
            None,
            None,
        );
        assert!(ok.allowed);

        // High-risk issues pending ticket then succeeds once approved
        let pending = engine.evaluate_action(
            "delete_path",
            &json!({"path": "C:\\tmp\\x.txt"}),
            "usr_primary",
            "s1",
            None,
            None,
        );
        assert!(!pending.allowed);
        assert!(pending.requires_approval);
        let aid = pending.approval_id.expect("approval ticket");

        ap.resolve_request(&aid, true, "usr_primary", &id, Some(&aud))
            .expect("approve");
        let approved = engine.evaluate_action(
            "delete_path",
            &json!({"path": "C:\\tmp\\x.txt"}),
            "usr_primary",
            "s1",
            Some(&aid),
            None,
        );
        assert!(approved.allowed);
    }
}
