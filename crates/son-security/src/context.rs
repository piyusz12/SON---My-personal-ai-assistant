//! Trusted request security context creation and interface validation.
//!
//! Role in SON: Produces `SecurityContext` instances for `son-core` and `son-ipc`
//! after verifying that the interface identifier is allowlisted and binding the
//! request to an active, user-owned `SessionRecord`.
//! Invariants:
//! - Only interfaces in `VALID_INTERFACE_IDENTIFIERS` are accepted.
//! - `create_trusted_context` always resolves canonical identities and validates/creates
//!   a backing session before returning an authenticated context.

use crate::identity::IdentityManager;
use crate::session::SessionManager;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;
use uuid::Uuid;

/// Allowlisted entry-point interfaces permitted to construct a `SecurityContext`.
pub const VALID_INTERFACE_IDENTIFIERS: &[&str] = &[
    "cli",
    "voice",
    "desktop",
    "desktop_gui",
    "whatsapp",
    "automation",
    "brain",
    "core_brain",
    "api",
    "router",
    "internet_agent",
    "desktop_agent",
    "test",
];

/// Errors raised when constructing or validating a `SecurityContext`.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SecurityContextError {
    #[error("Missing SecurityContext. Direct execution without security context is rejected.")]
    Missing,
    #[error("User ID must be a non-empty, authenticated identity string.")]
    EmptyUserId,
    #[error("Session ID must be a non-empty, trusted session identifier.")]
    EmptySessionId,
    #[error("Security Error: Unknown or unauthorized interface identifier: '{0}'.")]
    InvalidInterface(String),
    #[error("SecurityContext for user '{0}' is not authenticated.")]
    Unauthenticated(String),
    #[error("Session error: {0}")]
    SessionInvalid(String),
}

/// Immutable, application-generated security context propagated across all subsystems.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SecurityContext {
    pub user_id: String,
    pub canonical_user_id: String,
    pub session_id: String,
    pub request_id: String,
    pub interface_type: String,
    pub conversation_id: Option<String>,
    pub is_authenticated: bool,
    pub created_at: f64,
    pub metadata: BTreeMap<String, Value>,
}

/// Construct a validated `SecurityContext`, registering its session automatically when needed.
pub fn create_trusted_context(
    user_id: &str,
    interface_type: &str,
    session_id: Option<&str>,
    conversation_id: Option<String>,
    metadata: BTreeMap<String, Value>,
    identity: &IdentityManager,
    sessions: &SessionManager,
) -> Result<SecurityContext, SecurityContextError> {
    let clean_uid = user_id.trim();
    if clean_uid.is_empty() {
        return Err(SecurityContextError::EmptyUserId);
    }

    // Normalize interface names to lowercase before checking the static allowlist.
    let clean_iface = interface_type.trim().to_ascii_lowercase();
    if !VALID_INTERFACE_IDENTIFIERS.contains(&clean_iface.as_str()) {
        return Err(SecurityContextError::InvalidInterface(
            interface_type.to_string(),
        ));
    }

    // Reuse and verify ownership of an existing session ID, or mint a fresh one.
    let rec = match session_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(sid) => sessions
            .ensure_session(sid, clean_uid, &clean_iface, identity)
            .map_err(SecurityContextError::SessionInvalid)?,
        None => sessions
            .create_session(clean_uid, &clean_iface, None, identity, None)
            .map_err(SecurityContextError::SessionInvalid)?,
    };

    let created_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);

    Ok(SecurityContext {
        user_id: clean_uid.to_string(),
        canonical_user_id: rec.canonical_user_id,
        session_id: rec.session_id,
        request_id: format!("req_{}", Uuid::new_v4().simple()),
        interface_type: clean_iface,
        conversation_id,
        is_authenticated: true,
        created_at,
        metadata,
    })
}
