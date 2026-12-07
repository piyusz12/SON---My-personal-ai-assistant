//! Error definitions for `son-workflow`.
//!
//! # Role in SON
//! Defines typed error variants spanning workflow lookup, state-machine guardrails, DAG
//! validation, local LLM planning, HMAC approval/policy enforcement, and SQLite persistence.
//!
//! # Invariants
//! State-machine violations (`InvalidTransition`, `InvalidStepTransition`) and security denials
//! (`SecurityRejected`, `Unauthorized`) are kept distinct from storage/planning failures so callers
//! and recovery logic can react safely.

use crate::state::{StepStatus, WorkflowState};
use thiserror::Error;

/// Unified error type for SON V4 Workflow Engine operations.
#[derive(Debug, Error)]
pub enum WorkflowError {
    /// Requested workflow ID does not exist in SQLite.
    #[error("Workflow '{0}' not found")]
    NotFound(String),

    /// Requested step ID does not exist within the specified workflow.
    #[error("Step '{step_id}' not found in workflow '{workflow_id}'")]
    StepNotFound {
        workflow_id: String,
        step_id: String,
    },

    /// Attempted an illegal workflow-level state transition.
    #[error("Invalid workflow state transition from {from} to {to}")]
    InvalidTransition {
        from: WorkflowState,
        to: WorkflowState,
    },

    /// Attempted an illegal step-level status transition.
    #[error("Invalid step state transition in '{step_id}' from {from} to {to}")]
    InvalidStepTransition {
        step_id: String,
        from: StepStatus,
        to: StepStatus,
    },

    /// Plan schema, arguments, limits, or recovery precondition failed validation.
    #[error("Workflow plan validation failed: {0}")]
    ValidationFailed(String),

    /// DAG structure invalid (empty plan, duplicate IDs, unknown dependency, self-loop, or cycle).
    #[error("Workflow DAG error: {0}")]
    DagError(String),

    /// Policy check, HMAC binding, replay protection, or approval state verification failed.
    #[error("Security policy or approval check failed: {0}")]
    SecurityRejected(String),

    /// Local model selection, Ollama inference, or JSON plan extraction failed.
    #[error("Workflow planning failed: {0}")]
    PlanningFailed(String),

    /// Underlying SQLite transaction or query failure.
    #[error("SQLite persistence error: {0}")]
    Storage(#[from] rusqlite::Error),

    /// JSON encoding/decoding failure for plans, arguments, or event payloads.
    #[error("Serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    /// Actor lacks RBAC permission to create workflows or resolve approvals.
    #[error("Authorization denied: {0}")]
    Unauthorized(String),
}
