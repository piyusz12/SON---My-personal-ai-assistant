# SON V4 — Named Pipe & HTTP/WS Workflow IPC Protocol

**Transport:** Local Windows Named Pipe `\\.\pipe\son_desktop_ipc` (4-byte unsigned big-endian length prefix + UTF-8 JSON envelope), loopback HTTP `POST /ipc`, and WebSocket (`127.0.0.1:8765`)  
**Dispatcher:** `crates/son-ipc/src/workflow_handlers.rs` via `ProtocolDispatcher::dispatch_envelope`  
**Schema Version:** `"1.0"` (`schema_version` validated on every workflow request)

## 1. Authentication & Validation Invariants

- When `SON_IPC_TOKEN` is set, Named Pipe and WebSocket connections reject all `workflow.*` actions until `"handshake"` succeeds (`status == "AUTHENTICATED"`). HTTP `/ipc` checks `SON_IPC_TOKEN` via constant-time comparison on every request.
- Every mutating workflow action resolves and enforces `SecurityPolicyEngine::is_user_authorized` on the actor identity.
- Approval/rejection operations enforce `IdentityManager::can_user_approve`.
- Bounded payload validation enforces `objective <= 16,384` bytes and IDs `<= 128` bytes, plus maximum IPC frame limit (`10 MiB` default).

## 2. Operations Summary

| Action | Required Fields | Optional Fields | Behavior |
| :--- | :--- | :--- | :--- |
| `workflow.create` | `objective` | `schema_version`, `user_id`, `session_id`, `auto_plan`, `auto_execute`, `wait`, `preferred_model` | Creates `Draft` workflow; optionally plans and spawns/executes |
| `workflow.plan` | `workflow_id` | `schema_version`, `plan`, `preferred_model`, `auto_execute`, `wait`, `is_revision`, `actor` | Generates (or validates provided) `WorkflowPlan` via `PlanValidator`; issues approvals if high-risk |
| `workflow.list` | — | `state`, `limit` (`1..=100`), `schema_version` | Returns workflow list with step-derived `WorkflowProgress` and telemetry snapshot |
| `workflow.get` | `workflow_id` | `schema_version` | Returns full `WorkflowDetail` (`workflow`, `steps`, `approvals`, `latest_checkpoint`, `progress`) |
| `workflow.approve` | `workflow_id`, `approval_id` | `decision_by`, `session_id`, `auto_resume`, `wait` | RBAC + HMAC-SHA256 verification; unlocks step and spawns execution if `auto_resume` |
| `workflow.reject` | `workflow_id`, `approval_id` | `decision_by`, `reason` | Denies approval, marks step `Failed` (`approval_rejected`) and fails workflow if required |
| `workflow.pause` | `workflow_id` | `actor` | Signals cooperative pause between DAG batches and writes checkpoint |
| `workflow.resume` | `workflow_id` | `actor`, `wait` | Resumes `Paused`/`Ready` workflow; refuses blind resume on unresolved `RecoveryRequired` steps |
| `workflow.cancel` | `workflow_id` | `actor` | Cancels active execution token, marks uncompleted steps `Cancelled`, preserves finished steps |
| `workflow.retry_step` | `workflow_id`, `step_id` | `actor`, `auto_resume`, `wait` | Re-queues `Failed`/`RecoveryRequired` step (re-issuing fresh approval if high-risk) |
| `workflow.get_events` | `workflow_id` | `since_seq`, `limit` (`1..=500`) | Returns append-only monotonically ordered `WorkflowEvent` slice |
| `workflow.telemetry` | — | — | Returns latency percentiles (`planning_ms`, `model_latency_ms`, `workflow_duration_ms`, `step_duration_ms`, `approval_wait_ms`), counts, and NVML GPU snapshot |

## 3. Disconnect & Restart Safety

- Because all workflow definitions, step states, approvals, checkpoints, and monotonic events persist transactionally in SQLite (`son_workflows.db`), an abrupt desktop Named Pipe disconnect leaves active workflows running or checkpointed safely on the Rust backend. Reconnecting WPF clients immediately reconstruct full dashboard/detail/timeline state via `workflow.list`, `workflow.get`, and `workflow.get_events`.
