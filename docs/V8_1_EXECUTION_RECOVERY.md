# SON V8.1 — Execution Recovery, Operator Controls & WPF Workspace

## 1. Objective
Ensure autonomous project execution reuses the single authoritative V7 `WorkflowEngine`, separates execution stages honestly (`Planned` -> `Authorized` -> `Attempted` -> `Executed` -> `Verified` -> `Completed`), reconciles interrupted or timed-out operations without duplicate side effects, and exposes real wired operator controls in WPF.

## 2. Recovery & Restart Flow
- **Authoritative engine:** `project.execute_task` delegates directly to `orch.workflow.create_workflow` -> `plan_workflow` -> `execute_workflow_blocking` (zero competing engine introduced).
- **Simulated timeout / lost acknowledgement (Scenario F):**
  - Ledger entry remains `in_flight` with candidate `artifact_path`.
  - Subsequent `project.execute_task` or `project.retry_task` checks `verify_generated_artifact` on disk first.
  - Valid non-empty structurally sound artifact -> marks ledger `reconciled`, commits verified completion via `commit_verified_task_completion`, returns `RECONCILED_EXISTING_STATE`.
  - Non-idempotent `in_flight` task without valid artifact -> moves task to `Blocked` with `recovery_state = "reconciliation_required_in_flight"` and returns `RECONCILIATION_REQUIRED`.
- **Backend restart (Scenario G):**
  - Reopened `StructuredMemory` preserves `project_tasks` and `idempotency_ledger`.
  - `reconcile_project_after_restart` preserves `Completed` tasks, flags artifact-present `Running` tasks, and blocks interrupted non-idempotent tasks.
  - Cross-boot `WaitingForApproval` tasks still require explicit re-approval.

## 3. New IPC Operator Actions
Implemented in [`crates/son-ipc/src/v5_handlers.rs`](file:///C:/AI/SON/crates/son-ipc/src/v5_handlers.rs):
- `project.approve_task`: RBAC-checked (`policy.is_user_authorized`); persists `user_approved_by`, `user_approved_at`, and `user_approved_idem_key` inside `execution_plan_json` bound to current `compute_idempotency_key` (preserves original `requires_approval` audit flag).
- `project.reject_task`: verifies project ownership and transitions task to `Cancelled` with `recovery_state = "rejected_by_operator"`.
- `project.retry_task`: blocks retry of `completed`/`reconciled` tasks (`ALREADY_COMPLETED`) and non-idempotent `in_flight` tasks (`RECONCILIATION_REQUIRED`), otherwise resets to `Ready` (or `WaitingForApproval` when approval key does not match).
- `project.repair_call`: dry-run validation of a single proposed repair with zero execution.

## 4. WPF Goals & Projects Upgrade
Updated files:
- [`V6CoworkerModels.cs`](file:///C:/AI/SON/SON.Desktop/Models/V6CoworkerModels.cs): added `WorkflowId`, `AttemptCount`, `ToolSummaryLabel`, `IsAwaitingApproval`, `CanRetry`, `HasResultSummary` (zero hidden chain-of-thought, zero fictional progress percentages).
- [`IIpcClient.cs`](file:///C:/AI/SON/SON.Desktop/Services/IIpcClient.cs) & [`NamedPipeIpcClient.cs`](file:///C:/AI/SON/SON.Desktop/Services/NamedPipeIpcClient.cs): wired `ApproveProjectTaskAsync`, `RejectProjectTaskAsync`, `RetryProjectTaskAsync`.
- [`GoalsProjectsViewModel.cs`](file:///C:/AI/SON/SON.Desktop/ViewModels/GoalsProjectsViewModel.cs): added `ApproveTaskCommand`, `RejectTaskCommand`, `RetryTaskCommand`.
- [`GoalsProjectsView.xaml`](file:///C:/AI/SON/SON.Desktop/Views/GoalsProjectsView.xaml): added tool/permission/idempotency/attempts summary line, `ResultSummary`, wrapping `RecoveryState`, and `WrapPanel` buttons (`Execute`, `Approve`, `Reject`, `Verify`, `Retry`, `Cancel`) using existing theme tokens (`AccentTextBrush`, `WarningBrush`, `MetadataTextStyle`).

## 5. Build & Visual Verification
- `SON.Desktop` Release build: **0 Warnings, 0 Errors**.
- `SON.Desktop.Tests` Release: **93/93 Passed** (`3 s`).
- Live populated screenshots captured under [`docs/evidence/v81_populated_qa/`](file:///C:/AI/SON/docs/evidence/v81_populated_qa/) (`36` files, `WPF_EXIT=0`):
  - Inspected [`dark_GoalsProjects.png`](file:///C:/AI/SON/docs/evidence/v81_populated_qa/dark_GoalsProjects.png) and [`light_GoalsProjects.png`](file:///C:/AI/SON/docs/evidence/v81_populated_qa/light_GoalsProjects.png): clean 6 single-row pill tabs, truncated long project title beside `L2`/`active` pills, visible `completed`/`blocked`/`waiting_for_approval` cards, tool/permission/attempts line, amber `reconciliation_required_in_flight` warning, and `Retry` button on blocked task with zero overlap.
  - Note: `waiting_for_approval` card's `Approve`/`Reject` buttons sat below the initial scroll fold in the default screenshot viewport; IPC behavior was verified live in `verify_v81_live_e2e.py` (`07_approve_reject_retry_lifecycle`).
  - Minor cosmetic note: header subtitle still mentions `V8.0` wording.
