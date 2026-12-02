use thiserror::Error;

#[derive(Debug, Error)]
pub enum AutomationError {
    #[error("Routine '{0}' not found")]
    NotFound(String),

    #[error("Run '{0}' not found")]
    RunNotFound(String),

    #[error("Validation error: {0}")]
    Validation(String),

    #[error("Invalid routine state transition from '{from}' to '{to}'")]
    InvalidTransition { from: String, to: String },

    #[error("Autonomy or security policy denied operation: {0}")]
    PolicyDenied(String),

    #[error("Authorized filesystem root boundary violation: {0}")]
    PathBoundary(String),

    #[error("Timezone or schedule error: {0}")]
    Schedule(String),

    #[error("Resource quota or queue limit reached: {0}")]
    QuotaExceeded(String),

    #[error("Corrupted routine record '{id}': {reason}")]
    CorruptedRecord { id: String, reason: String },

    #[error("Database error: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("Serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
