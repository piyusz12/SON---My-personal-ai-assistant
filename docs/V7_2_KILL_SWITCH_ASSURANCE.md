# SON V7.2 — Active Kill Switch Final Assurance Report

**Date:** 2026-12-26  
**Harness:** `run_v72_kill_switch_assurance.py` executed against Release `son-backend.exe` (`30CC86FC...6B510A`) over authenticated Named Pipe (`BypassSandbox: true`).  
**Clock:** `time.perf_counter_ns()` monotonic high-resolution timestamps recorded at client stop request and acknowledgment alongside backend `Instant::now()` measurement.

## 1. 24-Trial Monotonic Active Cancellation Results (`24/24 PASSED`)

| Subsystem Group | Trials | Pass | Backend Med | Client RTT Med | Client RTT p95 | Client RTT Max | Post-Kill Actions Allowed |
|---|---:|---:|---:|---:|---:|---:|---|
| Active `1 FPS` Capture + Live Ollama Stream | `8` | **8/8** | **`0.20 ms`** | `0.71 ms` | `0.81 ms` | `0.81 ms` | **0** (`live.submit_task` rejected) |
| Active Python Worker (`document_worker`) | `4` | **4/4** | **`17.50 ms`** | `18.01 ms` | `24.55 ms` | `24.55 ms` | **0** (`still_up=False` all 4/4) |
| Active Headless Chromium CDP Session | `4` | **4/4** | **`73.40 ms`** | `73.79 ms` | `90.73 ms` | `90.73 ms` | **0** (`closed=1` all 4/4) |
| Active WinRT TTS Speech Playback | `4` | **4/4** | **`0.30 ms`** | `0.94 ms` | `1.28 ms` | `1.28 ms` | **0** (`thread_alive=False` all 4/4) |
| Voice Interruption Phrases (`Stop`, `Band karo`, `Ruko`, `STOP. Let me take control.`) | `4` | **4/4** | **`0.05 ms`** | `2.70 ms` | `6.27 ms` | `6.27 ms` | **0** (exact state transitions verified) |

**Total:** **`24/24 PASSED`**.

## 2. Guarantees & Honest OS Boundaries

- **Verified:** Signaling cancellation, blocking queued/subsequent `live.submit_task` requests, stopping WinRT TTS playback (`~0.94 ms` RTT), killing `document_worker` subprocesses (`~18.01 ms` RTT), and closing headless Chromium CDP processes (`~73.79 ms` RTT, `90.73 ms` p95).
- **Honest OS Boundary:** We explicitly do **not** claim instantaneous `0 ms` external process termination — Chromium teardown takes `~73–91 ms` and Python child teardown takes `~18–25 ms` because the OS must reap child processes.
- **Not Independently Stress-Tested as Micro-Races:** Mid-mouse-drag coordinate interleaving (between `MOUSEEVENTF_MOVE` and `MOUSEEVENTF_LEFTDOWN`) was not physically injected on live cursor hardware during this 24-trial script; coordinate actions are protected upstream by `verify_coordinate_freshness` and `session_cancel.is_cancelled()`.
