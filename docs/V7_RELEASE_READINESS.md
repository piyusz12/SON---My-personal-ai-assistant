# SON V7.0 — Release Readiness & Honest Capability Matrix

**Date:** 2026-12-23  
**Verdict:** **Engineering Prototype / Controlled Local Dogfood Ready** — *NOT* code-signed or certified for unattended production deployment or commercial frontier parity.

## 1. Capability Status Matrix

| Capability | Status | Evidence / Notes |
|---|---|---|
| Live session state machine + metadata-only SQLite (`live_sessions.db`) | **Implemented & Tested** | `son-core`, `son-ipc`, `16/16` live Named Pipe checks |
| Crash/restart `recovery_required` (no auto-resume) | **Implemented & Tested** | Simulated crash row verified across backend reboot |
| Opt-in screen capture (`BitBlt` + `PrintWindow`), monitor enum, resize | **Implemented & Unit-Tested** | `son-windows::live_capture` (19/19 lib tests + live `\\.\DISPLAY1`) |
| Adaptive frame dedup & latest-frame-wins single slot | **Implemented & Unit-Tested** | `son-vision::perception` (4/4 lib tests) |
| Unified `DesktopObservation` (window + UIA + OCR + CDP + optional VLM) | **Implemented & Wired** | `observe_desktop_sync` + `VisionManager::analyze_image_bytes` |
| EN + Hindi/Hinglish voice interruption classifier & echo suppression | **Implemented & Tested** | `son-voice::live_voice` (8/8 lib tests) + live `ruko`/`band karo` IPC checks |
| Partial-transcript read-only staging & duplicate suppression | **Implemented & Tested** | Rust lib tests + live IPC + WPF `LiveComputerViewModel` test |
| `LiveSafetySupervisor` (protected windows, allow/deny lists, risk tiers, stale-coord guard, injection fencing) | **Implemented & Unit-Tested** | `son-core::live_computer` (19/19 lib tests) |
| Atomic Emergency Kill Switch (`live.kill_switch` / `STOP` / voice) | **Implemented & Tested** | `0.1 ms` measured live halt (idle subsystems) |
| WPF `LiveComputerView`, `LiveComputerViewModel`, sidebar + Command Palette | **Implemented & Unit-Tested** | Release build `0` warnings, `89/89` tests passing |
| Transparent click-through `LiveOverlayWindow` (`WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`) | **Implemented & Compiled** | Multi-monitor/DPI P/Invoke implemented; **visual desktop verification pending** |
| `RB-01` (fast-path `conversation.messages` persistence) | **Fixed & Live-Verified** | `msg_count=4` over live Release Named Pipe |
| `RB-04` (stream `metadata` + fast-path `tool_call_start`/`tool_result`) | **Fixed & Live-Verified** | Full event sequence emitted live over Release Named Pipe |
| Windows Graphics Capture (`Direct3D11CaptureFramePool`) | **Not Implemented** | Current capture uses GDI `BitBlt` + `PrintWindow` fallback |
| Live continuous streaming microphone STT (Hindi/Hinglish) | **Blocked by Provisioning** | `whisper-cli.exe` / GGML Hindi model not installed on host |
| Binary code signing & updated installer/SBOM | **Not Done (Pre-existing `RB-02`/`RB-03`)** | Release binaries are `NotSigned`; existing `dist\` artifacts intentionally preserved untouched |

## 2. Preserved Repository & Release Safety

- No destructive Git commands (`reset`, `clean`, `stash`) executed; no commits or pushes made.
- Existing V3 / V5 / V5.1 / V6 `dist\` release artifacts were **not** overwritten.
- Zero `son-backend.exe` or `SON.Desktop.exe` processes left running from testing.
