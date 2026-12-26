# SON V8.1 — Durable Idempotency Ledger

## 1. Objective
Prevent duplicate side effects across repeated task invocations, timeouts/lost acknowledgements, retries, and backend restarts using an additive SQLite ledger bound deterministically to project, task, tool, and canonical arguments.

## 2. Schema & Key Design
- **Additive SQLite migration** in [`crates/son-memory/src/structured.rs`](file:///C:/AI/SON/crates/son-memory/src/structured.rs):
  - Table `idempotency_ledger` (`idempotency_key PRIMARY KEY`, `project_id`, `task_id`, `tool_name`, `status`, `result_summary`, `artifact_path`, `created_at`, `updated_at`) plus index `idx_idempotency_task`.
  - No destructive schema changes; existing databases upgrade cleanly on open.
- **Rust API** in [`crates/son-memory/src/goals.rs`](file:///C:/AI/SON/crates/son-memory/src/goals.rs) (exported as `IdempotencyRecord` in [`crates/son-memory/src/lib.rs`](file:///C:/AI/SON/crates/son-memory/src/lib.rs)):
  - `get_idempotency_record(&self, key: &str)`
  - `upsert_idempotency_record(&self, key, project_id, task_id, tool_name, status, result_summary, artifact_path)`
- **Deterministic key** in [`compute_idempotency_key`](file:///C:/AI/SON/crates/son-core/src/repair_v81.rs#L326-L348):
  - `idem_` + first 16 bytes (32 lowercase hex chars) of SHA-256 over `project_id|task_id|tool_name_lower|canonical_args_json`.
  - Any change to arguments produces a distinct key, ensuring approvals and completion markers never silently carry over to mutated parameters.

## 3. Execution State Transitions
Inside `project.execute_task` ([`crates/son-ipc/src/v5_handlers.rs`](file:///C:/AI/SON/crates/son-ipc/src/v5_handlers.rs)):
1. Lookup `idempotency_ledger` **before** execution:
   - `completed` or `reconciled` -> returns `ALREADY_COMPLETED` with `idempotent_replay_prevented: true` (zero re-execution).
   - `in_flight` -> inspects external file artifact (`artifact_path` or path arg) via `verify_generated_artifact`; if valid, marks `reconciled` + commits verified task completion (`RECONCILED_EXISTING_STATE`); otherwise if `!task.idempotent`, blocks task and returns `RECONCILIATION_REQUIRED`.
2. Run path-scope check and autonomy/approval check (persisted approval is honored **only** when `execution_plan_json.user_approved_idem_key == idem_key`).
3. Reserve `in_flight` **before** creating/running the durable V7 `WorkflowEngine` task.
4. On `plan_workflow` rejection or `commit_verified_task_completion` failure -> mark `failed`.
5. On verified completion -> mark `completed` with artifact path if present.
6. Unexpected crash/process termination leaves `in_flight` intact so post-restart execution reconciles external state instead of blindly replaying.

`project.retry_task` performs the identical ledger check before resetting `Failed`/`Blocked`/`Cancelled` tasks to `Ready` (or `WaitingForApproval` if unapproved for the current key).

## 4. Verification Evidence
- `crates/son-core/tests/v81_repair_idempotency.rs`:
  - `scenario_a_and_b_tool_discovery_and_verified_file_creation`: persisted `completed` status verified.
  - `scenario_c_f_and_g_idempotency_lost_ack_and_restart_recovery`: determinism across DB reopen + argument-sensitivity (`key_done != key_with_extra_arg`) verified.
- Live Named Pipe E2E (`verify_v81_live_e2e.py`, `9/9 PASS`):
  - `05_execute_completed` -> `COMPLETED` with `idempotency_key`.
  - `06_immediate_replay_prevented` -> `ALREADY_COMPLETED` (`idempotent_replay_prevented: true`).
  - `08_post_restart_replay_prevented` -> after terminating and respawning `son-backend.exe`, re-running still returned `ALREADY_COMPLETED`.
  - `09_lost_ack_reconciled_without_rerun` -> injected `in_flight` row + real file returned `RECONCILED_EXISTING_STATE` (`idempotent_replay_prevented: true`).
