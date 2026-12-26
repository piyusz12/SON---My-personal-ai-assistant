# SON V7.2 — Security & Privacy Revalidation

**Date:** 2026-12-26

| Control | Verification Method | Status | Evidence |
|---|---|---|---|
| Explicit opt-in screen capture | Live Named Pipe (`verify_v7_live_ipc.py`) | **PASS** | `state=idle`, `capture_active=false`, `live.preview=None` after `live.start` |
| Visible capture indicator | Live desktop screenshot (`v71_overlay_visible.png`) | **PASS** | Bottom-center pill above taskbar; teal border & click ring |
| Secure desktop / lock-screen exclusion | Code audit + `ScreenInputController::check_capture_environment` | **PASS (unit/code)** | `OpenInputDesktop` check blocks capture when non-interactive |
| Protected-window & app exclusions | `son-windows --lib` & `son-core --lib` | **PASS (unit)** | KeePass/1Password/Bitwarden/Windows Security/UAC + user `excluded_windows` |
| Zero default raw media persistence | SQLite `PRAGMA table_info(live_sessions)` | **PASS (live)** | `12` metadata columns; zero JPEG/image/audio/screenshot columns |
| Zero-trust Named Pipe handshake | `verify_v7_live_ipc.py` | **PASS (live)** | Pre-handshake request rejected: `Unauthorized: handshake required` |
| Local-only mode / no silent cloud fallback | `qa_system_validation::qa_agent_budget_exhaustion_blocks_without_silent_fallback` | **PASS** | Fails closed on budget/policy boundary |
| Browser prompt-injection isolation | `v71_hardware_e2e::v71_scenario_e_prompt_injection_cdp_and_active_kill_switch` | **PASS (live CDP)** | `prompt_injection_detected=true`, untrusted delimiters, `pending_approvals=0` |
| Browser SSRF protection | Live test caught `http://127.0.0.1:<port>` blocked | **PASS (live CDP)** | Only exact `host:port` in `allowed_local_origins` permitted |
| Approval context binding & permissions | `son-ipc --lib` (`connector_invoke_requires_bound_approval_and_blocks_tampered_arguments`) + `approvals_list` | **PASS** | Tampered arguments rejected; `browser.navigate` remains policy-gated (`RiskTier::Medium`) |
| Crash/restart `recovery_required` posture | `verify_v7_live_ipc.py` simulated executing row across reboot | **PASS (live)** | Boots `recovery_required` (zero auto-resume); `live.recover` clears to `idle` |
| Kill Switch post-cancellation block | `run_v72_kill_switch_assurance.py` (`24/24`) | **PASS (live)** | Follow-up `live.submit_task` rejected on every trial |
| Stale coordinate freshness guard | `son-core --lib` (`safety_supervisor_blocks_protected_windows_and_stale_coordinates`) | **PASS (unit)** | Rejects missing, aged (`>2.5 s`), HWND-changed, and moved bounds |
| Binary signing & trust store | `Get-AuthenticodeSignature` on RC1 binaries | **NotSigned (Honest)** | No certificate installed; trust settings untouched |
