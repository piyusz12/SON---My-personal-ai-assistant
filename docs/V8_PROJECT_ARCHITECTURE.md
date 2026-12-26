# SON V8.0 — Project & Goal Architecture

**Date:** 2026-12-26  
**Baseline:** SON V7.2.1-RC2 (`rustification` @ `5a32aad`)

## 1. Domain Hierarchy

```mermaid
flowchart TD
    P["User Profile (Isolated WAL SQLite + DPAPI Vault)"] --> PR["Project (objective, deadline?, autonomy 0-4, status)"]
    PR --> G["Long-Term Goal (target_date?, progress rollup)"]
    G --> M["Milestone (due_at?, status)"]
    PR --> T["ProjectTask (DAG deps, tool, verification, recovery)"]
    T --> WF["Durable WorkflowEngine (son-workflow SQLite + HMAC)"]
    PR --> A["ProjectArtifact (path, SHA-256, structural check)"]
    PR --> D["ProjectDecision (rationale, decided_by)"]
    PR --> E["ProjectProgressEvent (append-only audit)"]
    PR --> MEM["Scoped Facts (project_id + memory_scope)"]
```

- **Conversation:** Ephemeral/threaded dialogue (`conversation_messages`).
- **Task:** Executable unit inside a project DAG (`project_tasks`) linked to `son-workflow`.
- **Project:** Persistent workspace (`projects`) grouping goals, tasks, artifacts, decisions, history, and scoped memory.
- **Goal:** Measurable long-term outcome (`goals` + `milestones`).
- **Recurring Responsibility:** User-configured `son-automation` routine + read-only `ProactiveDigestGenerator`.

## 2. Additive SQLite Migration (`crates/son-memory/src/structured.rs`)

`ensure_v8_project_tables` preserves all existing V3–V7 data and tables untouched:
- **Added columns on `projects`:** `objective TEXT`, `deadline TEXT`, `autonomy_level INTEGER DEFAULT 1`, `approval_policy TEXT DEFAULT 'ask_protected'`, `profile_id TEXT`.
- **Added column on `facts`:** `memory_scope TEXT DEFAULT 'explicit_saved'`.
- **New tables (`ON DELETE CASCADE` to `projects`):** `project_tasks`, `project_artifacts`, `project_decisions`, `project_progress_events`.
- **Indexes:** `idx_project_tasks_project`, `idx_project_tasks_workflow`, `idx_project_artifacts_project`, `idx_project_decisions_project`, `idx_project_events_project`, `idx_facts_project_scope`.

## 3. IPC Contracts (`crates/son-ipc/src/v5_handlers.rs`, `dispatcher.rs`)

| Action | Purpose |
|---|---|
| `project.create` | Backward-compatible create; accepts optional `objective`, `deadline`, `autonomy_level`, `approval_policy` |
| `project.update` | Update fields; enforces `validate_autonomy_change` monotonic non-escalation |
| `project.pause` / `project.resume` / `project.archive` / `project.complete` | Explicit lifecycle state transitions with progress audit event |
| `project.get_detail` | Returns hydrated `ProjectDetailRecord` (real task/artifact/decision/event/memory counts) |
| `project.plan` | Builds cycle-free `WorkflowPlan` DAG from real capabilities & installed models; optionally persists `project_tasks` |
| `project.attach_artifact` | Runs `verify_generated_artifact` + SHA-256 before persisting |
| `project.add_decision` | Records decision and audit event |
| `project.add_memory` | Stores scoped memory via `store_scoped_memory` (rejects raw media/credentials) |
| `project.update_memory` / `project.delete_memory` | User correction & project-scoped deletion of scoped memories |
| `project.context_summary` | Bounded factual summary of project state, decisions, goals & memories |
| `project.execute_task` | Checks dependencies, actor auth, Autonomy Level `0–4`, runs through durable `WorkflowEngine`, verifies via 5-stage `VerificationOutcome`, and unlocks downstream tasks |
| `project.verify_task` | Runs live 5-stage verification (`artifact_path`, `exit_code`, `expected_url_prefix`, or linked `workflow_id`) |
| `project.cancel_task` | Cancels project task and linked durable workflow |
| `project.reconcile` | Runs `reconcile_project_after_restart` against `WorkflowStore` |
| `project.capabilities` | Exposes `DefensiveToolRegistry::list_capability_descriptors()` |
| `coworker.get_proactive_settings` / `coworker.update_proactive_settings` | Persists `ProactiveSettings` (enabled, quiet hours, budgets, authorized `watched_repos`) in `user_preferences` |
| `coworker.proactive_digest` | Read-only digest respecting persisted settings, quiet hours, item caps, and authorized `git status --short` repo watch |
| `coworker.evaluate_autonomy` | Preflight evaluation of Levels `0–4` policy |

## 4. Changed Source Files (V8.0)

- `crates/son-memory/src/structured.rs`, `goals.rs`, `lib.rs`
- `crates/son-tools/src/registry.rs`, `lib.rs`
- `crates/son-core/Cargo.toml`, `src/coworker_v8.rs`, `src/lib.rs`, `tests/v8_coworker_scenarios.rs`
- `crates/son-ipc/src/dispatcher.rs`, `src/v5_handlers.rs`
- `SON.Desktop/Models/V6CoworkerModels.cs`, `Services/IIpcClient.cs`, `Services/NamedPipeIpcClient.cs`, `ViewModels/GoalsProjectsViewModel.cs`, `Views/GoalsProjectsView.xaml`
