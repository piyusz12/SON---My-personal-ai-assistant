//! Single-use HMAC-SHA256 human approval tickets for high-risk SON operations.
//!
//! Role in SON: Called by `SecurityPolicyEngine` to issue `appr_*` tickets when a
//! `RiskTier::High` tool is requested, by `son-ipc` (`approval_resolve`, `approvals_list`)
//! for human resolution, and by `ActionExecutor` / `SecurityPolicyEngine` for atomic
//! single-use consumption (`verify_and_consume`).
//! Invariants:
//! - Signing uses an ephemeral 256-bit OS CSPRNG key generated per process (`ApprovalManager::new`),
//!   so restarts fail closed on prior in-memory tickets.
//! - Each ticket is cryptographically bound to `(approval_id, tool_name, args_hash, user_id, session_id)`
//!   and verified in constant time via `subtle::ConstantTimeEq`.
//! - `DashMap::get_mut` shard locking ensures only one concurrent caller can consume a ticket.

use crate::audit::{
    canonical_args_hash, hex_lower, redact_secrets, AuditEventInput, SecurityAuditLogger,
};
use crate::identity::IdentityManager;
use crate::policy::RiskTier;
use dashmap::DashMap;
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Lifecycle states of an `ApprovalRequest` ticket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Denied,
    Expired,
    Consumed,
    Cancelled,
    Executing,
    Completed,
    Failed,
}

/// Cryptographically bound approval ticket stored in `ApprovalManager`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRequest {
    pub request_id: String,
    pub approval_id: String,
    pub user_id: String,
    pub session_id: String,
    pub tool_name: String,
    pub arguments: Value,
    pub args_hash: String,
    pub signature_hex: String,
    pub risk_level: RiskTier,
    pub status: ApprovalStatus,
    pub created_at: f64,
    pub expires_at: f64,
    pub resolved_at: Option<f64>,
    pub resolved_by: Option<String>,
}

impl ApprovalRequest {
    pub fn is_expired(&self) -> bool {
        now_secs() > self.expires_at
    }

    /// Formats a redacted, signature-free JSON view safe to display in the desktop approval UI.
    pub fn to_public_json(&self) -> Value {
        serde_json::json!({
            "request_id": self.request_id,
            "approval_id": self.approval_id,
            "user_id": self.user_id,
            "session_id": self.session_id,
            "tool_name": self.tool_name,
            "arguments": redact_secrets(&self.arguments),
            "args_hash": self.args_hash,
            "risk_level": self.risk_level.as_str(),
            "status": self.status,
            "created_at": self.created_at,
            "expires_at": self.expires_at,
            "is_expired": self.is_expired(),
            "resolved_at": self.resolved_at,
            "resolved_by": self.resolved_by,
        })
    }
}

/// Cryptographic human-in-the-loop authorization engine.
///
/// Generates single-use UUIDv4 tickets bound with HMAC-SHA256 to
/// `(approval_id, tool_name, args_hash, user_id, session_id)`, preventing
/// cross-user reuse, cross-session reuse, argument tampering, and replay attacks.
#[derive(Debug)]
pub struct ApprovalManager {
    requests: DashMap<String, ApprovalRequest>,
    hmac_key: [u8; 32],
    default_ttl_secs: f64,
}

impl Default for ApprovalManager {
    fn default() -> Self {
        Self::new(120.0)
    }
}

impl ApprovalManager {
    pub fn new(default_ttl_secs: f64) -> Self {
        // Ephemeral 256-bit OS CSPRNG signing key per process lifetime:
        // restarts automatically invalidate prior in-memory approvals fail-closed.
        let mut key = [0u8; 32];
        let u1 = Uuid::new_v4();
        let u2 = Uuid::new_v4();
        key[..16].copy_from_slice(u1.as_bytes());
        key[16..].copy_from_slice(u2.as_bytes());
        Self {
            requests: DashMap::new(),
            hmac_key: key,
            default_ttl_secs,
        }
    }

    /// Computes the HMAC-SHA256 hex signature binding ticket metadata and canonical argument hash.
    fn sign_binding(
        &self,
        approval_id: &str,
        tool_name: &str,
        args_hash: &str,
        user_id: &str,
        session_id: &str,
    ) -> String {
        let mut mac = match HmacSha256::new_from_slice(&self.hmac_key) {
            Ok(m) => m,
            Err(_) => return String::new(),
        };
        let canonical_binding =
            format!("{approval_id}|{tool_name}|{args_hash}|{user_id}|{session_id}");
        mac.update(canonical_binding.as_bytes());
        hex_lower(&mac.finalize().into_bytes())
    }

    /// Create a single-use expiring approval ticket for a sensitive operation.
    #[allow(clippy::too_many_arguments)]
    pub fn create_request(
        &self,
        tool_name: &str,
        arguments: &Value,
        session_id: &str,
        user_id: &str,
        risk_level: RiskTier,
        ttl_seconds: Option<f64>,
        audit: Option<&SecurityAuditLogger>,
    ) -> ApprovalRequest {
        let approval_id = format!("appr_{}", Uuid::new_v4().simple());
        let args_hash = canonical_args_hash(arguments);
        let sig = self.sign_binding(&approval_id, tool_name, &args_hash, user_id, session_id);
        let now = now_secs();
        let ttl = ttl_seconds.unwrap_or(self.default_ttl_secs);

        let req = ApprovalRequest {
            request_id: approval_id.clone(),
            approval_id: approval_id.clone(),
            user_id: user_id.to_string(),
            session_id: session_id.to_string(),
            tool_name: tool_name.to_string(),
            arguments: arguments.clone(),
            args_hash,
            signature_hex: sig,
            risk_level,
            status: ApprovalStatus::Pending,
            created_at: now,
            expires_at: now + ttl,
            resolved_at: None,
            resolved_by: None,
        };
        self.requests.insert(approval_id.clone(), req.clone());

        if let Some(log) = audit {
            log.log_event(AuditEventInput {
                event_type: "APPROVAL_REQUEST_CREATED",
                actor: user_id,
                session_id,
                request_id: None,
                tool_name: Some(tool_name),
                arguments: Some(arguments),
                risk_level: Some(risk_level.as_str()),
                approval_id: Some(&approval_id),
                status: "PENDING",
                details: BTreeMap::new(),
            });
        }

        req
    }

    /// Record an explicit human approval or denial after verifying approver RBAC rights.
    pub fn resolve_request(
        &self,
        approval_id: &str,
        approved: bool,
        actor: &str,
        identity: &IdentityManager,
        audit: Option<&SecurityAuditLogger>,
    ) -> Result<ApprovalStatus, String> {
        // Verify human approver privilege before mutating ticket state.
        if !identity.can_user_approve(actor, audit) {
            return Err(format!(
                "User '{actor}' is not authorized to grant approvals."
            ));
        }

        // Hold the DashMap shard lock across all state checks so concurrent consumers cannot race.
        let mut entry = self
            .requests
            .get_mut(approval_id)
            .ok_or_else(|| format!("Approval ticket '{approval_id}' not found."))?;

        if entry.status != ApprovalStatus::Pending {
            return Err(format!(
                "Approval ticket '{approval_id}' is already {:?}",
                entry.status
            ));
        }
        if entry.is_expired() {
            entry.status = ApprovalStatus::Expired;
            return Err(format!("Approval ticket '{approval_id}' has expired."));
        }

        let new_status = if approved {
            ApprovalStatus::Approved
        } else {
            ApprovalStatus::Denied
        };
        entry.status = new_status;
        entry.resolved_at = Some(now_secs());
        entry.resolved_by = Some(actor.to_string());

        if let Some(log) = audit {
            log.log_event(AuditEventInput {
                event_type: if approved {
                    "APPROVAL_APPROVED"
                } else {
                    "APPROVAL_DENIED"
                },
                actor,
                session_id: &entry.session_id,
                request_id: None,
                tool_name: Some(&entry.tool_name),
                arguments: Some(&entry.arguments),
                risk_level: Some(entry.risk_level.as_str()),
                approval_id: Some(approval_id),
                status: if approved { "APPROVED" } else { "DENIED" },
                details: BTreeMap::new(),
            });
        }

        Ok(new_status)
    }

    /// Cancel a pending or unconsumed approved ticket.
    pub fn cancel_request(&self, approval_id: &str, actor: &str) -> Result<(), String> {
        // Hold the DashMap shard lock across all state checks so concurrent consumers cannot race.
        let mut entry = self
            .requests
            .get_mut(approval_id)
            .ok_or_else(|| format!("Approval ticket '{approval_id}' not found."))?;
        if entry.status != ApprovalStatus::Pending && entry.status != ApprovalStatus::Approved {
            return Err("Only pending or unconsumed requests can be cancelled.".to_string());
        }
        entry.status = ApprovalStatus::Cancelled;
        entry.resolved_at = Some(now_secs());
        entry.resolved_by = Some(actor.to_string());
        Ok(())
    }

    /// Revoke all pending or unconsumed approved tickets whose `tool_name` starts with `prefix`.
    /// Used by the emergency Kill Switch to atomically invalidate every raw computer-use grant.
    pub fn revoke_by_prefix(&self, prefix: &str, actor: &str) -> usize {
        let now = now_secs();
        let mut revoked = 0usize;
        for mut entry in self.requests.iter_mut() {
            if entry.tool_name.starts_with(prefix)
                && matches!(
                    entry.status,
                    ApprovalStatus::Pending | ApprovalStatus::Approved
                )
            {
                entry.status = ApprovalStatus::Cancelled;
                entry.resolved_at = Some(now);
                entry.resolved_by = Some(actor.to_string());
                revoked += 1;
            }
        }
        revoked
    }

    /// Atomically verify ticket state, expiration, argument hash, user, session, tool,
    /// and HMAC signature using constant-time comparison, then consume the token once.
    pub fn verify_and_consume(
        &self,
        approval_id: &str,
        arguments: &Value,
        tool_name: Option<&str>,
        session_id: Option<&str>,
        user_id: Option<&str>,
        audit: Option<&SecurityAuditLogger>,
    ) -> Result<(), String> {
        // Hold the DashMap shard lock across all state checks so concurrent consumers cannot race.
        let mut entry = self
            .requests
            .get_mut(approval_id)
            .ok_or_else(|| format!("Approval ticket '{approval_id}' not found."))?;

        if entry.status == ApprovalStatus::Consumed {
            return Err(format!(
                "Replay attack detected: Approval ticket '{approval_id}' has already been consumed."
            ));
        }
        if entry.status == ApprovalStatus::Cancelled {
            return Err(format!("Approval ticket '{approval_id}' was cancelled."));
        }
        if entry.status == ApprovalStatus::Denied {
            return Err(format!("Approval ticket '{approval_id}' was denied."));
        }
        if entry.status != ApprovalStatus::Approved {
            return Err(format!(
                "Approval ticket '{approval_id}' is not approved (status: {:?}).",
                entry.status
            ));
        }
        if entry.is_expired() {
            entry.status = ApprovalStatus::Expired;
            return Err(format!("Approval ticket '{approval_id}' has expired."));
        }

        if let Some(tn) = tool_name {
            if entry.tool_name != tn {
                return Err(format!(
                    "Approval token was issued for tool '{}', not '{tn}'.",
                    entry.tool_name
                ));
            }
        }
        if let Some(uid) = user_id {
            if entry.user_id != uid {
                return Err(format!(
                    "Approval token was issued for user '{}', not '{uid}'.",
                    entry.user_id
                ));
            }
        }
        if let Some(sid) = session_id {
            if entry.session_id != sid {
                return Err(format!(
                    "Approval token was issued for session '{}', not '{sid}'.",
                    entry.session_id
                ));
            }
        }

        // Verify canonical argument digest to prevent post-approval parameter substitution.
        let actual_hash = canonical_args_hash(arguments);
        if actual_hash != entry.args_hash {
            return Err("Arguments have been modified since approval was granted.".to_string());
        }

        // Constant-time HMAC verification against tampered in-memory state
        let expected_sig = self.sign_binding(
            &entry.approval_id,
            &entry.tool_name,
            &entry.args_hash,
            &entry.user_id,
            &entry.session_id,
        );
        if expected_sig
            .as_bytes()
            .ct_eq(entry.signature_hex.as_bytes())
            .unwrap_u8()
            != 1
        {
            return Err("Cryptographic HMAC binding mismatch.".to_string());
        }

        // Consume atomically while holding the DashMap shard write guard
        entry.status = ApprovalStatus::Consumed;

        if let Some(log) = audit {
            log.log_event(AuditEventInput {
                event_type: "PROTECTED_ACTION_EXECUTED",
                actor: &entry.user_id,
                session_id: &entry.session_id,
                request_id: None,
                tool_name: Some(&entry.tool_name),
                arguments: Some(arguments),
                risk_level: Some(entry.risk_level.as_str()),
                approval_id: Some(approval_id),
                status: "CONSUMED",
                details: BTreeMap::new(),
            });
        }

        Ok(())
    }

    /// List all active, non-expired pending approval requests for the desktop inbox.
    pub fn list_pending(&self) -> Vec<ApprovalRequest> {
        self.requests
            .iter()
            .filter(|r| r.status == ApprovalStatus::Pending && !r.is_expired())
            .map(|r| r.clone())
            .collect()
    }

    /// Count active pending approval requests.
    pub fn pending_count(&self) -> usize {
        self.requests
            .iter()
            .filter(|r| r.status == ApprovalStatus::Pending && !r.is_expired())
            .count()
    }

    /// Invalidate all tokens on clean startup/reset and return count removed.
    pub fn reset_on_startup(&self) -> usize {
        let count = self.requests.len();
        self.requests.clear();
        count
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn binds_arguments_user_session_tool_and_blocks_replay() {
        let id = IdentityManager::new();
        let mgr = ApprovalManager::new(120.0);
        let args = json!({"path": "C:\\safe\\file.txt"});
        let req = mgr.create_request(
            "delete_path",
            &args,
            "sess_a",
            "primary_user",
            RiskTier::High,
            None,
            None,
        );

        // Unauthorized approver blocked
        assert!(mgr
            .resolve_request(&req.approval_id, true, "usr_automation", &id, None)
            .is_err());

        // Authorized approver succeeds
        assert_eq!(
            mgr.resolve_request(&req.approval_id, true, "primary_user", &id, None)
                .expect("resolve"),
            ApprovalStatus::Approved
        );

        // Tampered args rejected
        assert!(mgr
            .verify_and_consume(
                &req.approval_id,
                &json!({"path": "C:\\Windows\\cmd.exe"}),
                None,
                None,
                None,
                None
            )
            .is_err());

        // Wrong session / wrong tool / wrong user rejected
        assert!(mgr
            .verify_and_consume(
                &req.approval_id,
                &args,
                Some("write_file"),
                None,
                None,
                None
            )
            .is_err());
        assert!(mgr
            .verify_and_consume(&req.approval_id, &args, None, Some("sess_b"), None, None)
            .is_err());
        assert!(mgr
            .verify_and_consume(
                &req.approval_id,
                &args,
                None,
                None,
                Some("usr_automation"),
                None
            )
            .is_err());

        // Exact valid verify succeeds once
        assert!(mgr
            .verify_and_consume(
                &req.approval_id,
                &args,
                Some("delete_path"),
                Some("sess_a"),
                Some("primary_user"),
                None
            )
            .is_ok());

        // Replay blocked
        let replay = mgr
            .verify_and_consume(
                &req.approval_id,
                &args,
                Some("delete_path"),
                Some("sess_a"),
                Some("primary_user"),
                None,
            )
            .expect_err("replay must fail");
        assert!(replay.contains("Replay attack detected"));
    }

    #[test]
    fn atomic_consumption_under_20_concurrent_threads() {
        let id = IdentityManager::new();
        let mgr = Arc::new(ApprovalManager::new(120.0));
        let args = json!({"path": "C:\\tmp\\race.txt"});
        let req = mgr.create_request(
            "delete_path",
            &args,
            "sess_1",
            "primary_user",
            RiskTier::High,
            None,
            None,
        );
        mgr.resolve_request(&req.approval_id, true, "primary_user", &id, None)
            .expect("approve");

        let mut handles = Vec::new();
        for _ in 0..20 {
            let m = Arc::clone(&mgr);
            let aid = req.approval_id.clone();
            let a = args.clone();
            handles.push(thread::spawn(move || {
                m.verify_and_consume(&aid, &a, None, None, None, None)
                    .is_ok()
            }));
        }

        let wins = handles
            .into_iter()
            .filter_map(|h| h.join().ok())
            .filter(|&ok| ok)
            .count();
        assert_eq!(wins, 1);
    }

    #[test]
    fn rejects_corrupted_hmac_signature_and_revokes_by_prefix() {
        let id = IdentityManager::new();
        let mgr = ApprovalManager::new(120.0);
        let args = json!({"hwnd": 42, "text_sha256": "abc"});
        let req = mgr.create_request(
            "computer.enter_text",
            &args,
            "sess_1",
            "primary_user",
            RiskTier::High,
            None,
            None,
        );
        mgr.resolve_request(&req.approval_id, true, "primary_user", &id, None)
            .expect("approve");
        // Tamper stored HMAC signature directly in memory
        if let Some(mut entry) = mgr.requests.get_mut(&req.approval_id) {
            entry.signature_hex = "0".repeat(64);
        }
        let err = mgr
            .verify_and_consume(
                &req.approval_id,
                &args,
                Some("computer.enter_text"),
                Some("sess_1"),
                Some("primary_user"),
                None,
            )
            .expect_err("tampered HMAC must fail closed");
        assert!(err.contains("HMAC"));

        let req2 = mgr.create_request(
            "computer.click_element",
            &json!({"hwnd": 99}),
            "sess_1",
            "primary_user",
            RiskTier::High,
            None,
            None,
        );
        assert_eq!(mgr.revoke_by_prefix("computer.", "kill_switch"), 2);
        let rev_err = mgr
            .resolve_request(&req2.approval_id, true, "primary_user", &id, None)
            .expect_err("revoked ticket cannot be approved");
        assert!(rev_err.contains("Cancelled"));
    }
}
