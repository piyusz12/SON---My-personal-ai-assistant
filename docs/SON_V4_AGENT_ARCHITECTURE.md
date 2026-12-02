# SON V4 — Autonomous Agent & Durable Workflow Engine Architecture

**Version:** 4.0.0-alpha  
**Repository:** `C:\AI\SON` (branch `rustification`)  
**Target Platform:** Windows 11 x64 — AMD Ryzen 7 7840HS (8C/16T), NVIDIA RTX 4060 Laptop GPU (8 GB VRAM), 16 GB DDR5 RAM  
**Primary Runtime:** Rust workspace (`crates/` + `apps/son-backend`) + C# .NET 8 WPF (`SON.Desktop`) over Named Pipe IPC (`\\.\pipe\son_desktop_ipc`)

---

## 1. Architectural Vision & V3 Integration Principles

SON V4 evolves the verified V3 Rust-native Windows assistant into a stateful, inspectable, policy-governed **Autonomous Agent & Durable Workflow Engine** without replacing or duplicating V3's core subsystems.

### Non-Duplication Mapping (V3 Reuse Guarantees)

| Capability | Existing V3 Component | V4 Integration Strategy |
| :--- | :--- | :--- |
| Tool Registry & Schemas | `son-tools::DefensiveToolRegistry` | Reused directly for plan validation (`get_definition`, `validate_arguments`, `to_ollama_tools`) and step execution. Zero duplicate registries. |
| Security Policy & RBAC | `son-security::{SecurityPolicyEngine, IdentityManager, SessionManager, ApprovalManager}` | Every step is evaluated through `SecurityPolicyEngine::evaluate_action`. High-risk actions bind HMAC-SHA256 approvals to `workflow_id`, `step_id`, `tool_name`, `args_hash`, `user_id`, `session_id`, and `expires_at`. |
| Audit Logging & Redaction | `son-security::audit::{SecurityAuditLogger, redact_secrets, canonical_args_hash}` | Security decisions emit structured JSON lines to `logs/security_audit.jsonl` with automatic secret scrubbing. |
| 4-Tier Execution Spine | `son-execution::{ExecutionRouter, ActionExecutor}` | Workflow orchestrator dispatches steps solely through `ExecutionRouter::route`, preserving Tier 1–4 semantics and post-execution verification. |
| Local LLM Orchestration | `son-models::{OllamaClient, GpuManager}` | AI planner queries local Ollama models with VRAM-aware selection (`GpuManager`), strict timeouts, and deterministic offline fallback. |
| Persistent Memory | `son-memory::{MemoryManager, StructuredMemory, VectorStore}` | Structured workflow outcomes & user-approved lessons live in `StructuredMemory`/`VectorStore`; durable workflow state lives in a dedicated SQLite database `<memory_dir>/son_workflows.db` using identical WAL conventions (protecting existing `son_structured.db` data). |
| Telemetry & Events | `son-telemetry::PerformanceMetrics`, `son-runtime::EventBus` | Planning/step/model latency recorded in `PerformanceMetrics`; live workflow events emitted on `EventBus`. |
| Desktop IPC & UI | `son-ipc::ProtocolDispatcher`, `SON.Desktop` | Versioned `workflow.*` actions added to `ProtocolDispatcher`; new `WorkflowsView` + `WorkflowViewModel` added cleanly alongside existing Cyber Glass views. |

---

## 2. High-Level System Architecture

```mermaid
flowchart TB
    UI["SON.Desktop (C# .NET 8 WPF)<br/>WorkflowsView / WorkflowViewModel"]
    IPC["Named Pipe IPC (\\\\.\\pipe\\son_desktop_ipc)<br/>+ Loopback HTTP/WS (Token Authenticated)"]
    DISP["son-ipc::ProtocolDispatcher<br/>(workflow.create/plan/list/get/approve/reject/pause/resume/cancel/retry_step/get_events)"]
    ORCH["son-core::SonOrchestrator"]
    WF["son-workflow::WorkflowEngine"]
    PLAN["WorkflowPlanner<br/>(Ollama Structured JSON + Deterministic Fallback)"]
    VAL["PlanValidator & DAG Check<br/>(Kahn Topo Sort + Registry + PolicyEngine)"]
    EXEC["WorkflowOrchestrator<br/>(Bounded Concurrency + Timeouts + Checkpoints)"]
    REC["RecoveryManager<br/>(Startup Reconciliation & Safe Resume)"]
    SEC["son-security<br/>(PolicyEngine + HMAC Approvals + AuditLog)"]
    ROUTER["son-execution::ExecutionRouter -> DefensiveToolRegistry"]
    STORE["SQLite WorkflowStore<br/>(<memory_dir>/son_workflows.db, WAL + Versioned Migrations)"]
    MEM["son-memory::MemoryManager<br/>(Outcomes, Preferences, Failure Lessons)"]
    OLLAMA["son-models::OllamaClient + GpuManager<br/>(Local RTX 4060 8GB Budget)"]

    UI <-->|4-byte BE JSON + SON_IPC_TOKEN| IPC
    IPC --> DISP --> ORCH --> WF
    WF --> PLAN
    PLAN <--> OLLAMA
    PLAN <--> MEM
    WF --> VAL
    VAL --> ROUTER
    VAL --> SEC
    WF --> EXEC
    EXEC --> SEC
    EXEC --> ROUTER
    EXEC --> STORE
    WF --> REC
    REC --> STORE
    EXEC --> MEM
```

---

## 3. Workflow Lifecycle & Explicit State Machine

### 3.1 Workflow States

Every workflow resides in exactly one state:

- `Draft` — Created with objective and metadata; not yet planned.
- `Planning` — Generating and validating structured plan from objective + memory context.
- `AwaitingApproval` — Plan valid, but requires initial or step-level human approval before continuing.
- `Ready` — Plan validated and executable (all prerequisites/initial approval satisfied); ready to dispatch.
- `Running` — Actively scheduling/executing eligible DAG steps.
- `Paused` — User requested pause or cooperative pause reached at safe step boundary.
- `WaitingForUser` — Non-error pause requiring user choice (e.g., ambiguous intervention or manual step).
- `Completed` — All required steps succeeded AND explicit completion conditions verified.
- `Failed` — Unrecoverable failure or exhaustion of retry budget on a required step.
- `Cancelled` — Terminated by user or cooperative shutdown request with cancellation persisted.
- `RecoveryRequired` — Process crash/restart interrupted potentially non-idempotent execution or expired prior approvals; requires explicit inspection/resolution.

### 3.2 State Transition Diagram

```mermaid
stateDiagram-v2
    [*] --> Draft
    Draft --> Planning
    Draft --> Ready : deterministic_plan_attached
    Draft --> Cancelled

    Planning --> Ready : plan_valid_auto_executable
    Planning --> AwaitingApproval : plan_requires_approval
    Planning --> Failed : malformed_or_rejected_plan
    Planning --> Cancelled

    AwaitingApproval --> Ready : approval_granted
    AwaitingApproval --> Running : step_approval_granted_resume
    AwaitingApproval --> Failed : approval_rejected_or_expired
    AwaitingApproval --> Cancelled
    AwaitingApproval --> RecoveryRequired : backend_restarted

    Ready --> Running
    Ready --> Paused
    Ready --> Cancelled

    Running --> Completed : all_required_verified
    Running --> AwaitingApproval : runtime_high_risk_gate
    Running --> Paused : pause_requested
    Running --> WaitingForUser : user_intervention_needed
    Running --> Failed : permanent_required_step_failure
    Running --> Cancelled : cancel_requested
    Running --> RecoveryRequired : crash_or_interrupted_in_flight

    Paused --> Running : resume_requested
    Paused --> AwaitingApproval : resume_needs_approval
    Paused --> Cancelled
    Paused --> Planning : revise_plan

    WaitingForUser --> Running : intervention_resolved
    WaitingForUser --> Planning : revise_plan
    WaitingForUser --> Cancelled

    RecoveryRequired --> Running : safe_recovery_confirmed
    RecoveryRequired --> AwaitingApproval : reapproval_required
    RecoveryRequired --> Planning : revise_plan
    RecoveryRequired --> Cancelled
    RecoveryRequired --> Failed : unrecoverable_abort

    Failed --> Planning : revise_plan
    Failed --> Running : retry_eligible_step
```

All transitions MUST go through `WorkflowState::transition(from, to)`. Invalid transitions return `WorkflowError::InvalidTransition { from, to }`, log a structured diagnostic warning, and optionally record a diagnostic entry without mutating workflow state.

### 3.3 Completion Invariant

A workflow **cannot** transition to `Completed` unless:
1. Zero `required == true` steps are in `Pending`, `WaitingApproval`, `Ready`, `Running`, `Paused`, `WaitingForUser`, `Failed`, `Cancelled`, or `RecoveryRequired`.
2. Every executed required step passed its declared `CompletionCondition` verification.
3. No unresolved pending or unconsumed approval blocks completion.

---

## 4. Core Interfaces & Structured Plan Schema

### 4.1 Versioned Plan JSON Schema (`schema_version = "1.0"`)

```json
{
  "schema_version": "1.0",
  "planner_model": "llama3.2:latest",
  "summary": "Inspect workspace files, summarize target README, and save output report.",
  "steps": [
    {
      "step_id": "step_1",
      "title": "Read target workspace file",
      "description": "Read the synthetic input note to gather facts.",
      "tool_name": "read_file",
      "arguments": { "path": "C:/AI/SON/data/workflow_demo/input.txt" },
      "dependencies": [],
      "expected_result": "Text content of input.txt",
      "risk_tier": "low",
      "requires_approval": false,
      "retry_eligible": true,
      "idempotent": true,
      "max_retries": 2,
      "timeout_seconds": 15.0,
      "required": true,
      "completion_condition": { "type": "non_empty_output" }
    }
  ]
}
```

### 4.2 Rust Crate Layout (`crates/son-workflow`)

- `model.rs` — `WorkflowRecord`, `WorkflowStepRecord`, `WorkflowPlan`, `WorkflowStepSpec`, `CompletionCondition`, `WorkflowEvent`, `WorkflowApprovalRecord`, `WorkflowCheckpoint`, `FailureKind`.
- `state.rs` — `WorkflowState`, `StepStatus`, centralized transition matrix `WorkflowState::can_transition_to`, `StepStatus::can_transition_to`.
- `dag.rs` — Kahn's algorithm DAG validation, cycle detection, dependency satisfaction queries, topological layer ordering.
- `validator.rs` — `PlanValidator` checking JSON schema version, registered tools in `DefensiveToolRegistry`, parameter schemas via `ToolDefinition::validate_arguments`, denied/unauthorized checks in `SecurityPolicyEngine`, enforced `classify_risk`, and resource limits.
- `planner.rs` — `WorkflowPlanner` integrating `OllamaClient`, `GpuManager`, `MemoryManager`, hardware-safe model selection policy, strict JSON extraction, plan revision, and deterministic offline fallback.
- `security.rs` — `WorkflowApprovalBinding` (HMAC-SHA256 over `approval_id | workflow_id | step_id | tool_name | args_hash | user_id | session_id | expires_at`), integrating tightly with `SecurityPolicyEngine` & `ApprovalManager`.
- `migrations.rs` / `store.rs` — Versioned SQLite migrations and transactional `WorkflowStore` (`<memory_dir>/son_workflows.db`).
- `recovery.rs` — Startup discovery of incomplete workflows, checkpoint inspection, idempotency classification, stale approval invalidation, and safe resumption.
- `memory_bridge.rs` — `WorkflowMemoryBridge` querying `MemoryManager` for prior patterns/preferences/failures and recording distilled workflow outcomes (never polluting permanent memory automatically with arbitrary chatter).
- `engine.rs` — `WorkflowEngine` and bounded-concurrency DAG `WorkflowOrchestrator` with cooperative cancellation tokens, pause/resume signals, timeouts, retry policies, and `EventBus` + `PerformanceMetrics` telemetry.

---

## 5. Persistence & SQLite Schema (`<memory_dir>/son_workflows.db`)

Pragmas matching `son-memory::StructuredMemory`:
- `PRAGMA journal_mode = WAL;`
- `PRAGMA synchronous = NORMAL;`
- `PRAGMA foreign_keys = ON;`
- `PRAGMA temp_store = MEMORY;`

### Tables (Migration V1)

1. `schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL)`
2. `workflows`:
   - `workflow_id TEXT PRIMARY KEY`
   - `objective TEXT NOT NULL`
   - `state TEXT NOT NULL`
   - `correlation_id TEXT NOT NULL`
   - `user_id TEXT NOT NULL`
   - `session_id TEXT NOT NULL`
   - `planner_model TEXT`
   - `plan_version TEXT`
   - `plan_json TEXT`
   - `summary TEXT`
   - `error_message TEXT`
   - `revision INTEGER NOT NULL DEFAULT 0`
   - `boot_id TEXT NOT NULL`
   - `created_at TEXT NOT NULL`, `updated_at TEXT NOT NULL`, `started_at TEXT`, `completed_at TEXT`
3. `workflow_steps`:
   - `(workflow_id, step_id)` composite `PRIMARY KEY` (`FOREIGN KEY(workflow_id) REFERENCES workflows(workflow_id) ON DELETE CASCADE`)
   - `seq_order INTEGER NOT NULL`, `title TEXT NOT NULL`, `description TEXT NOT NULL`
   - `tool_name TEXT NOT NULL`, `arguments_json TEXT NOT NULL`, `args_hash TEXT NOT NULL`
   - `dependencies_json TEXT NOT NULL`, `expected_result TEXT NOT NULL`
   - `risk_tier TEXT NOT NULL`, `requires_approval INTEGER NOT NULL`, `retry_eligible INTEGER NOT NULL`, `idempotent INTEGER NOT NULL`
   - `max_retries INTEGER NOT NULL`, `retry_count INTEGER NOT NULL DEFAULT 0`, `timeout_seconds REAL NOT NULL`, `required INTEGER NOT NULL DEFAULT 1`
   - `completion_condition_json TEXT NOT NULL`, `status TEXT NOT NULL`
   - `started_at TEXT`, `completed_at TEXT`, `duration_ms REAL`, `output_json TEXT`, `error_message TEXT`, `failure_kind TEXT`, `verified INTEGER NOT NULL DEFAULT 0`
4. `workflow_events`:
   - `id INTEGER PRIMARY KEY AUTOINCREMENT`
   - `workflow_id TEXT NOT NULL`
   - `seq INTEGER NOT NULL` (`UNIQUE(workflow_id, seq)`)
   - `event_type TEXT NOT NULL`, `step_id TEXT`, `actor TEXT NOT NULL`, `correlation_id TEXT NOT NULL`
   - `payload_json TEXT NOT NULL`, `created_at TEXT NOT NULL`
5. `workflow_approvals`:
   - `approval_id TEXT PRIMARY KEY`
   - `workflow_id TEXT NOT NULL`, `step_id TEXT NOT NULL`
   - `tool_name TEXT NOT NULL`, `args_hash TEXT NOT NULL`, `user_id TEXT NOT NULL`, `session_id TEXT NOT NULL`
   - `risk_tier TEXT NOT NULL`, `status TEXT NOT NULL`, `hmac_binding TEXT NOT NULL`, `boot_id TEXT NOT NULL`
   - `requested_at TEXT NOT NULL`, `expires_at REAL NOT NULL`, `resolved_at TEXT`, `resolved_by TEXT`, `consumed_at TEXT`, `reason TEXT`
6. `workflow_checkpoints`:
   - `checkpoint_id TEXT PRIMARY KEY`
   - `workflow_id TEXT NOT NULL`
   - `last_event_seq INTEGER NOT NULL`
   - `state TEXT NOT NULL`
   - `completed_steps_json TEXT NOT NULL`
   - `in_flight_steps_json TEXT NOT NULL`
   - `context_json TEXT NOT NULL`
   - `boot_id TEXT NOT NULL`, `created_at TEXT NOT NULL`

---

## 6. Security & Approval Model

1. **Zero LLM Direct Execution:** LLM planners output JSON plans only. Every step must reference an existing enabled tool in `DefensiveToolRegistry` and pass `validate_arguments`.
2. **Mandatory PolicyEngine Gate:** Validation verifies `SecurityPolicyEngine::is_tool_authorized` and denies `DENIED_OPERATIONS`. Execution always routes through `ActionExecutor` -> `SecurityPolicyEngine::evaluate_action`.
3. **True Risk Classification:** Planner-supplied risk fields can only *escalate* risk; `classify_risk(tool_name, arguments, def.risk_tier)` enforces authoritative minimum risk (`High` triggers approval gate).
4. **Scoped Single-Use HMAC Approvals:**
   - Bound via HMAC-SHA256 to `(approval_id, workflow_id, step_id, tool_name, args_hash, user_id, session_id, expires_at)`.
   - Also backed by `son-security::ApprovalManager` single-use ticket during step execution.
   - Any modification of arguments, mismatched workflow/step/tool/user/session, expiration, replay, or prior-boot token (`boot_id` mismatch) is rejected fail-closed.
   - Approver RBAC checked via `IdentityManager::can_user_approve`.
5. **Secret Redaction & Auth:** All logged event payloads, tool arguments/outputs stored for UI/telemetry, and `son.log` trace fields pass through `redact_secrets`. All `workflow.*` IPC actions require authenticated Named Pipe/WS/HTTP sessions.

---

## 7. Recovery Behavior on Backend Startup

On `WorkflowEngine::recover_on_startup()`:
1. Query all non-terminal workflows (`Draft`, `Planning`, `AwaitingApproval`, `Ready`, `Running`, `Paused`, `WaitingForUser`, `RecoveryRequired`).
2. Compare stored `boot_id` against current backend `boot_id`:
   - Any workflow left in `Running`: inspect all steps in `Running`:
     - Mark interrupted steps `RecoveryRequired`.
     - If any interrupted step has `idempotent == false`, mark workflow `RecoveryRequired` with diagnostic explaining potential unconfirmed external side effects (no fake rollback claims!).
     - If all interrupted steps have `idempotent == true` AND no side effects conflict, transition safely to `Paused` or `RecoveryRequired` (never blindly re-executing without explicit safe-resume policy or user confirmation).
   - Any pending/approved approval tied to an older `boot_id` or expired timestamp is marked `Expired` (requiring fresh user approval before any high-risk step proceeds).
   - Any workflow interrupted mid-`Planning` moves to `RecoveryRequired` / `Failed` cleanly with diagnostic event `WorkflowRecovered`.
3. Persist updated checkpoint + append `WorkflowRecovered` monotonic event atomically inside a SQLite transaction.

---

## 8. Hardware Optimization Strategy (Ryzen 7 7840HS / RTX 4060 8GB / 16GB RAM)

- **Concurrency Ceiling:** Default `max_concurrent_steps = 2` (hard cap `4`) to protect system RAM and avoid UI/Ollama contention.
- **Single-Model Loading Policy:** Query `GpuManager::snapshot()` before planning. Avoid invoking heavy vision/reasoning models alongside the planner; prefer a single loaded structured planner model (`main_model` or `qwen2.5-coder:7b` / `llama3.2:latest`) with configurable timeout (`planner_timeout_secs = 45`).
- **Context Budgeting:** Pass distilled memory snippets (max `5` relevant past workflow outcomes + top `8` facts) instead of full multi-turn chat dumps.
- **Bounded Event Retention:** Keep UI polling payloads compact (`limit` parameter on `workflow.list` and `workflow.get_events`) and avoid blocking the WPF UI thread (`async Task` + `Dispatcher.InvokeAsync`).

---

## 9. Implementation Milestones

| Milestone | Scope | Verification Criteria |
| :--- | :--- | :--- |
| **M1** | `son-workflow` crate skeleton, state machine, DAG validator, SQLite store + migrations | Unit tests for state transitions, DAG cycles, DB migrations |
| **M2** | `WorkflowPlanner` (Ollama + deterministic fallback), `PlanValidator`, `WorkflowMemoryBridge` | Unit tests rejecting malformed plans, unknown tools, bad args; valid plans accepted |
| **M3** | `WorkflowEngine` & `WorkflowOrchestrator`, security binding, bounded parallelism, retry/timeout, startup recovery | Integration tests covering all 22 scenarios + crash/restart recovery |
| **M4** | `son-core` (`SonOrchestrator`) + `son-ipc` (`workflow.*` endpoints) + telemetry correlation IDs | Auth tests, IPC roundtrip tests, end-to-end harmless demo test |
| **M5** | `SON.Desktop` `WorkflowsView` & `WorkflowViewModel` + `SON.Desktop.Tests` | C# unit tests + UI build + IPC DTO verification |
| **M6** | Benchmarks, full documentation suite (`WORKFLOW_*.md`), updated parity/readiness docs | Full Rust + .NET test pass, real measured benchmarks, clean verification |
