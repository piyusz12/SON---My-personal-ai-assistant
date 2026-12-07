//! Startup crash and restart reconciliation for incomplete durable workflows.
//!
//! # Role in SON
//! Called on backend startup (`WorkflowEngine::recover_on_startup`) to inspect any non-terminal
//! workflows left behind by a prior process (`boot_id != current_boot_id`) or already in
//! `RecoveryRequired`.
//!
//! # Data Flow & Safety Invariants
//! 1. Stale/cross-boot approvals are expired via `WorkflowStore::expire_stale_approvals` because
//!    ephemeral HMAC signing keys live only in memory per boot.
//! 2. Any step left in `StepStatus::Running` is transitioned to `StepStatus::RecoveryRequired`
//!    with `FailureKind::Interrupted`.
//! 3. Non-idempotent interrupted steps or expired approvals force the workflow into
//!    `WorkflowState::RecoveryRequired` so SON never silently replays side effects without explicit
//!    user inspection/retry.
//! 4. Updates `boot_id` and persists a recovery `WorkflowCheckpoint` + `WorkflowRecovered` event.

use crate::error::WorkflowError;
use crate::model::{now_epoch_secs, FailureKind, WorkflowRecord};
use crate::state::{StepStatus, WorkflowState};
use crate::store::WorkflowStore;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Summary of startup workflow recovery actions performed across incomplete SQLite records.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RecoveryReport {
    pub inspected_workflows: usize,
    pub recovered_to_paused: Vec<String>,
    pub marked_recovery_required: Vec<String>,
    pub expired_approvals: usize,
}

/// Discover incomplete workflows on backend startup, reconcile interrupted steps and
/// expired/cross-boot approvals, persist recovery checkpoints, and NEVER blindly
/// re-execute potentially non-idempotent operations.
pub fn recover_incomplete_workflows(
    store: &WorkflowStore,
    current_boot_id: &str,
) -> Result<RecoveryReport, WorkflowError> {
    let incomplete = store.list_incomplete_workflows()?;
    let mut report = RecoveryReport {
        inspected_workflows: incomplete.len(),
        ..Default::default()
    };

    let now = now_epoch_secs();
    for wf in incomplete {
        reconcile_one_workflow(store, &wf, current_boot_id, now, &mut report)?;
    }
    Ok(report)
}

// Reconcile a single workflow left open from an earlier boot (or already flagged RecoveryRequired).
fn reconcile_one_workflow(
    store: &WorkflowStore,
    wf: &WorkflowRecord,
    current_boot_id: &str,
    now_epoch: f64,
    report: &mut RecoveryReport,
) -> Result<(), WorkflowError> {
    // Only reconcile workflows that belong to an older backend boot or explicitly need recovery.
    if wf.boot_id == current_boot_id && wf.state != WorkflowState::RecoveryRequired {
        return Ok(());
    }

    let detail = store.get_workflow_detail(&wf.workflow_id)?;
    let expired = store.expire_stale_approvals(&wf.workflow_id, current_boot_id, now_epoch)?;
    report.expired_approvals += expired;

    let mut had_ambiguous_non_idempotent = false;
    let mut had_interrupted_in_flight = false;

    // Convert any step still marked Running into RecoveryRequired so it cannot be silently re-run.
    for step in &detail.steps {
        if step.status == StepStatus::Running {
            had_interrupted_in_flight = true;
            if !step.idempotent {
                had_ambiguous_non_idempotent = true;
            }
            let _ = store.update_step_status(
                &wf.workflow_id,
                &step.step_id,
                StepStatus::RecoveryRequired,
                None,
                Some(if step.idempotent {
                    "Interrupted during backend shutdown (idempotent; awaiting safe recovery/resume)."
                } else {
                    "Interrupted mid-execution of potentially non-idempotent action; manual verification or retry required to prevent duplicate side effects."
                }),
                Some(FailureKind::Interrupted),
                step.duration_ms,
                false,
                None,
                Some("StepInterruptedRecovered"),
                "system:recovery",
            );
        }
    }

    // Choose conservative post-restart state: Planning fails, Running/ambiguous becomes RecoveryRequired.
    let target_state = match wf.state {
        WorkflowState::Planning => WorkflowState::Failed,
        WorkflowState::Running => WorkflowState::RecoveryRequired,
        WorkflowState::AwaitingApproval => {
            if expired > 0 || had_ambiguous_non_idempotent {
                WorkflowState::RecoveryRequired
            } else {
                WorkflowState::Paused
            }
        }
        WorkflowState::Ready | WorkflowState::Paused => {
            if expired > 0 || had_ambiguous_non_idempotent {
                WorkflowState::RecoveryRequired
            } else {
                WorkflowState::Paused
            }
        }
        WorkflowState::WaitingForUser => WorkflowState::WaitingForUser,
        WorkflowState::RecoveryRequired => WorkflowState::RecoveryRequired,
        WorkflowState::Draft => WorkflowState::Draft,
        WorkflowState::Completed | WorkflowState::Failed | WorkflowState::Cancelled => wf.state,
    };

    let reason = if had_ambiguous_non_idempotent {
        "Backend restarted while non-idempotent step was running. Inspect partial effects before retrying or cancelling."
    } else if had_interrupted_in_flight {
        "Backend restarted while step execution was in progress. Workflow paused/held for safe recovery."
    } else if expired > 0 {
        "Backend restarted and invalidated previous session approval tokens. Re-approval required before proceeding."
    } else {
        "Workflow recovered cleanly across backend restart from last confirmed checkpoint."
    };

    if target_state != wf.state && wf.state.can_transition_to(target_state) {
        let _ = store.transition_workflow(
            &wf.workflow_id,
            target_state,
            if matches!(
                target_state,
                WorkflowState::RecoveryRequired | WorkflowState::Failed
            ) {
                Some(reason)
            } else {
                None
            },
            None,
            "WorkflowRecovered",
            "system:recovery",
            &json!({
                "previous_state": wf.state.as_str(),
                "new_state": target_state.as_str(),
                "previous_boot_id": wf.boot_id,
                "current_boot_id": current_boot_id,
                "expired_approvals": expired,
                "had_interrupted_in_flight": had_interrupted_in_flight,
                "had_ambiguous_non_idempotent": had_ambiguous_non_idempotent,
                "reason": reason,
            }),
        )?;
    } else {
        let _ = store.record_event(
            &wf.workflow_id,
            "WorkflowRecovered",
            None,
            "system:recovery",
            &wf.correlation_id,
            &json!({
                "state": wf.state.as_str(),
                "expired_approvals": expired,
                "reason": reason,
            }),
        );
    }

    // Stamp current boot_id so subsequent recovery passes in this process skip this workflow.
    store.update_workflow_boot_id(&wf.workflow_id, current_boot_id)?;
    let _ = store.write_checkpoint(
        &wf.workflow_id,
        current_boot_id,
        &json!({ "recovery": reason, "expired_approvals": expired }),
    );

    if target_state == WorkflowState::RecoveryRequired {
        report.marked_recovery_required.push(wf.workflow_id.clone());
    } else if target_state == WorkflowState::Paused {
        report.recovered_to_paused.push(wf.workflow_id.clone());
    }
    Ok(())
}
