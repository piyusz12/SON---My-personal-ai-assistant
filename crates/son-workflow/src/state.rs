//! Authoritative finite state machines for durable workflows (`WorkflowState`) and steps (`StepStatus`).
//!
//! # Role in SON
//! Enforces legal lifecycle transitions in both memory and SQLite transactions (`WorkflowStore`),
//! preventing invalid jumps (e.g., `Draft -> Completed`, or mutating terminal `Completed`/`Cancelled`
//! workflows).
//!
//! # Concurrency & Persistence Invariants
//! - `WorkflowState::Completed` and `WorkflowState::Cancelled` are absorbing terminal states.
//! - `StepStatus::Succeeded`, `Skipped`, and `Cancelled` are absorbing terminal step states.
//! - Every `WorkflowStore::transition_workflow` and `update_step_status` call validates against
//!   these transition matrices inside the SQLite write transaction before committing.

use crate::error::WorkflowError;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Explicit finite state machine states for a SON V4 durable workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WorkflowState {
    Draft,
    Planning,
    AwaitingApproval,
    Ready,
    Running,
    Paused,
    WaitingForUser,
    Completed,
    Failed,
    Cancelled,
    RecoveryRequired,
}

impl WorkflowState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "Draft",
            Self::Planning => "Planning",
            Self::AwaitingApproval => "AwaitingApproval",
            Self::Ready => "Ready",
            Self::Running => "Running",
            Self::Paused => "Paused",
            Self::WaitingForUser => "WaitingForUser",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
            Self::RecoveryRequired => "RecoveryRequired",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "Draft" | "draft" => Some(Self::Draft),
            "Planning" | "planning" => Some(Self::Planning),
            "AwaitingApproval" | "awaiting_approval" => Some(Self::AwaitingApproval),
            "Ready" | "ready" => Some(Self::Ready),
            "Running" | "running" => Some(Self::Running),
            "Paused" | "paused" => Some(Self::Paused),
            "WaitingForUser" | "waiting_for_user" => Some(Self::WaitingForUser),
            "Completed" | "completed" => Some(Self::Completed),
            "Failed" | "failed" => Some(Self::Failed),
            "Cancelled" | "cancelled" => Some(Self::Cancelled),
            "RecoveryRequired" | "recovery_required" => Some(Self::RecoveryRequired),
            _ => None,
        }
    }

    /// Return `true` if no further execution or recovery transitions are permitted.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }

    /// Return `true` if this state should be inspected by startup crash recovery.
    pub fn is_incomplete_on_startup(self) -> bool {
        !self.is_terminal()
    }

    /// Central authoritative workflow transition matrix.
    /// Check whether `self -> next` is permitted by the step-level state machine.
    pub fn can_transition_to(self, next: Self) -> bool {
        if self == next {
            // Self-transition is only permitted on RecoveryRequired re-evaluation or Planning revision.
            return matches!(self, Self::RecoveryRequired | Self::Planning);
        }
        match self {
            Self::Draft => matches!(
                next,
                Self::Planning | Self::Ready | Self::Cancelled | Self::Failed
            ),
            Self::Planning => matches!(
                next,
                Self::Ready
                    | Self::AwaitingApproval
                    | Self::Failed
                    | Self::Cancelled
                    | Self::RecoveryRequired
            ),
            Self::AwaitingApproval => matches!(
                next,
                Self::Ready
                    | Self::Running
                    | Self::Failed
                    | Self::Cancelled
                    | Self::RecoveryRequired
            ),
            Self::Ready => matches!(
                next,
                Self::Running
                    | Self::Paused
                    | Self::AwaitingApproval
                    | Self::Cancelled
                    | Self::Failed
                    | Self::RecoveryRequired
            ),
            Self::Running => matches!(
                next,
                Self::Completed
                    | Self::AwaitingApproval
                    | Self::Paused
                    | Self::WaitingForUser
                    | Self::Failed
                    | Self::Cancelled
                    | Self::RecoveryRequired
            ),
            Self::Paused => matches!(
                next,
                Self::Running
                    | Self::AwaitingApproval
                    | Self::Planning
                    | Self::Cancelled
                    | Self::RecoveryRequired
                    | Self::Failed
            ),
            Self::WaitingForUser => matches!(
                next,
                Self::Running
                    | Self::AwaitingApproval
                    | Self::Planning
                    | Self::Cancelled
                    | Self::Failed
                    | Self::RecoveryRequired
            ),
            Self::RecoveryRequired => matches!(
                next,
                Self::Running
                    | Self::Ready
                    | Self::AwaitingApproval
                    | Self::Paused
                    | Self::WaitingForUser
                    | Self::Planning
                    | Self::Failed
                    | Self::Cancelled
            ),
            Self::Failed => matches!(
                next,
                Self::Planning
                    | Self::Ready
                    | Self::AwaitingApproval
                    | Self::Running
                    | Self::Cancelled
            ),
            Self::Completed | Self::Cancelled => false,
        }
    }

    /// Validate and perform state transition cleanly.
    pub fn transition(self, next: Self) -> Result<Self, WorkflowError> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(WorkflowError::InvalidTransition {
                from: self,
                to: next,
            })
        }
    }
}

impl fmt::Display for WorkflowState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Execution status for a single step within a workflow DAG.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StepStatus {
    Pending,
    WaitingApproval,
    Ready,
    Running,
    Paused,
    WaitingForUser,
    Succeeded,
    Failed,
    Skipped,
    Cancelled,
    RecoveryRequired,
}

impl StepStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::WaitingApproval => "WaitingApproval",
            Self::Ready => "Ready",
            Self::Running => "Running",
            Self::Paused => "Paused",
            Self::WaitingForUser => "WaitingForUser",
            Self::Succeeded => "Succeeded",
            Self::Failed => "Failed",
            Self::Skipped => "Skipped",
            Self::Cancelled => "Cancelled",
            Self::RecoveryRequired => "RecoveryRequired",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "Pending" => Some(Self::Pending),
            "WaitingApproval" => Some(Self::WaitingApproval),
            "Ready" => Some(Self::Ready),
            "Running" => Some(Self::Running),
            "Paused" => Some(Self::Paused),
            "WaitingForUser" => Some(Self::WaitingForUser),
            "Succeeded" => Some(Self::Succeeded),
            "Failed" => Some(Self::Failed),
            "Skipped" => Some(Self::Skipped),
            "Cancelled" => Some(Self::Cancelled),
            "RecoveryRequired" => Some(Self::RecoveryRequired),
            _ => None,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Skipped | Self::Cancelled)
    }

    /// Check whether `self -> next` is permitted by the step-level state machine.
    pub fn can_transition_to(self, next: Self) -> bool {
        if self == next {
            return true;
        }
        match self {
            Self::Pending => matches!(
                next,
                Self::Ready
                    | Self::WaitingApproval
                    | Self::Running
                    | Self::Paused
                    | Self::Skipped
                    | Self::Cancelled
            ),
            Self::WaitingApproval => matches!(
                next,
                Self::Ready
                    | Self::Running
                    | Self::Failed
                    | Self::Cancelled
                    | Self::RecoveryRequired
            ),
            Self::Ready => matches!(
                next,
                Self::Running
                    | Self::WaitingApproval
                    | Self::Paused
                    | Self::Cancelled
                    | Self::RecoveryRequired
            ),
            Self::Running => matches!(
                next,
                Self::Pending
                    | Self::Succeeded
                    | Self::Failed
                    | Self::WaitingApproval
                    | Self::Paused
                    | Self::WaitingForUser
                    | Self::Cancelled
                    | Self::RecoveryRequired
            ),
            Self::Paused => matches!(
                next,
                Self::Ready
                    | Self::Running
                    | Self::Pending
                    | Self::Cancelled
                    | Self::RecoveryRequired
            ),
            Self::WaitingForUser => matches!(
                next,
                Self::Ready
                    | Self::Running
                    | Self::Failed
                    | Self::Skipped
                    | Self::Cancelled
                    | Self::RecoveryRequired
            ),
            Self::Failed => matches!(
                next,
                Self::Pending | Self::Ready | Self::Running | Self::Skipped | Self::Cancelled
            ),
            Self::RecoveryRequired => matches!(
                next,
                Self::Pending
                    | Self::Ready
                    | Self::Running
                    | Self::Failed
                    | Self::Skipped
                    | Self::Cancelled
            ),
            Self::Succeeded | Self::Skipped | Self::Cancelled => false,
        }
    }

    /// Validate and apply a step-level status transition, returning `InvalidStepTransition` on error.
    pub fn transition(self, step_id: &str, next: Self) -> Result<Self, WorkflowError> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(WorkflowError::InvalidStepTransition {
                step_id: step_id.to_string(),
                from: self,
                to: next,
            })
        }
    }
}

impl fmt::Display for StepStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn enforces_valid_and_rejects_invalid_workflow_transitions() {
        assert_eq!(
            WorkflowState::Draft
                .transition(WorkflowState::Planning)
                .expect("Draft->Planning"),
            WorkflowState::Planning
        );
        assert_eq!(
            WorkflowState::Planning
                .transition(WorkflowState::AwaitingApproval)
                .expect("Planning->AwaitingApproval"),
            WorkflowState::AwaitingApproval
        );
        assert_eq!(
            WorkflowState::Running
                .transition(WorkflowState::Completed)
                .expect("Running->Completed"),
            WorkflowState::Completed
        );

        let err = WorkflowState::Completed
            .transition(WorkflowState::Running)
            .expect_err("Terminal Completed must reject transitions");
        assert!(matches!(err, WorkflowError::InvalidTransition { .. }));

        let bad_jump = WorkflowState::Draft
            .transition(WorkflowState::Completed)
            .expect_err("Draft cannot skip directly to Completed");
        assert!(matches!(bad_jump, WorkflowError::InvalidTransition { .. }));
    }
}
