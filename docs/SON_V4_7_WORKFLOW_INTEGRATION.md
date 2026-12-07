# SON V4.7 — Workflow Integration (`son-workflow`)

## 1. Single Registry & Step Execution Pipeline
Python worker operations do **not** bypass `son-workflow`, `DefensiveToolRegistry`, or `ExecutionRouter`:
1. At backend startup (`SonOrchestrator::register_python_worker_tools`), validated manifest operations register as `py.<worker_id>.<operation>` inside `DefensiveToolRegistry` with `execution_tier = "python_worker"`, schema validation rules, and `SecurityPolicyEngine::allow_tool`.
2. `WorkflowPlanner` / `PlanValidator` sees Python tools alongside native tools, enforces required/type schemas, elevates risk strictly via `classify_risk`, and disables steps cleanly whenever `PythonRuntimeManager` marks a worker disabled or runtime unavailable.
3. During execution (`WorkflowEngine::run_single_step`), steps pass through `ExecutionRouter::route` -> `ActionExecutor::execute` -> `SecurityPolicyEngine::evaluate_action` -> `PythonRuntimeManager::invoke` -> `CompletionCondition` verification (`ToolSuccess`, `NonEmptyOutput`, `JsonFieldEquals`, etc.).

## 2. Approvals, Non-Idempotency & Crash Recovery
- High-risk operations (`requires_approval: true`) enter `WorkflowState::AwaitingApproval`, requiring explicit user approval + single-use HMAC ticket (`mint_execution_ticket`) bound to canonical SHA-256 step arguments before execution.
- Side-effecting / non-idempotent Python steps (`idempotent: false`) disable automatic step retries in `PlanValidator` and enter `RecoveryRequired` after backend interruption rather than blindly re-running unknown side effects.
- Pure extraction & evaluation workers (`document_worker`, `ai_ml_worker`) keep `allowed_write_roots: []` by default and mark `idempotent: true` for clean safe recovery.
