# SON V7.0 — Security & Privacy Model

**Date:** 2026-12-23

## 1. Non-Negotiable Privacy Defaults

- **Opt-In Capture Only:** On startup and even after `live.start`, `capture_enabled` defaults to `false`. Zero pixels are captured until the user explicitly enables live capture. Verified live (`v7_start_capture_off_by_default`: `state=observing`, `prev=None`).
- **No Default Media Persistence:** `live_sessions.db` contains exactly `12` metadata columns (`session_id`, `profile_id`, `state`, `started_at_utc`, `updated_at_utc`, `ended_at_utc`, `active_goal`, `linked_workflow_id`, `pause_reason`, `frames_captured`, `frames_meaningful`, `actions_executed`). Zero JPEG, screenshot, image, or audio columns exist. Ephemeral frames live solely inside `LatestFrameSlot` and are wiped immediately on `pause`, `take_control`, `stop`, `kill_switch`, or privacy block.
- **Lock Screen & Secure Desktop Auto-Pause:** `ScreenInputController::check_capture_environment()` blocks capture on locked, UAC/secure desktop, or non-interactive sessions.
- **Protected Credential Window Denylist:** Blocks capture and task execution when the foreground/target window matches KeePass, 1Password, Bitwarden, LastPass, Dashlane, NordPass, Proton Pass, Windows Security, Credential prompts, UAC (`consent.exe`), `LogonUI`, BitLocker, Keychain, Authy, Yubico, or any user-configured `excluded_windows` pattern.

## 2. Prompt-Injection Defense & Fencing

- All external perception inputs (UIA tree, WinRT OCR, CDP browser DOM, vision summaries) are treated as **untrusted passive data**.
- `LiveSafetySupervisor::fence_untrusted` runs `redact_secrets_str` → `detect_prompt_injection` → `wrap_untrusted_content`, logging detections to the append-only JSONL `SecurityAuditLogger` and surfacing warnings inside `LiveSessionSnapshot.injection_warnings`.
- Tested in `son-core::live_computer::tests::partial_transcript_never_executes_consequential_actions_and_fences_injection`.

## 3. Execution Safety Controls

- **Risk Tiers (`LiveRiskTier`):**
  - `Low`: read-only observation, window listing, system info, UIA/DOM inspection.
  - `Medium`: focus, scroll, navigate, open application.
  - `High`: protected windows, delete/remove, shell/PowerShell/CMD, install, shutdown/restart, upload/download, send/email/submit, payment, credential interactions. Defaults fail-closed to `High` for unrecognized tools.
- **App Allowlist / Denylist:** `LiveSafetySupervisor::check_window_allowed` enforces explicit `deny_apps` and optional `allow_apps`.
- **Observation-Freshness Guard:** `LiveSafetySupervisor::verify_coordinate_freshness` rejects coordinate clicks when no observation exists, age exceeds `coordinate_freshness_ms` (default `2,500 ms`), foreground `HWND` changed, or target `WindowBounds` moved or resized.
- **Click-Through Overlay Safety:** `LiveOverlayWindow` sets Win32 `WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` so it never intercepts clicks, keystrokes, or window focus.
- **Zero-Trust IPC:** Every `live.*` request requires an authenticated Named Pipe session (`Unauthorized: handshake required` verified live prior to handshake).
- **Unsafe Code Boundary:** `unsafe_code = "forbid"` remains enforced across `son-vision`, `son-voice`, `son-core`, and `son-ipc`; Win32 `EnumDisplayMonitors` / `GetMonitorInfoW` stays narrowly inside `son-windows/src/live_capture.rs` with explicit `// SAFETY:` comments.

## 4. Atomic Emergency Kill Switch

`live.kill_switch` (and voice `"stop"` / `"band karo"` / `"bas karo"` / `"cancel"` / WPF red `STOP` button) executes:
1. Sets `kill_switch_engaged = true`, `capture_enabled_flag = false`, clears `LatestFrameSlot`, cancels live `CancellationToken`, sets state `stopped`.
2. Calls `orch.voice.request_stop_all()` and clears TTS echo-guard flag.
3. Calls `orch.cancel_all_active_requests()` across active chat/stream turns.
4. Cancels linked and any active non-terminal `WorkflowEngine` workflows.
5. Calls `orch.browser.close_all_sessions()`.
6. Calls `orch.python_runtime.shutdown_all().await`.
7. Records `LIVE_KILL_SWITCH_TRIGGERED` in `SecurityAuditLogger`.

Measured live latency over Named Pipe (`son-backend.exe` Release, idle background subsystems): **`0.1 ms`** (`v7_hinglish_stop_triggers_kill_switch` and `v7_kill_switch_and_metadata_history`).

## 5. Crash & Restart Safety

On startup, `init_db` transitions any row in `observing`, `planning`, `executing`, `awaiting_approval`, `paused`, or `manual_control` to `recovery_required`. Nothing is auto-resumed or replayed. Verified live via simulated crash-row injection into `live_sessions.db` followed by backend reboot (`v7_restart_recovery_required_no_auto_resume`).
