//! Error definitions for `son-automation`.
//!
//! # Role in SON
//! Provides typed failures for routine persistence, state-machine validation, autonomy/security
//! policy denials, symlink/path-boundary violations, DST/timezone schedule errors, and backpressure
//! quotas.
//!
//! # Invariants
//! Corrupted SQLite rows (`CorruptedRecord`) identify the offending `routine_id` or `run_id` so
//! `AutomationStore::list_routines_safe` can isolate bad rows without crashing healthy routines.

use thiserror::Error;

/// Unified error type for `son-automation`.
#[derive(Debug, Error)]
pub enum AutomationError {
    /// Requested routine ID does not exist in `AutomationStore`.
    #[error("Routine '{0}' not found")]
    NotFound(String),

    /// Requested routine run ID does not exist in `AutomationStore`.
    #[error("Run '{0}' not found")]
    RunNotFound(String),

    /// Caller-supplied routine parameters, trigger settings, or deduplication failed validation.
    #[error("Validation error: {0}")]
    Validation(String),

    /// Attempted an illegal transition in `can_transition_routine_state`.
    #[error("Invalid routine state transition from '{from}' to '{to}'")]
    InvalidTransition { from: String, to: String },

    /// Autonomy profile, approval policy, prohibited tool, or user authorization denied the action.
    #[error("Autonomy or security policy denied operation: {0}")]
    PolicyDenied(String),

    /// Monitored or target path escaped canonicalized `allowed_roots` or traversed a symlink/reparse point.
    #[error("Authorized filesystem root boundary violation: {0}")]
    PathBoundary(String),

    /// Invalid timezone string, calendar bounds, or RFC 3339 timestamp.
    #[error("Timezone or schedule error: {0}")]
    Schedule(String),

    /// Active routine cap, daily run quota, payload size cap, or trigger queue backpressure hit.
    #[error("Resource quota or queue limit reached: {0}")]
    QuotaExceeded(String),

    /// Deserialization or enum parsing failed for a persisted routine or run row.
    #[error("Corrupted routine record '{id}': {reason}")]
    CorruptedRecord { id: String, reason: String },

    /// Underlying SQLite failure.
    #[error("Database error: {0}")]
    Database(#[from] rusqlite::Error),

    /// JSON serialization/deserialization error.
    #[error("Serialization error: {0}")]
    Json(#[from] serde_json::Error),

    /// Underlying filesystem I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
