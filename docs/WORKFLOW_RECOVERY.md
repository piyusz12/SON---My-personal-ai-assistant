# SON V4 — Workflow Persistence, Checkpoints & Crash Recovery

**Database:** `<memory_dir>/son_workflows.db` (`WAL`, `synchronous = NORMAL`, `foreign_keys = ON`)  
**Implementation:** `crates/son-workflow/src/migrations.rs`, `store.rs`, `recovery.rs`

## 1. Schema Migrations & Tables (Version 1)

Managed atomically via `schema_migrations`:
- `workflows`: durable workflow metadata, state machine field, `correlation_id`, `user_id`, `session_id`, `revision`, `boot_id`, timestamps.
- `workflow_steps`: keyed by `(workflow_id, step_id)`, persisting validated arguments, `args_hash`, dependencies, risk/approval flags, `idempotent` classification, `CompletionCondition`, runtime `status`, `retry_count`, outputs, errors, `failure_kind`, and `verified`.
- `workflow_events`: strictly append-only event log with `UNIQUE(workflow_id, seq)` monotonically increasing sequence numbers (`1, 2, 3, ...`) computed transactionally.
- `workflow_approvals`: durable workflow-scoped HMAC approval records with expiration, approver identity, `boot_id`, and `consumed_at`.
- `workflow_checkpoints`: snapshots recording `checkpoint_id`, `last_event_seq`, `state`, `completed_steps_json`, `in_flight_steps_json`, and recovery context.

## 2. Startup Reconciliation (`WorkflowEngine::recover_on_startup`)

Invoked automatically during `SonOrchestrator::bootstrap`:

1. Queries all non-terminal workflows (`state NOT IN ('Completed', 'Failed', 'Cancelled')`) whose `boot_id` differs from the current process `boot_id` (or already marked `RecoveryRequired`).
2. Expires any pending or unconsumed approvals from prior boots (`expire_stale_approvals` -> `EXPIRED`) — failing closed so prior-session tokens can never execute across restarts.
3. Inspects any step left in `StepStatus::Running`:
   - Marks the interrupted step `StepStatus::RecoveryRequired` with `FailureKind::Interrupted`.
   - Preserves clear diagnostic explaining whether the interrupted step was idempotent or potentially non-idempotent (`idempotent == false`).
4. Transitions the workflow safely:
   - Interrupted `Running` -> `RecoveryRequired`
   - Interrupted `Planning` -> `Failed`
   - `AwaitingApproval` / `Ready` / `Paused` with expired approvals -> `RecoveryRequired` (otherwise safely held in `Paused`)
5. Appends a `WorkflowRecovered` monotonic event and persists a fresh `WorkflowCheckpoint`.

## 3. Side-Effect Safety Guarantee

- `WorkflowEngine::resume_workflow` refuses to blindly resume any workflow that still contains `StepStatus::RecoveryRequired` steps.
- The user (or operator) must explicitly inspect the interrupted step and issue `workflow.retry_step` (which re-issues a fresh approval gate if high-risk) or `workflow.cancel`.
- SON never claims side effects were rolled back when no compensation action ran and passed verification.
