# SON V8.1 — Security Report

## 1. Security Boundaries Preserved & Strengthened
1. **Strict separation of schema vs. security failures:**
   - [`PlanValidator::validate_step`](file:///C:/AI/SON/crates/son-workflow/src/validator.rs#L130-L246) classifies `..` traversal and sensitive OS/credential paths (`\windows\system32`, `\windows\syswow64`, `\.ssh\`, `\.aws\`, `.env`, `.pfx`, `.pem`) as `WorkflowError::SecurityRejected`, never `ValidationFailed`.
   - [`is_repairable_validation_error`](file:///C:/AI/SON/crates/son-workflow/src/validator.rs#L53-L58) returns `true` exclusively for `WorkflowError::ValidationFailed`.
   - `project.plan` adds defense-in-depth message checks forbidding repair whenever an error mentions `security policy`, `unauthorized`, `denied`, `traversal`, or `blocked`.
2. **Non-repairable high-impact operations:**
   - `is_non_repairable_tool` permanently blocks automatic repair on `delete_path`, `git_push`, `git_commit`, `run_shell`, `execute_sandbox_code`, `power_control`, `lock_pc`, `set_clipboard`, Docker lifecycle mutations, and financial/external messaging keywords (`payment`, `billing`, `invoice`, `gmail`, `whatsapp`, `slack.post`, `email`).
   - `can_attempt_single_repair` also rejects any tool with `requires_approval == true` or `RiskTier::High`, and enforces `prior_attempts < 1`.
3. **Zero bypasses during single-pass repair:**
   - Cannot switch tool name (`repaired_tool == initial_tool`).
   - Cannot escalate risk tier (`new_risk > initial_risk` rejected).
   - Cannot invent ungrounded or out-of-scope file paths (`is_safe_workspace_path` + `is_path_grounded`).
   - Zero tool execution occurs during `validate_repaired_tool_call` / `project.repair_call`.
4. **Argument-bound operator approvals:**
   - `project.approve_task` requires `orch.policy.is_user_authorized(&user_id, "")` and binds `user_approved_idem_key` to the SHA-256 `compute_idempotency_key` of `project_id|task_id|tool|canonical_args`.
   - Mutating tool arguments invalidates the prior approval automatically.
   - Original `requires_approval` boolean remains intact for auditability.
5. **Path-scope check before ledger reservation:**
   - `project.execute_task` runs `is_safe_workspace_path` across path parameters before reserving an `in_flight` ledger row or launching a workflow.
6. **Unauthorized tool hiding:**
   - `discover_relevant_tools(..., Some(&policy), limit)` filters denied and unauthorized tools prior to ranking and truncation.
7. **No silent cloud fallback & no secrets in repo/logs:**
   - Local Ollama (`http://localhost:11434`) remains the sole LLM planning path.
   - All live tests ran in isolated `%TEMP%` directories via `SON_ROOT_DIR` and ephemeral random IPC tokens.

## 2. Verified Security Tests
- Rust `v81_repair_idempotency.rs`:
  - Blocked `delete_path`, `git_push`, `git_commit`, `send_email`, `whatsapp_confirm`, `run_shell`, `purchase_item`, `billing_charge`.
  - Blocked `..\..\Windows\System32\cmd.exe`, `C:\Windows\System32\config\sam`, `C:\Users\demo\.ssh\id_rsa`, `C:\AI\SON\.env` with `WorkflowError::SecurityRejected`.
  - Blocked unauthorized `secret_admin_tool` in both `discover_relevant_tools` and `validate_repaired_tool_call`.
  - Blocked ungrounded `C:\Users\Public\invented_surprise.txt`, tool swap `create_file` -> `read_file`, and 2nd repair attempt.
- Live Named Pipe E2E (`verify_v81_live_e2e.py`): confirmed `02_repair_second_attempt_blocked`, `03_repair_ungrounded_rejected`, `04_repair_high_risk_blocked`, and `07_approve_reject_retry_lifecycle`.

## 3. Open Security Hardening Notes
- **Unsigned binaries:** Build outputs remain local unsigned development/RC binaries (`NotSigned`); do not represent as signed or production-certified.
- **`generate_plan` policy parameter:** `WorkflowPlanner::generate_plan` currently filters disabled and permanently denied tools; forwarding `&SecurityPolicyEngine` into `generate_plan` (without altering existing trait/caller contracts) is recommended for V8.2 so dynamically disallowed tools are omitted from LLM prompts as well as rejected by `PlanValidator`.
- **Workspace root binding in `project.execute_task`:** Currently passes `&[]` as `allowed_roots` to `is_safe_workspace_path` (still blocks traversal, drive roots, OS/credential paths); binding `project.workspace_path` as an explicit root when configured is a worthwhile V8.2 hardening improvement.
