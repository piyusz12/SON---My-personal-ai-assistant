# SON V8.4.1 — Baseline Audit & Repository Preservation

**Date:** 2026-12-27  
**Repository:** `C:\AI\SON`  
**Branch:** `rustification`  
**Git HEAD:** `0f191f7`  
**Status entries before V8.4.1 edits:** `61` (after V8.4.1: `64`; zero resets, cleans, stashes, commits, or pushes).

## 1. Preserved V8.4 Baseline Snapshot

Captured before any V8.4.1 source modifications under [docs/evidence/v841_release_acceptance/](file:///C:/AI/SON/docs/evidence/v841_release_acceptance/):

- Working-tree patch: [v84_baseline_working_tree.patch](file:///C:/AI/SON/docs/evidence/v841_release_acceptance/v84_baseline_working_tree.patch)
- Baseline manifest: [v84_baseline_manifest.json](file:///C:/AI/SON/docs/evidence/v841_release_acceptance/v84_baseline_manifest.json)
- Reviewed all seven V8.4 reports and [v84_multi_app_e2e_results.json](file:///C:/AI/SON/docs/evidence/v84_computer_use/v84_multi_app_e2e_results.json) (`6/6` Debug demonstrations passing).

## 2. Preserved V8.3.1 Release Binaries (Bit-for-Bit Verified Post-Milestone)

| Artifact | Path | SHA-256 (Before & After) |
|---|---|---|
| V8.3.1 Release Backend | `C:\AI\SON\target-v831-release-acceptance\release\son-backend.exe` | `5DAB5212CA2365B5C613592AA983F1614405496911901C66346AFF0BEE284AC5` |
| V8.3.1 Release Desktop | `C:\AI\SON\build-v831-release-acceptance\bin\SON.Desktop\release\SON.Desktop.exe` | `C1553B3E2DE5C6AE76CD7B26BEB1E6AA592DDE3029D483DD718B9469B95E22E7` |

## 3. Pre-Existing Running Processes (Verified Untouched Before & After)

| PID | Process | Executable Path |
|---|---|---|
| `9888` | `ollama` | `C:\Users\piyush\AppData\Local\Programs\Ollama\ollama.exe` |
| `27736` | `son-backend` | `C:\AI\SON\target\release\son-backend.exe` |
| `7520` | `SON.Desktop` | `C:\AI\SON\SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.exe` |
| `17768` | `SON.Desktop` | `C:\AI\SON\SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.exe` |
| `30024` | `SON.Desktop` | `C:\AI\SON\SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.exe` |

## 4. Installed Local Ollama Inventory (Unchanged)

`mimo-v2.6:latest` (`6.6 GB`), `qwen3.5:4b` (`3.3 GB`), `qwen3-vl:8b` (`6.1 GB`), `nomic-embed-text:latest` (`274 MB`), `Qwen3:8b` (`5.2 GB`). No models downloaded, deleted, or swapped to cloud.

## 5. Exact Security Gap Found in V8.4 Baseline

1. Direct IPC calls to `computer.click_element` and `computer.enter_text` in `multi_app_handlers.rs` only checked `approval_id.is_none()` without validating or consuming the ticket via `ApprovalManager::verify_and_consume`.
2. `execute_resolve_multi_app` for `cross_app_transfer` resolved the ticket to `Approved` without atomically consuming it or verifying exact `(hwnd, resolved_pid, process_name, app_kind, text_sha256)`.
3. `cancel_active_multi_app_on_kill` called `resolve_request(..., false, ...)`, which only cancelled `Pending` tickets and could miss already-`Approved` unconsumed tickets or standalone `computer.*` grants.
4. `click_element` / `enter_text` did not pin execution to the exact approved `hwnd` and `resolved_pid` inside `son-windows::WindowsComputerUse`.
