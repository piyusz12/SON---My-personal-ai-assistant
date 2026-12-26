# SON V8.0.1 — Project Memory Quality & Profile Isolation Report

**Date:** 2026-12-26  
**Source Hardening:** `crates/son-memory/src/goals.rs::summarize_project_context`  
**Harnesses:** `run_v801_exec_mem_iso.py` (live Named Pipe + real backend restart) + `v8_coworker_scenarios.rs`.

## 1. 4-Bucket Context Summary Hardening

`summarize_project_context` was upgraded so generated summaries **never** silently promote assumptions into facts. Every summary explicitly separates:
1. **`Confirmed facts:`** — `confirmation_status == "confirmed"` and `memory_scope != "working_context"`.
2. **`Pending decisions:`** — non-active decisions and `WaitingForApproval` tasks.
3. **`Key decisions:`** — active user/planner decisions.
4. **`Assumptions:`** — unconfirmed or `working_context` notes.
5. **`Unknown information:`** — missing `objective`, missing `workspace_path`, unset `deadline`, and blocked task reasons.

## 2. Live Verification Results (`run_v801_exec_mem_iso.py`)

- **Duplicate prevention:** Inserting `"Primary backend is Rust"` twice yielded `dedup_count = 2` total rows (1 Rust + 1 assumption) via `ON CONFLICT(fact) DO UPDATE`.
- **4-bucket separation:** Verified `Confirmed facts:`, `Pending decisions:`, `Assumptions:`, `Unknown information:`, `"Workspace directory path not specified."`, `"Deadline not specified."`, and confirmed `"Assume cache size 512MB"` appeared **after** `Assumptions:`.
- **Deletion affects retrieval:** Deleting `"Primary backend is Rust"` immediately removed it from the subsequent `project.context_summary` response.
- **Raw media & credential rejection (verified in V8.0 + `v8_coworker_scenarios`):** `data:image/png;base64,...` and `ghp_...` rejected with `MemoryError::Validation`.

## 3. Two-Profile Isolation Across Backend Restart

Created two independent profiles via live IPC:
- Profile A: `Alpha Profile` (`Friday`) — created `"Friday Private Project"` + `"Friday only note"`.
- Profile B: `Beta Profile` (`Nova`) — switched active profile to B:
  - **Before restart:** `project.list` returned **`0`** projects; direct `project.get_detail` against Profile A's `project_id` returned an **error**.
  - **After killing & restarting `son-backend.exe`:** switched back to Profile B; `project.list` returned **`0`** projects; direct `project.get_detail` against Profile A's `project_id` returned an **error**.
