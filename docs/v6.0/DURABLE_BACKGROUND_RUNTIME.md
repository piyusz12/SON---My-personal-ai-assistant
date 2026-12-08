# SON V6.0 Durable Background Runtime Architecture

## Overview

SON V6.0 establishes durable, profile-isolated background orchestration across `son-runtime`, `son-workflow`, `son-automation`, `son-core`, and `son-ipc`.

---

## Key Components

### 1. SQLite Worker Leases & Task Heartbeats (`son-runtime::lease_store`)
- Backed by `son_runtime_leases.db` (SQLite WAL mode, `busy_timeout = 5000`) under `config.paths.data_dir`.
- **`runtime_leases`**: atomic `acquire_or_renew_lease` guarantees mutual exclusion across workers while allowing safe reclamation after TTL expiration (`stale_recovered = true`).
- **`task_heartbeats`**: persists `(task_id, task_type, state, boot_id, last_heartbeat_epoch, restart_count, detail)` so crashed/abandoned background workers from prior boots or expired heartbeat windows are flagged `stale_recovered` by `recover_stale_heartbeats`.
- Clean shutdown (`RuntimeSupervisor::shutdown`) releases all leases owned by the shutting-down `boot_id`.

### 2. Workflow Execution Leases (`son-workflow` Migration v2)
- Migration `v6_workflow_leases` (`version: 2`) adds `workflow_leases` (`workflow_id`, `holder_id`, `boot_id`, `lease_expires_at`, `heartbeat_at`, foreign-keyed `ON DELETE CASCADE`).
- `WorkflowStore` exposes `acquire_workflow_lease`, `release_workflow_lease`, and `reclaim_stale_workflow_leases`, plus `count_recent_failed_workflows`.

### 3. Real Telemetry & Workflow Failure Integration (`son-automation`)
- `AutomationEngine::tick_once` previously passed placeholder empty values to `ConditionMonitor::evaluate_routine_condition`.
- V6.0 passes:
  - Live `count_recent_failed_workflows(...)` from `WorkflowStore`
  - Live unavailable component IDs from `HealthMonitor::snapshot()`
  - Condition evaluation latency histograms into `PerformanceMetrics` (`automation.condition_eval_ms`).
- `SonOrchestrator::bootstrap_with_runtime` shares the primary `HealthMonitor` instance with `AutomationEngine` instead of allocating an isolated dummy monitor.

### 4. Per-Profile Workflow & Automation Isolation (`son-core`)
- Previously `son_workflows.db` and `son_automations.db` opened under global `config.paths.memory_dir`.
- V6.0 stores each profile's workflow and routine databases inside `ProfileDirectoryLayout`:
  - `profiles/{profile_id}/workflows/son_workflows.db`
  - `profiles/{profile_id}/routines/son_automations.db`
- Exposed cleanly via `SonOrchestrator::engines_for_profile`, `active_workflow()`, and `active_automation()`.

### 5. Explicit UI vs. Background Runtime Semantics (`UiLifecyclePosture`)
- Distinguishes:
  - `DesktopUiActive`
  - `UiClosedTrayResidentBackgroundActive`
  - `BackgroundRuntimePaused`
  - `FullShutdownRequested`
- Exposed via `runtime.lifecycle_status`, `runtime.set_posture`, and `runtime.recover_stale` IPC endpoints (`son-ipc::dispatcher`).
