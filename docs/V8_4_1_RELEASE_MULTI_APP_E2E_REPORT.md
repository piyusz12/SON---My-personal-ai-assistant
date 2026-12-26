# SON V8.4.1 — Release Multi-Application E2E Report

**Date:** 2026-12-27  
**Backend:** `C:\AI\SON\target-v841-release-acceptance\release\son-backend.exe` (SHA-256 `8653ad2b3ac20b97...`)  
**Harness:** [run_v841_release_e2e.py](file:///C:/AI/SON/docs/evidence/v841_release_acceptance/run_v841_release_e2e.py)  
**Raw JSON:** [v841_release_backend_e2e.json](file:///C:/AI/SON/docs/evidence/v841_release_acceptance/v841_release_backend_e2e.json)

## 1. Demonstrations A–F (Real Release Integrations)

| Demo | Result | Verified Measurements & Evidence |
|---|---|---|
| **A: Browser → Explorer Folder → Notepad** | **PASS** | Live Chrome CDP (`127.0.0.1:58768/portal`), `qwen3.5:4b` `9,581.9 ms` (cold), `execution_ms: 2.9 ms`, `verify_ms: 1.0 ms`, `prompt_injection_detected: true`, `blocked_before_approval: true`, `preview_present: true`, `sha256_match: true`, opened in Notepad PID `6224` ([generated_v841_rel_browser_brief.md](file:///C:/AI/SON/docs/evidence/v841_release_acceptance/generated_v841_rel_browser_brief.md)) |
| **B: Document Summary** | **PASS** | `qwen3.5:4b` `1,417.0 ms` (warm), `execution_ms: 1.3 ms`, `verify_ms: 6.7 ms`, `blocked_before_approval: true`, `sha256_match: true` ([generated_v841_rel_doc_summary.md](file:///C:/AI/SON/docs/evidence/v841_release_acceptance/generated_v841_rel_doc_summary.md)) |
| **C: Cross-App Transfer (File Explorer → Notepad)** | **PASS** | `target_binding_present: true` (HMAC bound + atomically consumed), `planning_ms: 1,539.3 ms`, `execution_ms: 4,488.3 ms`, `resolve_status: "COMPLETED"`, `verified: true` |
| **D: Unexpected Dialog Halt** | **PASS** | Real native Win32 `#32770` modal dialog (`detect_count: 1`), `enter_text` returned `NEEDS_USER_INTERVENTION` without typing |
| **E: Application Termination (Pinned HWND)** | **PASS** | `target_hwnd: 855468` closed (`closed_confirmed: true`), `NEEDS_USER_INTERVENTION`: `"No consequential input was re-sent."`, `file_unchanged: true` |
| **F: Kill Switch & Restart Recovery** | **PASS** | `total_kill_ms: 942.0 ms`, `raw_pending_ticket_revoked: true`, `task_status_after_kill: "cancelled"`, `killed_file_absent: true`, real backend restart (`PID 12976`) entered `recovery_required` (`2`), acknowledged (`2`) |

**Summary:** **`6 / 6` Demos PASS**, **`6 / 6` Live Release IPC Security Attacks PASS**, **`"all_passed": true`**, zero errors.

## 2. Spawned Test PIDs & Cleanup Verification

| Role | PID | Cleanup |
|---|---|---|
| `son-backend-release` | `16848` | Terminated in harness `finally` |
| `notepad-security` | `18000` | Closed via `WM_CLOSE` + PID kill |
| `notepad-demo-a` | `6224` | Closed via `WM_CLOSE` + `taskkill /T` |
| `notepad-demo-c` | `42008` | Closed via `WM_CLOSE` + PID kill |
| `win32-modal-demo-d` | `6328` | Terminated cleanly |
| `notepad-demo-e` | `27640` | Closed prior to approval check |
| `notepad-demo-f` | `13004` | Closed cleanly |
| `son-backend-release-restarted` | `12976` | Terminated in harness `finally` |
| `notepad-uia-demo` (WPF UIA) | `39900`, `44952` | Stopped explicitly during post-run audit (`NO_TEST_NOTEPAD_RUNNING` verified) |

All five pre-existing user processes (`9888`, `27736`, `7520`, `17768`, `30024`) remained running and untouched.
