# SON V8.1 — Single-Pass Argument & Plan Self-Correction

## 1. Objective
Recover cleanly from benign schema omissions (such as `Qwen3:8b` omitting a required `path` argument on `create_file`) with **strictly at most one automatic repair attempt**, without ever weakening security boundaries, inventing ambiguous paths, escalating risk, or executing tools during repair.

## 2. Core Safety Module
Implemented in [`crates/son-core/src/repair_v81.rs`](file:///C:/AI/SON/crates/son-core/src/repair_v81.rs), exported from [`crates/son-core/src/lib.rs`](file:///C:/AI/SON/crates/son-core/src/lib.rs):
- **`ValidationErrorKind`**: cleanly separates `SchemaRecoverable` from `SecurityDenied`, `ApprovalRequired`, `UnauthorizedTool`, `OutOfScopePath`, `UnregisteredTool`, and `PolicyRejected`.
- **`is_non_repairable_tool`**: blocks auto-repair on high-impact actions, denied operations, shell/sandbox execution (`run_shell`, `execute_sandbox_code`), power/lock controls, clipboard writes, Git mutations (`git_commit`, `git_push`), Docker lifecycle mutations, and names matching `payment`, `billing`, `invoice`, `gmail`, `whatsapp`, `slack.post`, or `email`.
- **`is_safe_workspace_path`**: rejects empty strings, `..` traversal (`Component::ParentDir`), bare drive roots, protected OS/credential paths (`\windows\system32`, `\windows\syswow64`, `\.ssh\`, `\.aws\`, `\.gnupg\`, `credentials`, `id_rsa`, `.env`, `.pfx`, `.pem`), and absolute paths outside `allowed_roots`.
- **`is_path_grounded`**: accepts a repaired file path only when it (or its exact filename) appears in explicit user request text OR lies inside an approved absolute root in `allowed_roots` without violating `is_safe_workspace_path`.
- **`can_attempt_single_repair`**: enforces `prior_attempts < 1`, `error_kind == SchemaRecoverable`, `!requires_approval && risk_tier != RiskTier::High`, and `!is_non_repairable_tool(tool_name)`.
- **`validate_repaired_tool_call`**: revalidates without executing any tool:
  1. Checks `can_attempt_single_repair`.
  2. Forbids switching tool names (`repaired_tool == initial_tool`).
  3. Re-runs `is_denied_operation` and `policy.is_tool_authorized`.
  4. Re-runs registry lookup and `def.validate_arguments`.
  5. Recomputes authoritative `classify_risk` and rejects any escalation (`new_risk > initial_risk`).
  6. Validates scope and grounding on `path`, `file_path`, `target_path`, `output_path`, and `repo_path`.
  7. Returns an auditable `RepairAttemptRecord` with `max_attempts: 1`.

## 3. IPC Wiring
- **`project.plan` (`use_llm: true`)** in [`crates/son-ipc/src/v5_handlers.rs`](file:///C:/AI/SON/crates/son-ipc/src/v5_handlers.rs):
  - Calls `orch.workflow.plan_workflow(..., false)`.
  - Only if [`is_repairable_validation_error`](file:///C:/AI/SON/crates/son-workflow/src/validator.rs#L53-L58) returns `true` (`WorkflowError::ValidationFailed`) **and** the error message contains none of `security policy`, `unauthorized`, `denied`, `traversal`, or `blocked`, executes **exactly one** revision pass (`plan_workflow(..., true)` using the saved failure message via `WorkflowState::Failed -> Planning`).
  - Records project progress events: `plan_self_repaired`, `plan_repair_failed`, or `plan_rejected_non_repairable`.
  - Returns `repair_attempted`, `repair_succeeded`, and `initial_error` in the IPC JSON response.
  - Non-repairable errors (`SecurityRejected`, `Unauthorized`, `DagError`, `PlanningFailed`) return immediately with zero retries.
- **`project.repair_call`** in [`crates/son-ipc/src/v5_handlers.rs`](file:///C:/AI/SON/crates/son-ipc/src/v5_handlers.rs): exposes `validate_repaired_tool_call` with zero execution for testing, diagnostics, and desktop callers.

## 4. Verification Results
- **Rust integration tests (`crates/son-core/tests/v81_repair_idempotency.rs`):**
  - `scenario_d_single_pass_repair_grounded_vs_rejected_cases`: grounded repair accepted (`attempt_count=1`, `max_attempts=1`, `risk_preserved=true`, `path_grounded=true`); 2nd attempt rejected; ungrounded path `C:\Users\Public\invented_surprise.txt` rejected; tool swap `create_file` -> `read_file` rejected.
  - `scenario_e_and_h_non_repairable_security_denials_and_nonexistent_tools`: `delete_path`, `git_push`, `git_commit`, `send_email`, `whatsapp_confirm`, `run_shell`, `purchase_item`, `billing_charge`, traversal/OS/credential paths, and unauthorized tool all refused.
- **Live Named Pipe E2E (`verify_v81_live_e2e.py` against `target\release\son-backend.exe`):**
  - `01_repair_grounded_accepted` — PASS
  - `02_repair_second_attempt_blocked` — PASS
  - `03_repair_ungrounded_rejected` — PASS
  - `04_repair_high_risk_blocked` — PASS
