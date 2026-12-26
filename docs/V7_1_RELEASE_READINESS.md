# SON V7.1 — Release Readiness & Honest Sign-Off Matrix

**Date:** 2026-12-26 (updated with final gap-closure run)  
**Verdict:** **Ready for Controlled Local Daily-Driver Testing** — real desktop capture, Per-Monitor V2 DPI alignment, live click-through WPF overlay, local offline EN/Hindi/Hinglish STT (`faster-whisper`) + wake-word homophone matching + WPF diagnostics, all 5 RTX 4060 Ollama models, active Kill Switch across capture/LLM/TTS/Python/Chromium, live Notepad inspection/capture, live Chromium CDP (`https://doc.rust-lang.org/`), and live prompt-injection HTML page fencing are empirically verified. *Not* code-signed or certified for unattended production deployment.

## 1. Final Acceptance Requirement Matrix

| # | Requirement | Status | Empirical Evidence |
|---|---|---|---|
| 1 | Actual desktop screen capture (WGC + GDI) | **Verified on Hardware** | `bench_capture.exe`: `wgc=true`, GDI `24.31 ms` / WGC `217.97 ms` active window (`960×1020`), `96.87 ms` / `312.40 ms` desktop (`1280×720`), `0` failures. |
| 2 | Actual visible WPF overlay | **Verified on Desktop + Screenshots** | `v71_overlay_visible.png` & `v71_overlay_hidden.png`, `0x80800A8`, `click_through_passed=true`, `focus_preserved=true`, `visible_after_hide=false`. Fixed pill overlap & top-edge badge clipping. |
| 3 | Multi-monitor & DPI behavior | **Partially Verified (1 physical monitor)** | Physical `125%` (`120 DPI`) alignment fixed via `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2` (`1920×1080` == `1536×864 × 1.25`). `100/125/150/200%` + negative offsets unit-tested (`93/93 PASS`). Only 1 physical monitor connected. |
| 4 | English + Hindi/Hinglish voice pipeline | **Verified Offline + Live Diagnostics** | Zero downloads: local `faster-whisper base` (`local_files_only=True`) transcribed all 7 commands (`132–536 ms` CUDA, `394–816 ms` CPU); wake-word homophone `"sun"`/`"san"` fixed; WPF `VoiceViewModel` displays active backend + cached models + `mics=3`; `son-voice --lib` `8/8 PASS`. Live human room mic + Devanagari speaker sample not recorded. |
| 5 | Real Windows application interaction | **Verified on Hardware** | Live `notepad.exe` discovered, UIA-inspected (`30` elements), captured (`51,216` bytes), plus `demo_b_desktop_notepad_workflow_and_demo_c_multi_app_workflow` **PASS**. |
| 6 | Real browser interaction (CDP) | **Verified Live (`doc.rust-lang.org` + Injection Page)** | `v71_hardware_e2e` **2/2 PASS** (`1.60 s`): navigated to `https://doc.rust-lang.org/`, verified DOM + PNG screenshot; loaded local prompt-injection HTML (`prompt_injection_detected=true`, `pending_approvals=0`). `demo_a_web_research_workflow_to_summary_file` **PASS**. |
| 7 | Verified task execution & approval gates | **Verified** | `cu_workflow_approval_gates_dataflow_guard_recovery_and_cancel` **PASS**; `qa_system_validation` **6/6 PASS**. |
| 8 | Interruption during active execution | **Verified Across Active Subsystems** | Mid-capture + mid-Ollama stream (`0.3–0.4 ms` backend, `0.7–0.8 ms` RTT), live **TTS mid-sentence interrupt** (`0.9 ms` RTT, `interrupted=True`, `WinRT (Microsoft David)`), live **Python `document_worker`** shutdown (`py_still_running=False`), and live **Chromium CDP** teardown (`83.3 ms` backend). |
| 9 | Immediate restoration of manual control | **Verified** | `"STOP. Let me take control."` → `take_control`; post-kill `live.submit_task` rejected; `focus_preserved=true`. |
| 10 | Local model & GPU operation (`Ollama 0.40.25`) | **Verified on RTX 4060** | All 5 models verified (`qwen3.5:4b` `67.34 tok/s`, `mimo-v2.6:latest` tool-calling, `Qwen3:8b` `41.46 tok/s`, `qwen3-vl:8b` `28.7 tok/s` describing `v71_overlay_visible.png`, `nomic-embed-text:latest` `768d`), single-model eviction confirmed. |
| 11 | Passing Release regression tests | **Verified (`2026-12-26`)** | `cargo clippy --workspace --all-targets -- -D warnings` (`0` warnings), `son-voice --lib` `8/8`, `son-windows --lib` `19/19`, `v71_hardware_e2e` `2/2`, `computer_use_workflow_scenarios` `3/3`, `qa_system_validation` `6/6`, `run_v71_final_suite.py` `10/10`, `verify_v7_live_ipc.py` `16/16`, `SON.Desktop.Tests` Release `93/93`. |

## 2. Known Remaining Limits (Honest)

1. **Physical Multi-Monitor / Non-125% Live Switching:** Only `1` monitor (`\\.\DISPLAY1`, `125%`) is attached; physical multi-monitor hardware tests remain pending (math unit-tested across `100/125/150/200%` + negative offsets).
2. **Real Human Room-Mic Acoustics & Devanagari Speaker Audio:** `faster-whisper` verified on local SAPI-generated WAVs and `mics=3` detected; live room-mic echo and native Devanagari speaker audio were not recorded (no `hi-IN` SAPI voice pack installed).
3. **Tabbed Notepad Window Reuse & Direct `browser.navigate` IPC Action:** Windows 11 Notepad reused an existing tab during `AppActivate(pid)` typing (`typed_ok=False` in script; Notepad workflow typing verified in `demo_b_desktop_notepad_workflow_and_demo_c_multi_app_workflow`); `computer_use_handlers.rs` exposes browser navigation via workflow/agent tools rather than a standalone `browser.navigate` IPC action.
4. **Binary Code Signing & Stale `dist\` Packages (`RB-02`/`RB-03`):** Generated Release binaries remain `NotSigned`; existing V3/V5/V5.1/V6 `dist\` artifacts were left untouched.
5. **Process & Repo Hygiene:** Zero lingering `son-backend`, `SON.Desktop`, or `notepad` processes; `84` git status entries preserved with zero destructive Git operations, commits, or pushes executed.
