//! Concurrent session registry enforcing user ownership, TTL expiration, and revocation.
//!
//! Role in SON: Called by `create_trusted_context`, `son-ipc` handshakes, and workflow handlers
//! to issue and validate `sess_*` identifiers.
//! Invariants:
//! - Sessions are stored in a `DashMap` keyed by `session_id` for lock-free sharded concurrency.
//! - Cross-user session access is rejected and logged as `CROSS_USER_SESSION_REJECTED`.
//! - Expired sessions are marked `SessionStatus::Expired` lazily upon validation.

use crate::audit::{AuditEventInput, SecurityAuditLogger};
use crate::identity::IdentityManager;
use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

/// Lifecycle state of an authenticated user session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SessionStatus {
    Active,
    Expired,
    Revoked,
}

/// In-memory session record binding a `session_id` to a canonical user and interface.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionRecord {
    pub session_id: String,
    pub user_id: String,
    pub canonical_user_id: String,
    pub interface_type: String,
    pub created_at: f64,
    pub expires_at: f64,
    pub status: SessionStatus,
    pub last_activity: f64,
}

impl SessionRecord {
    pub fn is_expired(&self) -> bool {
        now_secs() > self.expires_at
    }
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Concurrent session lifecycle manager with cross-user isolation, TTL, and revocation.
#[derive(Debug)]
pub struct SessionManager {
    sessions: DashMap<String, SessionRecord>,
    default_ttl_secs: f64,
}

impl Default for SessionManager {
    fn default() -> Self {
        Self::new(3600.0)
    }
}

impl SessionManager {
    pub fn new(default_ttl_secs: f64) -> Self {
        Self {
            sessions: DashMap::new(),
            default_ttl_secs,
        }
    }

    /// Creates a new active session for a validated non-guest user and optionally audits it.
    pub fn create_session(
        &self,
        user_id: &str,
        interface_type: &str,
        ttl_seconds: Option<f64>,
        identity: &IdentityManager,
        audit: Option<&SecurityAuditLogger>,
    ) -> Result<SessionRecord, String> {
        let canon = identity
            .resolve_user_id(user_id)
            .ok_or_else(|| format!("Cannot create session for invalid user '{user_id}'."))?;
        if !identity.is_valid_user(&canon) {
            return Err(format!("User '{user_id}' is inactive or unauthorized."));
        }

        let sid = format!("sess_{}", Uuid::new_v4().simple());
        let now = now_secs();
        let ttl = ttl_seconds.unwrap_or(self.default_ttl_secs);
        let rec = SessionRecord {
            session_id: sid.clone(),
            user_id: user_id.to_string(),
            canonical_user_id: canon.clone(),
            interface_type: interface_type.to_string(),
            created_at: now,
            expires_at: now + ttl,
            status: SessionStatus::Active,
            last_activity: now,
        };
        self.sessions.insert(sid.clone(), rec.clone());

        if let Some(log) = audit {
            let mut details = BTreeMap::new();
            details.insert(
                "interface".to_string(),
                Value::String(interface_type.to_string()),
            );
            log.log_event(AuditEventInput {
                event_type: "SESSION_CREATED",
                actor: &canon,
                session_id: &sid,
                request_id: None,
                tool_name: None,
                arguments: None,
                risk_level: Some("LOW"),
                approval_id: None,
                status: "ACTIVE",
                details,
            });
        }

        Ok(rec)
    }

    /// Validate ownership/liveness if `session_id` exists, or register it strictly for valid `user_id`.
    pub fn ensure_session(
        &self,
        session_id: &str,
        user_id: &str,
        interface_type: &str,
        identity: &IdentityManager,
    ) -> Result<SessionRecord, String> {
        if self.sessions.contains_key(session_id) {
            return self.validate_session(session_id, user_id, identity, None);
        }
        let canon = identity
            .resolve_user_id(user_id)
            .ok_or_else(|| format!("Invalid user '{user_id}'."))?;
        if !identity.is_valid_user(&canon) {
            return Err(format!("User '{user_id}' is inactive or unauthorized."));
        }
        let now = now_secs();
        let rec = SessionRecord {
            session_id: session_id.to_string(),
            user_id: user_id.to_string(),
            canonical_user_id: canon,
            interface_type: interface_type.to_string(),
            created_at: now,
            expires_at: now + self.default_ttl_secs,
            status: SessionStatus::Active,
            last_activity: now,
        };
        self.sessions.insert(session_id.to_string(), rec.clone());
        Ok(rec)
    }

    /// Validate ownership, status, and expiration for `session_id` and `user_id`.
    pub fn validate_session(
        &self,
        session_id: &str,
        user_id: &str,
        identity: &IdentityManager,
        audit: Option<&SecurityAuditLogger>,
    ) -> Result<SessionRecord, String> {
        let mut entry = self
            .sessions
            .get_mut(session_id)
            .ok_or_else(|| format!("Session '{session_id}' not found."))?;

        if entry.status == SessionStatus::Revoked {
            return Err(format!("Session '{session_id}' has been revoked."));
        }
        if entry.is_expired() {
            entry.status = SessionStatus::Expired;
            return Err(format!("Session '{session_id}' has expired."));
        }

        // Compare resolved canonical user IDs so aliases (e.g. "father" vs "usr_primary") match cleanly.
        let caller_canon = identity
            .resolve_user_id(user_id)
            .unwrap_or_else(|| user_id.to_string());
        if entry.canonical_user_id != caller_canon {
            if let Some(log) = audit {
                log.log_event(AuditEventInput {
                    event_type: "CROSS_USER_SESSION_REJECTED",
                    actor: user_id,
                    session_id,
                    request_id: None,
                    tool_name: None,
                    arguments: None,
                    risk_level: Some("HIGH"),
                    approval_id: None,
                    status: "BLOCKED",
                    details: BTreeMap::new(),
                });
            }
            return Err(format!(
                "Security violation: Session '{session_id}' belongs to user '{}', not '{user_id}'.",
                entry.canonical_user_id
            ));
        }

        entry.last_activity = now_secs();
        let cloned = entry.clone();

        if let Some(log) = audit {
            log.log_event(AuditEventInput {
                event_type: "SESSION_VALIDATED",
                actor: &cloned.canonical_user_id,
                session_id,
                request_id: None,
                tool_name: None,
                arguments: None,
                risk_level: Some("LOW"),
                approval_id: None,
                status: "VALID",
                details: BTreeMap::new(),
            });
        }

        Ok(cloned)
    }

    /// Marks an existing session as `Revoked` so subsequent validations fail immediately.
    pub fn revoke_session(&self, session_id: &str) -> bool {
        if let Some(mut entry) = self.sessions.get_mut(session_id) {
            entry.status = SessionStatus::Revoked;
            return true;
        }
        false
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn rejects_cross_user_expired_and_revoked_sessions() {
        let id = IdentityManager::new();
        let mgr = SessionManager::new(3600.0);

        let s1 = mgr
            .create_session("primary_user", "desktop", None, &id, None)
            .expect("session");
        assert!(mgr
            .validate_session(&s1.session_id, "father", &id, None)
            .is_ok());
        assert!(mgr
            .validate_session(&s1.session_id, "usr_automation", &id, None)
            .is_err());

        assert!(mgr.revoke_session(&s1.session_id));
        assert!(mgr
            .validate_session(&s1.session_id, "primary_user", &id, None)
            .is_err());

        let short = mgr
            .create_session("primary_user", "cli", Some(0.01), &id, None)
            .expect("short session");
        thread::sleep(Duration::from_millis(30));
        assert!(mgr
            .validate_session(&short.session_id, "primary_user", &id, None)
            .is_err());
    }
}
