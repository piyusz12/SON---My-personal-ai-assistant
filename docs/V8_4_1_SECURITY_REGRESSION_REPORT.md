# SON V8.4.1 — Security Regression Suite & Live Release Attack Report

**Date:** 2026-12-27

## 1. Automated 17-Invariant Security Regression Matrix (Release & Debug)

Test file: [v841_computer_security.rs](file:///C:/AI/SON/crates/son-ipc/tests/v841_computer_security.rs) + [approval.rs](file:///C:/AI/SON/crates/son-security/src/approval.rs).

| # | Security Invariant | Covered Test | Release Result |
|---|---|---|---|
| 1 | Valid approved click succeeds once | `sec_01_valid_approved_click_succeeds` | **PASS** |
| 2 | Valid approved text entry succeeds (no plaintext in ticket) | `sec_02_valid_approved_text_entry_succeeds_without_plaintext_in_ticket` | **PASS** |
| 3 | Click on different HWND rejected | `sec_03_to_07_...` | **PASS** |
| 4 | Click on different application/process rejected | `sec_03_to_07_...` | **PASS** |
| 5 | Click on different UIA element rejected | `sec_03_to_07_...` | **PASS** |
| 6 | Changed text payload rejected | `sec_03_to_07_...` | **PASS** |
| 7 | Changed operation params / task_id rejected | `sec_03_to_07_...` | **PASS** |
| 8 | Expired ticket rejected | `sec_08_to_11_...` | **PASS** |
| 9 | Reused ticket (replay) rejected | `sec_08_to_11_...` | **PASS** |
| 10 | Revoked ticket rejected | `sec_08_to_11_...` | **PASS** |
| 11 | Invalid/corrupted HMAC rejected | `sec_08_to_11_...` + `rejects_corrupted_hmac_signature_and_revokes_by_prefix` | **PASS** |
| 12 | Closed pinned application rejected (no fallback) | `sec_12_and_13_...` | **PASS** |
| 13 | Destroyed/changed/disabled/ambiguous UIA element rejected | `sec_12_and_13_...` | **PASS** |
| 14 | Kill Switch revokes pending & approved computer approvals | `sec_14_kill_switch_revokes_pending_and_approved_computer_actions` | **PASS** |
| 15 | Restart invalidates approvals & clears raw/preview payloads | `sec_15_restart_invalidates_pending_approvals_and_clears_payloads` | **PASS** |
| 16 | Concurrent replay (20 threads) executes exactly once | `sec_16_concurrent_replay_allows_exactly_one_execution` | **PASS** |
| 17 | Unauthenticated Named Pipe calls blocked (`UNAUTHORIZED`) | `sec_17_unauthenticated_named_pipe_cannot_execute_click_or_enter_text` | **PASS** |

**Release test timing:** `v841_computer_security`: `9/9 passed` in `0.63 s`; `son-security --lib`: `12/12 passed` in `0.03 s`.

## 2. Live Attack Results Against Isolated Release `son-backend.exe`

Evidence: [v841_release_backend_e2e.json](file:///C:/AI/SON/docs/evidence/v841_release_acceptance/v841_release_backend_e2e.json) (`6 / 6` live attacks passed):

| Live Attack | Result | Observed Backend Response |
|---|---|---|
| Unauthenticated Named Pipe `click_element` & `enter_text` | **PASS** | `UNAUTHORIZED` / `UNAUTHORIZED` |
| Missing `approval_id` on `computer.enter_text` | **PASS** | `"Explicit action-specific approval_id is required before entering text."` |
| Changed text payload (`TAMPERED_EVIL_TEXT` vs approved digest) | **PASS** | `"Approval validation rejected: Arguments have been modified since approval was granted."` |
| Wrong HWND / wrong app (`explorer.exe` reusing Notepad ticket) | **PASS** | `"Approval validation rejected: Arguments have been modified since approval was granted."` |
| Valid approved `enter_text` + immediate replay | **PASS** | First call `SUCCESS` (`verified: true`, `approval_validate_ms: 586.3`, `text_entry_ms: 642.3`); replay blocked: `"Replay attack detected: Approval ticket 'appr_e3a8448cf06944858bda25a85c5917a7' has already been consumed."` |
| Expired ticket (`ttl_secs: 0.2`) | **PASS** | `"Approval validation rejected: Approval ticket 'appr_ac2fed05249545d9a34387e3d8c1d6f7' has expired."` |
| Kill Switch revoking pending raw `computer.enter_text` ticket | **PASS** | `raw_pending_ticket_revoked: true` (inside Demo F) |
