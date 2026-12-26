# SON V8.0 — Baseline Audit (Phase Zero)

**Date:** 2026-12-26  
**Repository:** `C:\AI\SON`  
**Branch / HEAD:** `rustification` @ `5a32aad`  
**Baseline Package:** `SON-V7.2-RC2` (`513` files, `197.47 MB`, `512/512` SHA-256 verified, `NotSigned`)  
**Git Status at Audit Start:** `98` entries preserved intact (`0` staged, `0` deleted; `dist\` and `rc-staging\` untouched).

## 1. Existing Subsystem Inventory (Verified Against Source)

| Domain | Existing Crate / Files | Status vs V8.0 Target | Reuse Strategy |
|---|---|---|---|
| **Agent Loop & Planning** | `crates/son-core/src/agent_engine.rs` (`72 KB`: `AgentLoopLimits`, `AgentPlanner`, `AgentContextBuilder`, `PolicyMediator`, `ToolObserver`, `OutcomeVerifier`, `RecoveryManager`, `ResponseComposer`) | Strong single-turn modular foundation | Reuse; add `coworker_v8` project-level planner & supervisor |
| **Durable Workflow Engine** | `crates/son-workflow/` (`dag.rs`, `engine.rs`, `store.rs`, `planner.rs`, `validator.rs`, `security.rs`, `recovery.rs`, `memory_bridge.rs`) | Production-grade SQLite DAG engine with HMAC approvals and cross-boot recovery (`WorkflowState::RecoveryRequired`) | **Reuse directly** — do **not** create a second workflow engine |
| **Projects, Goals & Milestones** | `crates/son-memory/src/goals.rs` + `structured.rs` (`projects`, `goals`, `milestones` tables) | Basic CRUD + overdue check + flat linear `goal_to_execution_plan` | Extend additively with `objective`, `deadline`, `autonomy_level`, `project_tasks`, `project_artifacts`, `project_decisions`, `project_progress_events` |
| **Memory & Profile Isolation** | `crates/son-memory/src/structured.rs`, `vector.rs`; `crates/son-profiles/` | Per-profile WAL SQLite DBs + pin/exclude/confirm/decay | Extend `facts` additively with `project_id` + `memory_scope` for scoped project retrieval |
| **Tool & Skill Registry** | `crates/son-tools/src/registry.rs` (`ToolDefinition`, `RiskTier`, schema validation); `crates/son-core/src/skills.rs` | Strong risk/schema registry & static analysis | Extend `ToolDefinition` additively (`output_schema`, `permissions`, `supports_cancellation`, `idempotent`) |
| **Artifact Verification** | `crates/son-core/src/research.rs` (`verify_generated_artifact`) | Verifies PDF/OpenXML/PNG/JPEG/JSON/text bytes on disk | Extend with 5-stage `VerificationOutcome` (requested → attempted → tool_success → state_changed → objective_achieved) |
| **Automation & Scheduling** | `crates/son-automation/` (`autonomy.rs`, `model.rs`, `scheduler.rs`, `triggers.rs`, `engine.rs`) | Strong routine engine with `QuietHours`, `ExecutionLimits`, `PROHIBITED_ROUTINE_TOOLS`, and 3-tier `AutonomyProfile` | Reuse; layer unified Levels `0–4` `AutonomyLevel` + read-only `ProactiveDigestGenerator` |
| **Multi-Model Routing** | `crates/son-providers/` (`router.rs`, `adapters.rs`, DPAPI vaults, circuit breakers) + `crates/son-models/` | Profile-scoped BYOK + local Ollama, explicit privacy gates, no silent cloud fallback | Reuse capability discovery directly in project planner |
| **IPC & Transports** | `crates/son-ipc/` (`dispatcher.rs`, `v5_handlers.rs`, `workflow_handlers.rs`, `automation_handlers.rs`, `live_handlers.rs`) | Fail-closed Named Pipe IPC with `project.*` (`4`) & `goal.*` (`7`) actions | Add additive V8 `project.*` & `coworker.*` IPC actions |
| **WPF Desktop Workspace** | `SON.Desktop/` (`GoalsProjectsView(.xaml/.cs)`, `GoalsProjectsViewModel.cs`, `MyWorkView`, `TasksView`, `WorkflowsView`, `AutomationView`, `ActivityAndAuditView`, `MemoryView`, `ProvidersView`, `SkillsView`, `LiveComputerView`) | Basic create/list/blueprint UI (`134`-line ViewModel) | Upgrade `GoalsProjectsView` + ViewModel + `IIpcClient` with lifecycle controls, autonomy level, task graph, artifacts, decisions, history, and proactive digest |

## 2. Actual Gaps Identified for V8.0 (Incremental Milestones V8.0.1–V8.1.0)

1. **V8.0.1 — Rich Project/Goal Data Model:** `projects` lacks `objective`, `deadline`, `autonomy_level`, and linked `project_tasks`, `project_artifacts`, `project_decisions`, and `project_progress_events` tables; IPC lacks `update`, `pause`, `resume`, `archive`, `complete`, `detail`, `add_decision`, `attach_artifact`.
2. **V8.0.2 — Dependency-Aware Project Planner:** `goal_to_execution_plan` returns a flat list of `"agent_task"` stubs instead of a validated `son_workflow::WorkflowPlan` DAG with parallel branches, conditions, missing-info detection, risk/approval flags, and registry-grounded tool selection.
3. **V8.0.3 — Persistent Execution Supervisor & Reconciliation:** No `project_id ↔ workflow_id` durable supervisor mapping V8 task states (`pending`, `ready`, `running`, `waiting_for_approval`, `blocked`, `retrying`, `completed`, `failed`, `cancelled`) and reconciling external disk state across restarts to prevent duplicate consequential side effects.
4. **V8.0.4 — Scoped Project Memory & Context:** `facts` lacks `project_id` and `memory_scope` taxonomy (`user_preference`, `profile_context`, `project_knowledge`, `task_history`, `conversation_history`, `working_context`, `explicit_saved`), TTL expiration, and raw-media exclusion guard.
5. **V8.0.5 — Unified Capability Descriptor:** `ToolDefinition` lacks `output_schema`, `permissions`, `supports_cancellation`, and `idempotent` metadata exposed cleanly to the planner.
6. **V8.0.6 — 5-Stage Observe-Act-Verify Engine:** Tool `SUCCESS` must be strictly separated from external state change and objective achievement across files, code tests, browser state, documents, and workflows.
7. **V8.0.7 — Proactive Assistance Digest:** No user-configured read-only digest synthesizing overdue milestones, blocked/recovery workflows, and unfinished project tasks while honoring quiet hours and budgets.
8. **V8.0.8 — WPF Project & Artifact Workspace:** `GoalsProjectsView` needs lifecycle buttons, autonomy selector, real DAG task list, verified artifact list with open-file action, decisions log, progress history, and proactive digest panel.
9. **V8.0.9 — Unified Autonomy Levels 0–4 Policy:** Existing `AutonomyProfile` has 3 levels (`ObserveOnly`, `Assisted`, `BoundedAutonomous`); V8 needs explicit Levels `0–4` (`ObserveOnly`, `PlanAndRecommend`, `ReversibleLocal`, `ApprovedMultiStep`, `ConfiguredRecurring`) with monotonic non-escalation and hard confirmation gates for high-impact actions.
10. **V8.1.0 — Integration Scenarios A–F, Performance & Documentation:** End-to-end automated tests for all 6 scenarios (A–F), workspace Clippy + builds + tests, and all 9 `docs/V8_*.md` reports.

## 3. Non-Negotiable Constraints

- Zero rewrite of `son-workflow`, `son-automation`, `son-providers`, `son-security`, or `son-live`.
- Zero new model downloads or model inventory changes.
- Zero silent cloud fallback or unapproved monitoring.
- Zero modifications to `dist\`, `rc-staging\`, or existing user databases (additive migrations only).
