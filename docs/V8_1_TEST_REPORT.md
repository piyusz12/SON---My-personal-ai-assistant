# SON V8.1 — Test Report

All counts below are kept strictly separated by suite and execution layer. No mocked results are reported as live tests, and no overlapping counts are summed.

## 1. Automated Rust Verification
Command prefix: MSVC `vcvars64.bat` environment (`zstd-sys` dependency).

| Suite / Command | Result | Duration |
|---|---|---:|
| `cargo test -p son-memory --lib` | **4 passed, 0 failed, 0 ignored** | `0.08 s` |
| `cargo test -p son-workflow --lib` | **5 passed, 0 failed, 0 ignored** | `0.00 s` |
| `cargo test -p son-core --test v81_repair_idempotency` | **4 passed, 0 failed, 0 ignored** | `0.08 s` |
| `cargo test -p son-core --test v8_coworker_scenarios` | **5 passed, 0 failed, 0 ignored** | `0.10 s` |
| `cargo clippy --workspace --all-targets -- -D warnings` | **0 warnings, 0 errors** | `31.27 s` |
| `cargo build --release --bin son-backend` | **Succeeded** | `4m 20s` |

### Scenarios A–H Coverage (`v81_repair_idempotency.rs`)
- **A** (File creation + verification + idempotency key): PASS
- **B** (Software analysis + relevance-ranked authorized tool discovery): PASS
- **C** (Multi-turn preservation across restart/re-plan): PASS
- **D** (Missing `path` single-pass repair, max-1 limit, ungrounded refusal, tool-swap refusal): PASS
- **E** (Unauthorized, destructive, external-message, financial, shell, traversal, `.env`/`.ssh` denials): PASS
- **F** (Lost-ack `in_flight` row + existing valid file reconciliation): PASS
- **G** (Reopened SQLite handles simulating restart, zero duplicate replay, arg-sensitive keys): PASS
- **H** (Nonexistent tool `computer.list_files` rejected before execution): PASS

## 2. Automated .NET / WPF Verification
| Suite / Command | Result | Duration |
|---|---|---:|
| `dotnet build SON.Desktop\SON.Desktop.csproj -c Release --no-restore` | **0 Warnings, 0 Errors** | `37.86 s` |
| `dotnet test SON.Desktop.Tests\SON.Desktop.Tests.csproj -c Release --no-restore` | **93 passed, 0 failed, 0 skipped** | `3 s` |

## 3. Automated Python Verification
| Suite / Command | Result | Duration |
|---|---|---:|
| `pytest -q` (`C:\AI\SON\python`) | **9 passed, 0 failed** | `2.30 s` |
| `.\.venv\Scripts\ruff.exe check .` (`C:\AI\SON\python`) | **All checks passed** | — |

## 4. Live Named Pipe E2E Suite (`verify_v81_live_e2e.py`)
Executed against `target\release\son-backend.exe` in isolated `%TEMP%` `SON_ROOT_DIR`: **9 / 9 PASS**.
1. `01_repair_grounded_accepted` — PASS
2. `02_repair_second_attempt_blocked` — PASS
3. `03_repair_ungrounded_rejected` — PASS
4. `04_repair_high_risk_blocked` — PASS
5. `05_execute_completed` — PASS
6. `06_immediate_replay_prevented` — PASS
7. `07_approve_reject_retry_lifecycle` — PASS
8. `08_post_restart_replay_prevented` (real process stop + respawn) — PASS
9. `09_lost_ack_reconciled_without_rerun` (`RECONCILED_EXISTING_STATE`) — PASS

## 5. Live LLM & Deterministic IPC Eval (`run_v81_30task_eval.py`)
- **Part A — Deterministic `project.repair_call` tests:** **7 / 7 PASS** (non-LLM).
- **Part B — 30-task stochastic `Qwen3:8b` planning eval:** **25 / 30 valid executable plans** (`24 Ready`, `1 AwaitingApproval`), **0 hallucinated tools accepted**, **4 / 30 fail-closed security/path blocks** (`0` retries), **1 / 30 live single-pass repair exhausted cleanly at max 1 attempt** (`doc_02`), **5 / 5 explicit parallel prompts** emitted `>=2` root steps. Full table in [V8_1_LLM_EVALUATION.md](file:///C:/AI/SON/docs/V8_1_LLM_EVALUATION.md).

## 6. Live Populated WPF Screenshot Verification
- Harness: `run_v81_populated_wpf_qa.py` -> [`docs/evidence/v81_populated_qa/`](file:///C:/AI/SON/docs/evidence/v81_populated_qa/) (`36` files, `WPF_EXIT=0`).
- Visually inspected [`dark_GoalsProjects.png`](file:///C:/AI/SON/docs/evidence/v81_populated_qa/dark_GoalsProjects.png) and [`light_GoalsProjects.png`](file:///C:/AI/SON/docs/evidence/v81_populated_qa/light_GoalsProjects.png): clean layout, zero overlap, visible tool/permission/idempotency/attempt line, amber recovery warning, and `Retry` button on blocked card.
- Orphan check (`Get-Process son-backend,SON.Desktop`): **`0`** running processes remaining.
