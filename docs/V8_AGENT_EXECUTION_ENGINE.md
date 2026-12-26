# SON V8.0 — Agent Execution Engine, Planner & Verification

**Date:** 2026-12-26  
**Modules:** `crates/son-core/src/coworker_v8.rs`, `crates/son-core/src/agent_engine.rs`, `crates/son-workflow/`

## 1. Execution Loop (Zero Duplicate Workflow Engines)

```mermaid
flowchart LR
    O["Observe Context & Missing Info"] --> P["ProjectPlanner (WorkflowPlan DAG)"]
    P --> VDAG["son_workflow::validate_and_toposort"]
    VDAG --> AUTH["AutonomyLevel 0-4 + HMAC Approval"]
    AUTH --> EXEC["Durable WorkflowEngine Execution"]
    EXEC --> OBS["Observe External State / Disk / Exit Code"]
    OBS --> VER["5-Stage VerificationOutcome Gate"]
    VER -->|All 5 True| DONE["V8TaskStatus::Completed"]
    VER -->|Any False| FAIL["Failed / RecoveryRequired"]
```

## 2. Dependency-Aware Planning (`build_project_plan_draft`)

- Reuses `son_workflow::WorkflowPlan`, `WorkflowStepSpec`, `CompletionCondition`, and `validate_and_toposort` — zero second workflow engine.
- Explicitly flags `missing_information` (e.g., empty objective or missing `workspace_path` for software tasks) and **never** invents deadlines or user commitments.
- Computes topological `parallel_groups` so independent read-only prep tasks execute concurrently (e.g., `s1_gather_sources` + `s2_inventory_workspace` in layer `0` before `s3_draft_report` in layer `1`).
- Selects model roles solely from **actually installed** Ollama models via `select_installed_model_for_role` (returns `None` when a role model is absent; never switches silently to cloud).

## 3. 5-Stage Observe-Act-Verify (`VerificationOutcome`)

A project task **cannot** transition to `V8TaskStatus::Completed` unless ALL five booleans hold:
1. `requested`
2. `attempted`
3. `tool_returned_success`
4. `external_state_changed`
5. `objective_achieved`

Concrete verifiers:
- `verify_artifact_outcome`: invokes `research::verify_generated_artifact` (PDF `%PDF-`+`%%EOF`, OpenXML `PK\x03\x04`, PNG, JPEG, JSON, non-empty text) plus real SHA-256 hex digest.
- `verify_code_test_outcome`: requires `exit_code == 0` **and** non-empty test summary.
- `verify_browser_outcome`: requires observed URL matching expected prefix **and** non-empty observed page title.
- `commit_verified_task_completion`: rejects completion and marks `Failed` (`recovery_state = "verification_failed"`) whenever any stage is `false`.

## 4. Crash & Restart Reconciliation (`reconcile_project_after_restart`)

Delegates workflow recovery to `son_workflow::recovery::recover_incomplete_workflows` and reconciles `project_tasks` across backend boots:
- `Completed` tasks are **preserved** (never duplicated).
- `Running` / `Retrying` tasks whose target artifact already exists and passes `verify_generated_artifact` become `Blocked` (`artifact_already_present_verify_before_retry`).
- Interrupted non-idempotent tasks become `Blocked` (`manual_verification_required_non_idempotent`).
- Interrupted idempotent tasks with no emitted artifact safely return to `Ready`.
- Cross-boot `WaitingForApproval` tasks linked to `RecoveryRequired` workflows preserve approval gating (`approval_expired_reapproval_required`).

## 5. Known Limitations

- The deterministic planner covers software, research, and milestone-based goals cleanly; richer LLM-assisted DAG drafting over live Ollama remains optional via existing `WorkflowPlanner`.
- Task-to-workflow automatic background dispatch loops reuse existing `WorkflowEngine` and manual/IPC invocation; automatic unattended multi-task background launching is intentionally gated by `AutonomyLevel`.
