# Milestone 3 — Persistent Background Runtime (`M3_BACKGROUND_RUNTIME`)

**Status:** Complete & Verified  
**Primary Crates:** `son-runtime`, `son-workflow`, `son-automation`, `son-core`, `son-ipc`

## Delivered Capabilities

1. **`son-runtime` Durable Leases & Heartbeats ([lease_store.rs](file:///C:/AI/SON/crates/son-runtime/src/lease_store.rs), [supervisor.rs](file:///C:/AI/SON/crates/son-runtime/src/supervisor.rs))**
   - Added SQLite WAL `RuntimeLeaseStore` with atomic TTL leases and persistent task heartbeats.
   - Added `UiLifecyclePosture` & `RuntimeLifecycleReport` and integrated stale heartbeat recovery on startup + lease release on clean shutdown.

2. **`son-workflow` Migration v2 ([migrations.rs](file:///C:/AI/SON/crates/son-workflow/src/migrations.rs), [store.rs](file:///C:/AI/SON/crates/son-workflow/src/store.rs))**
   - Added schema version 2 (`workflow_leases`), lease acquire/release/reclaim APIs, and `count_recent_failed_workflows`.

3. **`son-automation` Real Condition Inputs ([engine.rs](file:///C:/AI/SON/crates/son-automation/src/engine.rs))**
   - Wired `WorkflowStore::count_recent_failed_workflows`, `HealthMonitor` unavailable components, and condition evaluation latency metrics directly into `AutomationEngine::tick_once`.

4. **`son-core` & `son-ipc` Per-Profile Engines & Lifecycle APIs ([orchestrator.rs](file:///C:/AI/SON/crates/son-core/src/orchestrator.rs), [dispatcher.rs](file:///C:/AI/SON/crates/son-ipc/src/dispatcher.rs))**
   - Scoped `son_workflows.db` and `son_automations.db` per user profile under `workflows_dir` / `routines_dir`.
   - Shared `HealthMonitor` between `SonOrchestrator` and `AutomationEngine`.
   - Added `runtime.lifecycle_status`, `runtime.set_posture`, and `runtime.recover_stale` IPC actions.

## Verification

- Verified with `cargo test -p son-runtime -p son-workflow -p son-automation -p son-core -p son-ipc -j 2 -- --test-threads=1` and strict `cargo clippy -- -D warnings`.
