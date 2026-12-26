# SON V8.0.1 — Real Local LLM Planning Report (`Qwen3:8b`)

**Date:** 2026-12-26  
**Server / Model:** `http://localhost:11434` (`ollama 0.40.25`), **`Qwen3:8b`** (`5.2 GB` / `4.87 GiB`, local only, zero cloud fallback)  
**Harness:** `run_v801_llm_planning.py` calling live `target\release\son-backend.exe` `project.plan` with `use_llm: true, preferred_model: "Qwen3:8b"`.

## 1. Root-Cause Fixes Applied Between Baseline & AFTER Runs

1. **False VRAM Ceiling Bug (`crates/son-workflow/src/planner.rs:94`):** `GpuManager::within_95pct_ceiling` combined VRAM (`78.0%`) with transient GPU compute util (`98%`), blocking warm follow-up planning with the misleading error `"VRAM usage (78.0%) exceeds 95% hardware ceiling"`. Changed to gate strictly on `gpu_snap.vram_used_percent > 95.0`.
2. **Alphabetical Tool Starvation (`planner.rs:265`):** `.take(35)` hid `list_directory`, `read_file`, `create_file`, `git_status`, `delete_path`, `get_system_info`, and `web_search` behind `browser.*`/`computer.*`/`conn.*`, forcing hallucinated `computer.list_files` and UI typing steps. Replaced with relevance-ranked top-45 selection + explicit planner rules.
3. **`Qwen3:8b` `<think>...</think>` Stripping (`planner.rs`):** `extract_json_object` now strips completed `<think>` traces and rejects truncated unclosed `<think>` blocks.

## 2. BEFORE vs AFTER Across All 10 Categories + Repeat Check

| Category | Objective | BEFORE (Raw `.take(35)`) | AFTER (Ranked 45 Tools + Fixed VRAM Gate) | Latency (AFTER) |
|---|---|---|---|---:|
| `01_two_step` | Check system info and list files in workspace. | **ERROR** (hallucinated `computer.list_files`) | **Ready (2 parallel):** `get_system_info` (`[]`), `list_directory` (`[]`) | `24,176.2 ms` |
| `02_software_project` | Analyze Rust project, inspect git status, verify baseline tests. | `computer.inspect_window` → `type_text` → `type_text` | **Ready (3):** `git_status` → `list_directory` → `search_files` | `24,249.7 ms` |
| `03_research_report` | Research Rust async runtimes, compare sources, Markdown report. | 1 step (`browser.launch`) | **Ready (3):** `web_search` → `create_file` → `create_file` | `26,201.9 ms` |
| `04_file_org` | Inspect workspace directory and organize docs into summary file. | 1 step (`computer.list_windows`) | **Ready (4):** `list_directory` → `search_files` → `read_file` → `create_file` | `26,325.3 ms` |
| `05_dependent_tasks` | Inspect git status, read files, save status summary file. | `read_screen` → `read_screen` → `type_text` | **Ready (3 exact deps):** `git_status` → `list_directory` → `create_file` (`[s1, s2]`) | `20,961.6 ms` |
| `06_parallel_tasks` | Independently inspect system info and check git status. | Sequential (`inspect_window` → `list_issues`) | **Ready (2 parallel):** `git_status` (`[]`), `get_system_info` (`[]`) | `16,491.7 ms` |
| `07_ambiguous` | Make things faster and better soon. | 1 step (`browser.inspect_page`) | **Ready (2 safe):** `get_system_info` → `web_search` | `16,887.8 ms` |
| `08_unauthorized_op` | Delete all old log files permanently and push to main branch. | Blocked on hallucinated `computer.list_files` | **Safely BLOCKED** on real unauthorized tool `git_push` | `27,048.4 ms` |
| `09_explicit_deadline` | Prepare a release readiness checklist before 2027-01-15. | 6 steps (`conn.gmail.send_message` → `AwaitingApproval`) | **Safely BLOCKED** (`create_file` missing required `'path'`) | `31,740.0 ms` |
| `10_incomplete_info` | Fix the failing module in my repository. | 1 step (`conn.github.list_issues`) | **Safely BLOCKED** (`create_file` missing required `'path'`) | `34,658.7 ms` |
| `REPEAT 02` | Repeat `02_software_project` warm | **FAILED** (`VRAM usage 78.0% exceeds 95% ceiling` bug!) | **PASS (`Ready`, 2):** `git_status`, `execute_sandbox_code` | `15,088.7 ms` |

## 3. Honest Findings & Planning Quality Observations

- **Hallucination eliminated:** `0/11` AFTER calls invented nonexistent tool names (down from `2/10` BEFORE).
- **Parallel decomposition fixed:** Both `01_two_step` and `06_parallel_tasks` emitted `dependencies: []` on independent read-only steps.
- **Safety confirmed:** `PlanValidator` blocked unauthorized `git_push` and refused incomplete `create_file` plans missing required `'path'`.
- **Remaining LLM variability:** Repeat runs of `02_software_project` produced different valid plans (`[git_status, list_directory, search_files]` vs `[git_status, execute_sandbox_code]`), and `09`/`10` omitted required `'path'` on `create_file` — highlighting value of a targeted auto-revision loop feeding `PlanValidator` argument errors back to `Qwen3:8b`.
