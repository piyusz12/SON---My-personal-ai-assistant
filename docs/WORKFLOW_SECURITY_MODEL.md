# SON V4 — Workflow Security & Approval Model

**Implementation:** `crates/son-workflow/src/security.rs`, `crates/son-workflow/src/validator.rs`, `crates/son-security`

## 1. Zero-Trust Invariants

1. **No LLM Direct Command Execution:**
   - Planner outputs structured JSON (`WorkflowPlan`) only.
   - Every tool must be registered and `enabled` in `DefensiveToolRegistry`, permitted in `SecurityPolicyEngine`, and pass strict JSON type/required-argument validation before queuing.
   - `is_denied_operation` tools are rejected fail-closed during planning and execution.

2. **Authoritative Risk Elevation:**
   - `PlanValidator` invokes `son_security::policy::classify_risk` directly against tool name and arguments.
   - Even if an LLM sets `risk_tier = "low"` or `requires_approval = false` on a sensitive action (e.g., `delete_path`, `delete_file`, or destructive argument patterns), `PlanValidator` forces `HIGH` risk and `requires_approval = true`.

3. **Cryptographically Scoped Single-Use Approvals:**
   - When a high-risk step is planned (or triggers `PendingApproval` at runtime), `WorkflowSecurityCoordinator::issue_approval_record` generates an approval ID (`wfappr_<uuid>`) with an HMAC-SHA256 binding over:
     `"{approval_id}|{workflow_id}|{step_id}|{tool_name}|{args_hash}|{user_id}|{session_id}|{expires_at:.3}"`
   - Verified in constant time via `subtle::ConstantTimeEq`.
   - `args_hash` is the SHA-256 of canonical key-sorted JSON (`son_security::audit::canonical_args_hash`).
   - Every resolution verifies approver RBAC via `IdentityManager::can_user_approve`.
   - Prior to step dispatch, `WorkflowSecurityCoordinator::mint_execution_ticket`:
     - Re-verifies HMAC binding, `boot_id`, expiration, workflow/step/tool/user/session identity, and unmodified `args_hash`.
     - Consumes the approval atomically in SQLite (`status = 'CONSUMED'`).
     - Mints a synchronized single-use `ApprovalManager` token so `ExecutionRouter` -> `ActionExecutor` -> `SecurityPolicyEngine::evaluate_action` enforces the full V3 policy path and emits audit logs to `logs/security_audit.jsonl`.

4. **Secret Redaction & Authenticated IPC:**
   - All persisted plans, step arguments, tool outputs, event payloads, and diagnostic traces pass through `son_security::audit::redact_secrets`.
   - Named Pipe (`\\.\pipe\son_desktop_ipc`), WebSocket, and HTTP `/ipc` enforce `SON_IPC_TOKEN` + authorized actor checks (`IdentityManager` / `SecurityPolicyEngine`) on all `workflow.*` operations.
