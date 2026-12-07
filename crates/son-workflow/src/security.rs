//! Workflow-scoped cryptographic approval binding and RBAC ticket minting.
//!
//! # Role in SON
//! Bridges durable workflow approval records in `son_workflows.db` with `son-security`'s
//! runtime `ApprovalManager` and `IdentityManager` so high-risk workflow steps still execute
//! strictly through `SecurityPolicyEngine` and `ExecutionRouter` with zero privilege bypass.
//!
//! # Security Invariants
//! - Each `WorkflowSecurityCoordinator` generates an ephemeral 256-bit `hmac_key` and unique
//!   `boot_id` per backend process. Approvals from a prior boot cannot verify and are expired on
//!   startup recovery.
//! - `sign_binding` binds `(approval_id, workflow_id, step_id, tool_name, args_hash, user_id,
//!   session_id, expires_at)` using HMAC-SHA256 and verifies in constant time via `subtle`.
//! - Consumed, denied, expired, or argument-tampered approvals are rejected before minting a
//!   single-use `ApprovalManager` execution ticket.

use crate::error::WorkflowError;
use crate::model::{now_epoch_secs, now_iso, WorkflowApprovalRecord, WorkflowStepRecord};
use hmac::{Hmac, KeyInit, Mac};
use serde_json::Value;
use sha2::Sha256;
use son_security::audit::{canonical_args_hash, AuditEventInput};
use son_security::policy::RiskTier;
use son_security::{ApprovalManager, IdentityManager, SecurityAuditLogger};
use std::collections::BTreeMap;
use subtle::ConstantTimeEq;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn parse_risk_tier(raw: &str) -> RiskTier {
    match raw.trim().to_ascii_lowercase().as_str() {
        "high" => RiskTier::High,
        "medium" => RiskTier::Medium,
        _ => RiskTier::Low,
    }
}

/// Workflow-scoped HMAC approval binder and verifier that integrates directly with
/// `son-security::{ApprovalManager, IdentityManager, SecurityAuditLogger}`.
///
/// Approvals are cryptographically bound to:
/// `(approval_id, workflow_id, step_id, tool_name, args_hash, user_id, session_id, expires_at)`.
/// Ephemeral signing key + `boot_id` guarantee that approvals cannot be forged, replayed,
/// reassigned to different arguments/steps/workflows/users/sessions, or silently carried across
/// process crashes without explicit recovery & re-approval.
#[derive(Debug)]
pub struct WorkflowSecurityCoordinator {
    hmac_key: [u8; 32],
    boot_id: String,
    default_ttl_secs: f64,
}

impl Default for WorkflowSecurityCoordinator {
    fn default() -> Self {
        Self::new(300.0)
    }
}

impl WorkflowSecurityCoordinator {
    pub fn new(default_ttl_secs: f64) -> Self {
        let mut hmac_key = [0u8; 32];
        let u1 = Uuid::new_v4();
        let u2 = Uuid::new_v4();
        hmac_key[..16].copy_from_slice(u1.as_bytes());
        hmac_key[16..].copy_from_slice(u2.as_bytes());
        Self {
            hmac_key,
            boot_id: format!("boot_{}", Uuid::new_v4().simple()),
            default_ttl_secs: default_ttl_secs.max(5.0),
        }
    }

    pub fn boot_id(&self) -> &str {
        &self.boot_id
    }

    /// Compute the HMAC-SHA256 hex digest binding an approval to its exact workflow, step, tool, arguments, actor, and expiry.
    #[allow(clippy::too_many_arguments)]
    pub fn sign_binding(
        &self,
        approval_id: &str,
        workflow_id: &str,
        step_id: &str,
        tool_name: &str,
        args_hash: &str,
        user_id: &str,
        session_id: &str,
        expires_at: f64,
    ) -> String {
        let Ok(mut mac) = HmacSha256::new_from_slice(&self.hmac_key) else {
            return String::new();
        };
        let payload = format!(
            "{approval_id}|{workflow_id}|{step_id}|{tool_name}|{args_hash}|{user_id}|{session_id}|{expires_at:.3}"
        );
        mac.update(payload.as_bytes());
        hex_lower(&mac.finalize().into_bytes())
    }

    /// Create and audit-log a new `PENDING` workflow approval record bound to the current `boot_id`.
    pub fn issue_approval_record(
        &self,
        workflow_id: &str,
        step: &WorkflowStepRecord,
        user_id: &str,
        session_id: &str,
        ttl_override_secs: Option<f64>,
        audit: &SecurityAuditLogger,
    ) -> WorkflowApprovalRecord {
        let approval_id = format!("wfappr_{}", Uuid::new_v4().simple());
        let args_hash = canonical_args_hash(&step.arguments);
        let now = now_epoch_secs();
        let ttl = ttl_override_secs.unwrap_or(self.default_ttl_secs);
        let expires_at = now + ttl;
        let hmac_binding = self.sign_binding(
            &approval_id,
            workflow_id,
            &step.step_id,
            &step.tool_name,
            &args_hash,
            user_id,
            session_id,
            expires_at,
        );

        let mut details = BTreeMap::new();
        details.insert(
            "workflow_id".to_string(),
            Value::String(workflow_id.to_string()),
        );
        details.insert("step_id".to_string(), Value::String(step.step_id.clone()));
        audit.log_event(AuditEventInput {
            event_type: "WORKFLOW_APPROVAL_REQUESTED",
            actor: user_id,
            session_id,
            request_id: None,
            tool_name: Some(&step.tool_name),
            arguments: Some(&step.arguments),
            risk_level: Some(&step.risk_tier),
            approval_id: Some(&approval_id),
            status: "PENDING",
            details,
        });

        WorkflowApprovalRecord {
            approval_id,
            workflow_id: workflow_id.to_string(),
            step_id: step.step_id.clone(),
            tool_name: step.tool_name.clone(),
            args_hash,
            user_id: user_id.to_string(),
            session_id: session_id.to_string(),
            risk_tier: step.risk_tier.clone(),
            status: "PENDING".to_string(),
            hmac_binding,
            boot_id: self.boot_id.clone(),
            requested_at: now_iso(),
            expires_at,
            resolved_at: None,
            resolved_by: None,
            consumed_at: None,
            reason: None,
        }
    }

    /// Verify boot lifetime, status, TTL expiry, identity/step binding, argument hash, and constant-time HMAC tag.
    pub fn verify_approval_binding(
        &self,
        record: &WorkflowApprovalRecord,
        workflow_id: &str,
        step: &WorkflowStepRecord,
        user_id: &str,
        session_id: &str,
    ) -> Result<(), WorkflowError> {
        if record.boot_id != self.boot_id {
            return Err(WorkflowError::SecurityRejected(
                "Approval token belongs to a previous backend process and must be re-approved."
                    .to_string(),
            ));
        }
        if record.status == "CONSUMED" {
            return Err(WorkflowError::SecurityRejected(format!(
                "Replay rejected: approval '{}' was already consumed.",
                record.approval_id
            )));
        }
        if record.status == "DENIED" {
            return Err(WorkflowError::SecurityRejected(format!(
                "Approval '{}' was denied.",
                record.approval_id
            )));
        }
        if record.status == "EXPIRED" || now_epoch_secs() > record.expires_at {
            return Err(WorkflowError::SecurityRejected(format!(
                "Approval '{}' has expired.",
                record.approval_id
            )));
        }
        if record.status != "APPROVED" {
            return Err(WorkflowError::SecurityRejected(format!(
                "Approval '{}' is in non-approved state '{}'.",
                record.approval_id, record.status
            )));
        }
        if record.workflow_id != workflow_id || record.step_id != step.step_id {
            return Err(WorkflowError::SecurityRejected(format!(
                "Approval '{}' is bound to workflow '{}' step '{}', not '{}' / '{}'.",
                record.approval_id, record.workflow_id, record.step_id, workflow_id, step.step_id
            )));
        }
        if record.tool_name != step.tool_name {
            return Err(WorkflowError::SecurityRejected(format!(
                "Approval '{}' is bound to tool '{}', not '{}'.",
                record.approval_id, record.tool_name, step.tool_name
            )));
        }
        if record.user_id != user_id || record.session_id != session_id {
            return Err(WorkflowError::SecurityRejected(format!(
                "Approval '{}' is bound to user '{}' session '{}', not '{}' / '{}'.",
                record.approval_id, record.user_id, record.session_id, user_id, session_id
            )));
        }

        let current_hash = canonical_args_hash(&step.arguments);
        if current_hash != record.args_hash {
            return Err(WorkflowError::SecurityRejected(format!(
                "Approval '{}' arguments hash mismatch: action arguments changed after approval.",
                record.approval_id
            )));
        }

        let expected = self.sign_binding(
            &record.approval_id,
            &record.workflow_id,
            &record.step_id,
            &record.tool_name,
            &record.args_hash,
            &record.user_id,
            &record.session_id,
            record.expires_at,
        );
        if expected
            .as_bytes()
            .ct_eq(record.hmac_binding.as_bytes())
            .unwrap_u8()
            != 1
        {
            return Err(WorkflowError::SecurityRejected(
                "Cryptographic HMAC workflow approval binding verification failed.".to_string(),
            ));
        }
        Ok(())
    }

    /// After verifying the durable workflow approval record, mint & authorize a matching
    /// single-use ticket in `son-security::ApprovalManager` so `ExecutionRouter::route`
    /// executes exclusively through `SecurityPolicyEngine` & `ActionExecutor` without bypass.
    #[allow(clippy::too_many_arguments)]
    pub fn mint_execution_ticket(
        &self,
        record: &WorkflowApprovalRecord,
        workflow_id: &str,
        step: &WorkflowStepRecord,
        effective_arguments: Option<&Value>,
        user_id: &str,
        session_id: &str,
        approvals: &ApprovalManager,
        identity: &IdentityManager,
        audit: &SecurityAuditLogger,
    ) -> Result<String, WorkflowError> {
        self.verify_approval_binding(record, workflow_id, step, user_id, session_id)?;
        let approver = record.resolved_by.as_deref().unwrap_or(user_id);
        if !identity.can_user_approve(approver, Some(audit)) {
            return Err(WorkflowError::Unauthorized(format!(
                "Approver '{approver}' lacks approval privilege."
            )));
        }

        let risk = parse_risk_tier(&step.risk_tier);
        let bound_args = effective_arguments.unwrap_or(&step.arguments);
        let req = approvals.create_request(
            &step.tool_name,
            bound_args,
            session_id,
            user_id,
            risk,
            Some(30.0),
            Some(audit),
        );
        approvals
            .resolve_request(&req.approval_id, true, approver, identity, Some(audit))
            .map_err(WorkflowError::SecurityRejected)?;
        Ok(req.approval_id)
    }
}
