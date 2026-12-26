# SON V8.0.1 — Multi-Turn Planning Soak Report

**Date:** 2026-12-26  
**Harness:** `run_v801_exec_mem_iso.py` against freshly built `target\release\son-backend.exe` (`SON_ROOT_DIR` isolated in `%TEMP%`).

## 1. Test Sequence Executed (10 Independent Projects)

For each of 10 consecutive isolated projects (`Soak Backend 1` .. `Soak Backend 10`):
1. `project.create` (`objective = "Improve my existing Rust backend"`, `workspace_path = <tmp>`, `autonomy_level = 1`).
2. Turn 1: `project.plan` with `refinement = "Prioritize reliability"`.
3. Real execution of root task `s1_scan_repo` through durable V7 `WorkflowEngine` (`project.execute_task` → `COMPLETED`).
4. Turn 2: `project.plan` with `refinement = "Add tests before implementation"`.
5. Turn 3: `project.plan` with `refinement = "Keep all existing IPC contracts backward compatible"`.
6. Inspect `project.get_detail` and `project.context_summary`.

## 2. Targeted Fix Applied Before Soak

In `crates/son-ipc/src/v5_handlers.rs` (`project.plan`), added:
- Persistent recording of `refinement` / `constraints` as project decisions (`"Constraint: ..."`) appended to planning context without erasing the original project objective.
- Explicit preservation of already-`Completed` tasks (`completed_ids` skipped during `upsert_project_task`) and dependency unlocking when all upstream IDs are in `completed_ids`.

## 3. Verified Results

- **Pass rate:** **`10/10` sequences PASSED (`0` failures)**
- **Task uniqueness:** Every project retained exactly `3` unique task IDs (`0` duplicates across 3 planning turns).
- **Completed-task preservation:** `preserved_completed_count == 1` on Turn 2 and Turn 3 across all `10/10` runs; `s1_scan_repo` remained `status == "completed"`.
- **Constraint retention:** `project.context_summary` preserved all 3 constraints verbatim (`"Prioritize reliability"`, `"Add tests before implementation"`, `"Keep all existing IPC contracts backward compatible"`) alongside the original objective.
- **Note on test mode:** These 10 soak sequences used the deterministic DAG planner path (`use_llm: false`) to isolate constraint/task-persistence determinism across revisions; live `Qwen3:8b` LLM planning variability is measured separately in `docs/V8_0_1_LLM_PLANNING_REPORT.md`.
