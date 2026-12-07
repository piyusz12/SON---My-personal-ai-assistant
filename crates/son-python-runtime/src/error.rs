//! Structured error types for the managed Python worker runtime.
//!
//! Maps low-level discovery, manifest, framing, timeout, crash, and permission errors
//! cleanly onto SON V4.5 `OperationErrorClass` categories so circuit breakers and
//! `HealthMonitor` never confuse permanent configuration/dependency gaps with transient crashes.

use son_telemetry::OperationErrorClass;
use thiserror::Error;

/// Errors returned while discovering runtimes, validating manifests, or executing worker requests.
#[derive(Debug, Error)]
pub enum PythonRuntimeError {
    #[error("Python runtime unavailable: {0}")]
    RuntimeUnavailable(String),

    #[error("Unsupported Python version {found} at '{path}': requires >= {minimum} and < {maximum_exclusive}.")]
    UnsupportedPythonVersion {
        path: String,
        found: String,
        minimum: String,
        maximum_exclusive: String,
    },

    #[error("Invalid worker manifest for '{worker_id}': {reason}")]
    ManifestInvalid { worker_id: String, reason: String },

    #[error("Unknown Python worker '{0}'.")]
    WorkerNotFound(String),

    #[error("Python worker '{0}' is disabled.")]
    WorkerDisabled(String),

    #[error("Worker '{worker_id}' does not support operation '{operation}'.")]
    UnknownOperation {
        worker_id: String,
        operation: String,
    },

    #[error("Security Error: worker permission denied: {0}")]
    PermissionDenied(String),

    #[error("Invalid worker request: {0}")]
    InvalidRequest(String),

    #[error("Invalid worker response from '{worker_id}': {reason}")]
    InvalidResponse { worker_id: String, reason: String },

    #[error("Worker IPC frame ({bytes} bytes) exceeds limit ({limit} bytes).")]
    MessageTooLarge { bytes: usize, limit: usize },

    #[error("Worker protocol version mismatch: expected '{expected}', got '{actual}'.")]
    ProtocolVersionMismatch { expected: String, actual: String },

    #[error("Worker '{worker_id}' timed out after {timeout_ms} ms.")]
    Timeout { worker_id: String, timeout_ms: u64 },

    #[error("Worker '{worker_id}' operation was cancelled.")]
    Cancelled { worker_id: String },

    #[error("Worker '{worker_id}' crashed ({detail}).")]
    WorkerCrashed { worker_id: String, detail: String },

    #[error("Worker '{worker_id}' circuit breaker is open: {reason}")]
    CircuitBreakerOpen { worker_id: String, reason: String },

    #[error("Worker '{worker_id}' missing required dependencies: {details}")]
    DependencyMissing { worker_id: String, details: String },

    #[error("Worker operation '{operation}' failed: {message}")]
    OperationFailed {
        operation: String,
        category: String,
        message: String,
    },

    #[error("I/O error in Python worker runtime: {0}")]
    Io(#[from] std::io::Error),
}

impl PythonRuntimeError {
    /// Classifies the error so supervisors and circuit breakers apply bounded retry rules properly.
    pub fn error_class(&self) -> OperationErrorClass {
        match self {
            Self::RuntimeUnavailable(_)
            | Self::UnsupportedPythonVersion { .. }
            | Self::DependencyMissing { .. } => OperationErrorClass::MissingDependency,
            Self::ManifestInvalid { .. }
            | Self::WorkerNotFound(_)
            | Self::WorkerDisabled(_)
            | Self::UnknownOperation { .. }
            | Self::InvalidRequest(_) => OperationErrorClass::Configuration,
            Self::PermissionDenied(_) => OperationErrorClass::Authentication,
            Self::Timeout { .. } | Self::Cancelled { .. } | Self::WorkerCrashed { .. } => {
                OperationErrorClass::ProcessTerminated
            }
            Self::CircuitBreakerOpen { .. }
            | Self::InvalidResponse { .. }
            | Self::MessageTooLarge { .. }
            | Self::ProtocolVersionMismatch { .. }
            | Self::Io(_) => OperationErrorClass::Transient,
            Self::OperationFailed { category, .. } => {
                let lower = category.to_ascii_lowercase();
                if lower.contains("permission") || lower.contains("security") {
                    OperationErrorClass::Authentication
                } else if lower.contains("dependency") || lower.contains("missing_package") {
                    OperationErrorClass::MissingDependency
                } else if lower.contains("size_limit") || lower.contains("memory") {
                    OperationErrorClass::ResourceExhaustion
                } else if lower.contains("timeout") || lower.contains("cancel") {
                    OperationErrorClass::ProcessTerminated
                } else if lower.contains("invalid")
                    || lower.contains("malformed")
                    || lower.contains("corrupt")
                    || lower.contains("unsupported")
                    || lower.contains("not_found")
                {
                    OperationErrorClass::Permanent
                } else {
                    OperationErrorClass::Transient
                }
            }
        }
    }
}
