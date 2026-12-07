//! Principal directory, alias resolution, and approval RBAC checks.
//!
//! Role in SON: Resolves raw caller strings (e.g. `"dad"`, `"desktop_agent"`, `"usr_primary"`)
//! into canonical `usr_*` identities and verifies whether an actor can execute tools or
//! approve high-risk actions.
//! Invariants:
//! - Uses `parking_lot::RwLock` maps for concurrent reads across IPC/workflow/execution threads.
//! - `usr_guest` (`UserRole::Guest`) is registered for explicit tracking but fails `is_valid_user`.
//! - Unauthorized approval attempts are logged as `UNAUTHORIZED_APPROVER_ATTEMPT` when an audit logger is given.

use crate::audit::{AuditEventInput, SecurityAuditLogger};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

/// Authorization tier assigned to a SON principal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserRole {
    Admin,
    Operator,
    User,
    System,
    Guest,
}

/// Registered identity record and capability flags for a principal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserProfile {
    pub user_id: String,
    pub display_name: String,
    pub role: UserRole,
    pub is_active: bool,
    pub can_approve: bool,
    pub permissions: HashSet<String>,
    pub created_at: f64,
}

/// Centralized identity provider managing principals, role permissions, and approver rights.
#[derive(Debug)]
pub struct IdentityManager {
    users: RwLock<HashMap<String, UserProfile>>,
    aliases: RwLock<HashMap<String, String>>,
}

impl Default for IdentityManager {
    fn default() -> Self {
        Self::new()
    }
}

impl IdentityManager {
    pub fn new() -> Self {
        let mgr = Self {
            users: RwLock::new(HashMap::new()),
            aliases: RwLock::new(HashMap::new()),
        };
        mgr.init_default_principals();
        mgr
    }

    fn now_secs() -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0)
    }

    fn register_internal(&self, profile: UserProfile, alias_list: &[&str]) {
        let canonical = profile.user_id.clone();
        self.users.write().insert(canonical.clone(), profile);
        let mut aliases = self.aliases.write();
        aliases.insert(canonical.to_ascii_lowercase(), canonical.clone());
        for alias in alias_list {
            aliases.insert(alias.to_ascii_lowercase(), canonical.clone());
        }
    }

    /// Seeds the built-in desktop admin, automation, WhatsApp, system-agent, and guest principals.
    fn init_default_principals(&self) {
        let now = Self::now_secs();
        self.register_internal(
            UserProfile {
                user_id: "usr_primary".to_string(),
                display_name: "Dad".to_string(),
                role: UserRole::Admin,
                is_active: true,
                can_approve: true,
                permissions: ["*", "system:admin", "tools:execute", "approvals:grant"]
                    .into_iter()
                    .map(str::to_string)
                    .collect(),
                created_at: now,
            },
            &[
                "primary_user",
                "father",
                "dad",
                "son_desktop_user",
                "user",
                "admin",
            ],
        );

        self.register_internal(
            UserProfile {
                user_id: "usr_automation".to_string(),
                display_name: "Automation Engine".to_string(),
                role: UserRole::Operator,
                is_active: true,
                can_approve: false,
                permissions: ["tools:execute", "automation:run"]
                    .into_iter()
                    .map(str::to_string)
                    .collect(),
                created_at: now,
            },
            &["automation_scheduler", "automation"],
        );

        self.register_internal(
            UserProfile {
                user_id: "usr_whatsapp".to_string(),
                display_name: "WhatsApp Bridge".to_string(),
                role: UserRole::User,
                is_active: true,
                can_approve: false,
                permissions: ["tools:execute", "whatsapp:send"]
                    .into_iter()
                    .map(str::to_string)
                    .collect(),
                created_at: now,
            },
            &["whatsapp_user"],
        );

        self.register_internal(
            UserProfile {
                user_id: "usr_system_agent".to_string(),
                display_name: "System Agent".to_string(),
                role: UserRole::System,
                is_active: true,
                can_approve: false,
                permissions: ["tools:execute"].into_iter().map(str::to_string).collect(),
                created_at: now,
            },
            &["desktop_agent", "internet_agent", "core_brain", "agent"],
        );

        self.register_internal(
            UserProfile {
                user_id: "usr_guest".to_string(),
                display_name: "Guest".to_string(),
                role: UserRole::Guest,
                is_active: true,
                can_approve: false,
                permissions: HashSet::new(),
                created_at: now,
            },
            &["guest", "anonymous"],
        );
    }

    /// Registers a custom principal and its lowercase lookup aliases at runtime.
    pub fn register_user(
        &self,
        user_id: &str,
        display_name: &str,
        role: UserRole,
        can_approve: bool,
        aliases: &[&str],
    ) {
        let perms = if role == UserRole::Admin {
            ["*", "system:admin", "tools:execute", "approvals:grant"]
                .into_iter()
                .map(str::to_string)
                .collect()
        } else {
            ["tools:execute"].into_iter().map(str::to_string).collect()
        };
        self.register_internal(
            UserProfile {
                user_id: user_id.to_string(),
                display_name: display_name.to_string(),
                role,
                is_active: true,
                can_approve,
                permissions: perms,
                created_at: Self::now_secs(),
            },
            aliases,
        );
    }

    /// Resolve raw identity string or alias into canonical `usr_*` identifier.
    pub fn resolve_user_id(&self, raw_user_id: &str) -> Option<String> {
        let clean = raw_user_id.trim().to_ascii_lowercase();
        if clean.is_empty() {
            return None;
        }
        self.aliases.read().get(&clean).cloned()
    }

    pub fn get_user(&self, raw_user_id: &str) -> Option<UserProfile> {
        let canon = self.resolve_user_id(raw_user_id)?;
        self.users.read().get(&canon).cloned()
    }

    /// Returns `true` if the resolved principal exists, is active, and is not `Guest`.
    pub fn is_valid_user(&self, raw_user_id: &str) -> bool {
        self.get_user(raw_user_id)
            .is_some_and(|u| u.is_active && u.role != UserRole::Guest)
    }

    /// Verifies human approval privileges and audits unknown-actor approval attempts.
    pub fn can_user_approve(&self, raw_user_id: &str, audit: Option<&SecurityAuditLogger>) -> bool {
        let Some(profile) = self.get_user(raw_user_id) else {
            if let Some(log) = audit {
                let mut details = BTreeMap::new();
                details.insert(
                    "reason".to_string(),
                    Value::String("Unknown user attempted approval action".to_string()),
                );
                log.log_event(AuditEventInput {
                    event_type: "UNAUTHORIZED_APPROVER_ATTEMPT",
                    actor: raw_user_id,
                    session_id: "none",
                    request_id: None,
                    tool_name: None,
                    arguments: None,
                    risk_level: Some("HIGH"),
                    approval_id: None,
                    status: "DENIED",
                    details,
                });
            }
            return false;
        };
        profile.is_active && profile.can_approve
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn resolves_aliases_and_enforces_approver_privileges() {
        let mgr = IdentityManager::new();
        assert_eq!(
            mgr.resolve_user_id("Father").as_deref(),
            Some("usr_primary")
        );
        assert!(mgr.can_user_approve("primary_user", None));
        assert!(!mgr.can_user_approve("usr_automation", None));
        assert!(!mgr.is_valid_user("guest"));
    }
}
