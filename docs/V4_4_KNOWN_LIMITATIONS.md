# SON V4.4 — Known Limitations & Scope Boundaries

1. **Live Process Restart Required to Activate V4.4 Binaries:**
   During implementation and verification, the user's running [`son-backend.exe`](file:///C:/AI/SON/apps/son-backend/src/main.rs) (PID `62716`) and [`SON.Desktop.exe`](file:///C:/AI/SON/SON.Desktop) (PID `60864`) processes were intentionally preserved untouched without termination. All Release builds and tests compiled cleanly into isolated output directories (`%TEMP%\son-v44-target` and `%TEMP%\son-v44-dotnet`), so the running pre-V4.4 desktop instance retains prior idle behavior until restarted from rebuilt binaries.
2. **Continuous Multi-Minute Desktop Idle Re-Measurement Deferred Until Restart:**
   Pre-V4.4 idle CPU deltas (`+33.05 s` backend / `+24.22 s` desktop over `22.8` idle minutes) were captured on the live running session, while post-V4.4 verification proved `ticks=0` across the `5s` in-process `idle_5s_automation_loop` Release benchmark plus full unit/integration tests. End-to-end 10–30 minute live desktop re-profiling requires restarting `son-backend.exe` + `SON.Desktop.exe`.
3. **Active Process/Condition Routines Retain Short Polling Cadence:**
   [`AutomationEngine::compute_adaptive_idle_delay`](file:///C:/AI/SON/crates/son-automation/src/engine.rs#L2068-L2145) drops idle ticks to `0` (`5s–60s` sleep) when no process/condition/filesystem watchers need sub-second checks, but reverts to `750 ms` (`2000 ms` in `BatterySaver`) when `Process` or `Condition` triggers require polling.
4. **Heuristic VRAM Estimates When Model Size Metadata Is Absent:**
   [`ModelResourceManager`](file:///C:/AI/SON/crates/son-models/src/resource_manager.rs#L76-L88) falls back to conservative laptop estimates (`450 MB` embed, `2,600 MB` 3B, `5,200 MB` general 7B–8B, `5,800 MB` vision-language) when live Ollama quantization telemetry isn't loaded yet.
5. **Non-Interactive Session Capture Limitation:**
   GDI screen capture benchmark `screen_capture_primary_jpeg` skips cleanly inside non-interactive terminal sessions (`BitBlt failed in session 15: 0x80070006`) and must be validated inside an active unlocked Windows desktop session.
