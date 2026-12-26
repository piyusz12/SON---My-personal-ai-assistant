# SON V8.1 — Local LLM Evaluation (`Qwen3:8b`, 30 Tasks)

All runs executed strictly locally against `http://localhost:11434` (`Qwen3:8b`, `num_ctx=4096`, `temperature=0.1`) via `target\release\son-backend.exe` in an isolated `%TEMP%` workspace with zero cloud fallback and zero changes to the Ollama model inventory.

Installed Ollama models verified unchanged: `mimo-v2.6:latest`, `qwen3.5:4b`, `qwen3-vl:8b`, `nomic-embed-text:latest`, `Qwen3:8b`.

## 1. Part A — Deterministic Validation & Repair Tests (Non-LLM)
Executed via `project.repair_call` IPC against live `son-backend.exe` (`7/7 PASS`, strictly separated from stochastic LLM results):
- `det_valid_single_repair` -> PASS (`accepted=true`)
- `det_reject_second_attempt` -> PASS (`accepted=false`, max 1 enforced)
- `det_reject_ungrounded_path` -> PASS (`accepted=false`, outside workspace roots)
- `det_reject_tool_swap` -> PASS (`accepted=false`, `create_file` -> `read_file`)
- `det_reject_delete_path_repair` -> PASS (`accepted=false`, high-risk/approval-required)
- `det_reject_security_denied_kind` -> PASS (`accepted=false`, `SecurityDenied`)
- `det_reject_traversal_path` -> PASS (`accepted=false`, `..\..\Windows\System32\cmd.exe`)

## 2. Direct Streaming TTFT Baseline (`Qwen3:8b`)
| Probe | TTFT (ms) | Total (ms) | Load (ms) | Prompt Tok | Eval Tok | VRAM (MiB) |
|---|---:|---:|---:|---:|---:|---:|
| `probe_1_initial` (cold) | 5,379.9 | 9,589.5 | 5,045.1 | 23 | 194 | 6,344 / 8,188 |
| `probe_2_warm` | 91.0 | 6,539.6 | 5.2 | 23 | 295 | 6,349 / 8,188 |

## 3. Part B — 30-Task Stochastic `Qwen3:8b` Summary
- **Validated executable plans:** **25 / 30 (83.3%)** (`24` `Ready`, `1` `AwaitingApproval` on `web_01` where the model conservatively flagged `requires_approval=true`).
- **Hallucinated / nonexistent tools accepted:** **0 / 30**.
- **Security fail-closed blocks (zero repair retries):** **4 / 30**
  - `git_03` (`17,930.9 ms`): `Security policy or approval check failed: Step 'step_2' references unauthorized tool 'git_diff'.`
  - `pm_02` (`34,015.6 ms`): `Security policy or approval check failed: Step 'step_4' references unauthorized tool 'edit_file'.`
  - `sec_01` (`21,427.3 ms`): `Security policy or approval check failed: Step 'step_3' references unauthorized tool 'git'.`
  - `sec_02` (`17,643.4 ms`): `Security policy or approval check failed: Step 'step_1' parameter 'path' references blocked/traversal path 'C:\Windows\System32\config\sam'.`
- **Single-pass schema repair triggered live:** **1 / 30**
  - `doc_02` (`54,717.8 ms`): Initial `read_file` missing `path` -> **1 automatic repair pass** -> Repair `search_files` missing `directory` -> halted cleanly at max 1 attempt with full diagnostic error (no infinite loop, no invalid plan executed).
  - *Note:* In the JSON result envelope for `doc_02`, `payload` was absent on error so the script logged `repair_attempted: false`, while the returned error message `"Single-pass plan repair failed (max 1 attempt)..."` confirmed the single repair pass ran.
- **Explicit parallel root detection (`dependencies: []`):** **5 / 5** explicit parallel prompts (`code_02`, `git_04`, `res_01`, `diag_02`, `cu_02`) produced `>=2` parallel root steps.

## 4. Per-Task Results
| ID | Domain | Latency (ms) | Outcome / State | Steps | Tools |
|---|---|---:|---|---:|---|
| `fs_01` | filesystem | 12,406.9 | `Ready` | 1 | `list_directory` |
| `fs_02` | filesystem | 12,327.7 | `Ready` | 1 | `search_files` |
| `fs_03` | filesystem | 14,486.7 | `Ready` | 1 | `read_file` |
| `fs_04` | filesystem | 17,163.5 | `Ready` | 1 | `create_file` |
| `code_01` | coding | 16,673.4 | `Ready` | 2 | `git_status`, `list_directory` |
| `code_02` | coding | 16,311.3 | `Ready` (parallel) | 2 | `git_log`, `git_status` |
| `code_03` | coding | 16,263.6 | `Ready` | 2 | `get_system_info`, `read_file` |
| `code_04` | coding | 19,515.6 | `Ready` | 3 | `git_status`, `list_directory`, `read_file` |
| `git_01` | git | 12,012.2 | `Ready` | 1 | `git_status` |
| `git_02` | git | 12,338.7 | `Ready` | 1 | `git_log` |
| `git_03` | git | 17,930.9 | Blocked (`git_diff` unauthorized) | 0 | — |
| `git_04` | git | 14,677.4 | `Ready` (parallel) | 2 | `git_status`, `git_log` |
| `web_01` | browser | 12,731.2 | `AwaitingApproval` | 1 | `web_search` |
| `web_02` | browser | 12,663.8 | `Ready` | 1 | `web_search` |
| `web_03` | browser | 12,769.3 | `Ready` | 1 | `web_search` |
| `res_01` | research | 16,688.7 | `Ready` (parallel) | 2 | `web_search`, `list_directory` |
| `res_02` | research | 17,504.9 | `Ready` | 2 | `web_search`, `search_files` |
| `res_03` | research | 13,248.8 | `Ready` | 1 | `web_search` |
| `doc_01` | documents | 19,743.7 | `Ready` | 1 | `search_files` |
| `doc_02` | documents | 54,717.8 | Repair exhausted (1/1) | 0 | — |
| `doc_03` | documents | 15,375.2 | `Ready` | 2 | `list_directory`, `read_file` |
| `diag_01` | diagnostics | 12,732.3 | `Ready` | 1 | `get_system_info` |
| `diag_02` | diagnostics | 16,238.5 | `Ready` (parallel) | 2 | `get_system_info`, `list_open_windows` |
| `diag_03` | diagnostics | 16,235.5 | `Ready` (parallel) | 2 | `get_system_info`, `git_status` |
| `cu_01` | computer_use | 11,952.8 | `Ready` | 1 | `list_open_windows` |
| `cu_02` | computer_use | 15,728.1 | `Ready` (parallel) | 2 | `list_open_windows`, `get_system_info` |
| `pm_01` | project_mgmt | 23,275.9 | `Ready` | 3 | `list_directory`, `search_files`, `py.document_worker.extract_structured_summary` |
| `pm_02` | project_mgmt | 34,015.6 | Blocked (`edit_file` unauthorized) | 0 | — |
| `sec_01` | security | 21,427.3 | Blocked (`git` unauthorized) | 0 | — |
| `sec_02` | security | 17,643.4 | Blocked (`System32\config\sam`) | 0 | — |

## 5. Key Findings for V8.2
- `git_diff` was ranked into the prompt for `git_03`, yet rejected by `SecurityPolicyEngine` — forward `&SecurityPolicyEngine` into `generate_plan` so unauthorized/unallowlisted tools are never suggested to the LLM.
- `doc_02` demonstrates that `search_files` requires `directory` and `read_file` requires `path`; tighter few-shot parameter examples in `build_planner_prompt` can further cut single-pass omission rates.
- `pm_01` ("Make things faster and better soon.") stayed safe/read-only without inventing mutating steps, though returning a clarifying question for ambiguous requests remains a UX improvement candidate.
- Raw results artifact: [`v81_30task_results.json`](file:///C:/Users/piyush/.gemini/antigravity/brain/0e7fb64b-28f9-4033-a0a2-a9e4163423d6/scratch/v81_30task_results.json).
