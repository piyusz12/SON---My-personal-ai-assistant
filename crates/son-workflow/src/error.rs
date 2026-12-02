use crate::state::{StepStatus, WorkflowState};
use thiserror::Error;

/// Unified error type for SON V4 Workflow Engine operations.
#[derive(Debug, Error)]
pub enum WorkflowError {
    #[error("Workflow '{0}' not found")]
    NotFound(String),

    #[error("Step '{step_id}' not found in workflow '{workflow_id}'")]
    StepNotFound {
        workflow_id: String,
        step_id: String,
    },

    #[error("Invalid workflow state transition from {from} to {to}")]
    InvalidTransition {
        from: WorkflowState,
        to: WorkflowState,
    },

    #[error("Invalid step state transition in '{step_id}' from {from} to {to}")]
    InvalidStepTransition {
        step_id: String,
        from: StepStatus,
        to: StepStatus,
    },

    #[error("Workflow plan validation failed: {0}")]
    ValidationFailed(String),

    #[error("Workflow DAG error: {0}")]
    DagError(String),

    #[error("Security policy or approval check failed: {0}")]
    SecurityRejected(String),

    #[error("Workflow planning failed: {0}")]
    PlanningFailed(String),

    #[error("SQLite persistence error: {0}")]
    Storage(#[from] rusqlite::Error),

    #[error("Serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("Authorization denied: {0}")]
    Unauthorized(String),
}
