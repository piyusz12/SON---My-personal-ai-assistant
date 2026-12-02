# SON V4 — Workflow & Step Finite State Machine

**Implementation:** `crates/son-workflow/src/state.rs`

## 1. Workflow States

| State | Meaning | Terminal? |
| :--- | :--- | :--- |
| `Draft` | Created with user objective; awaiting planning | No |
| `Planning` | Planner & validator running | No |
| `AwaitingApproval` | Valid plan has step(s) blocked on explicit human approval | No |
| `Ready` | Validated & executable (dependencies/approvals cleared) | No |
| `Running` | Actively scheduling/executing ready DAG batches | No |
| `Paused` | Safely halted by user/system between batches | No |
| `WaitingForUser` | Non-error pause requiring user intervention | No |
| `RecoveryRequired` | Crash/restart or ambiguous non-idempotent interruption requires inspection | No |
| `Completed` | All required steps `Succeeded` AND `verified == true` | Yes |
| `Failed` | Required step permanently failed, rejected, or plan invalid | Yes |
| `Cancelled` | Explicitly cancelled by user or cooperative backend shutdown | Yes |

## 2. Valid Workflow Transition Matrix

All state mutations execute inside SQLite transactions via `WorkflowStore::transition_workflow`, calling `WorkflowState::transition(from, to)`. Invalid transitions are rejected with `WorkflowError::InvalidTransition` and logged as `InvalidTransitionRejected` events without mutating workflow state.

- `Draft` -> `Planning`, `Ready`, `Cancelled`, `Failed`
- `Planning` -> `Ready`, `AwaitingApproval`, `Failed`, `Cancelled`, `RecoveryRequired` (`Planning` self-transition allowed on revision)
- `AwaitingApproval` -> `Ready`, `Running`, `Failed`, `Cancelled`, `RecoveryRequired`
- `Ready` -> `Running`, `Paused`, `AwaitingApproval`, `Cancelled`, `Failed`, `RecoveryRequired`
- `Running` -> `Completed`, `AwaitingApproval`, `Paused`, `WaitingForUser`, `Failed`, `Cancelled`, `RecoveryRequired`
- `Paused` -> `Running`, `AwaitingApproval`, `Planning`, `Cancelled`, `RecoveryRequired`, `Failed`
- `WaitingForUser` -> `Running`, `AwaitingApproval`, `Planning`, `Cancelled`, `Failed`, `RecoveryRequired`
- `RecoveryRequired` -> `Running`, `Ready`, `AwaitingApproval`, `Paused`, `WaitingForUser`, `Planning`, `Failed`, `Cancelled`, `RecoveryRequired`
- `Failed` -> `Planning`, `Ready`, `AwaitingApproval`, `Running`, `Cancelled`
- `Completed`, `Cancelled` -> *(none — strictly terminal)*

## 3. Completion Invariant (`all_required_steps_verified`)

A workflow cannot enter `Completed` unless **every** step with `required == true` satisfies `step.status == StepStatus::Succeeded && step.verified == true`. Optional non-required steps failing or skipped do not silently mask required failures.
