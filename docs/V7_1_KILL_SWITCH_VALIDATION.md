# SON V7.1 — Active Kill Switch & Interruption Validation

**Date:** 2026-12-23  
**Script:** `run_v71_e2e_and_kill_switch.py` & `verify_v7_live_ipc.py` executed against Release `son-backend.exe` (`36,583,424` bytes) over authenticated Named Pipe (`BypassSandbox: true`).

## 1. Active Workload Cancellation Trials (Real Running Subsystems)

Unlike V7.0 (idle subsystems only), V7.1 engaged the Kill Switch from a **second independent authenticated Named Pipe connection** while active background workloads were running:

| Trial | Active Subsystems at Kill Moment | Backend Halt Time | Client Pipe RTT | Cancelled Turns | Browsers Closed | Post-Kill State Verified |
|---|---|---:|---:|---:|---:|---|
| `active_kill_trial_1` | `1 FPS` adaptive capture + live Ollama stream | **`0.2 ms`** | `0.6 ms` | `1` | `0` | `stopped`, `capture_active=false`, follow-up task rejected |
| `active_kill_trial_2` | `1 FPS` adaptive capture + live Ollama stream | **`0.2 ms`** | `0.5 ms` | `2` | `0` | `stopped`, `capture_active=false`, follow-up task rejected |
| `active_kill_trial_3` | `1 FPS` adaptive capture + live Ollama stream | **`0.3 ms`** | `0.8 ms` | `3` | `0` | `stopped`, `capture_active=false`, follow-up task rejected |
| `active_kill_workflow_python_browser` (`2026-12-26`) | Live Python `document_worker` + live Chromium CDP session | **`83.3 ms`** | `83.8 ms` | `0` | **`1`** | `py_started=True`, **`py_still_running=False`**, Chromium terminated |
| `active_kill_tts_playback` (`2026-12-26`) | Live `WinRT (Microsoft David)` TTS speech playback mid-sentence | — | **`0.9 ms`** | `0` | `0` | **`interrupted=True`**, `thread_alive=False` |
| `active_kill_capture_and_llm_1` (`2026-12-26`) | `1 FPS` adaptive capture + live Ollama stream | **`0.3 ms`** | `0.8 ms` | `1` | `0` | `stopped`, `capture_active=false` |
| `active_kill_capture_and_llm_2` (`2026-12-26`) | `1 FPS` adaptive capture + live Ollama stream | **`0.4 ms`** | `0.8 ms` | `2` | `0` | `stopped`, `capture_active=false` |
| `active_kill_capture_and_llm_3` (`2026-12-26`) | `1 FPS` adaptive capture + live Ollama stream | **`0.3 ms`** | `0.7 ms` | `3` | `0` | `stopped`, `capture_active=false` |
| `active_kill_browser_and_workflow` | Live headless Chromium CDP session + created workflow | **`74.6 ms`** | `75.2 ms` | `0` | **`1`** | `stopped`, Chromium session terminated cleanly |
| `v7_hinglish_stop_triggers_kill_switch` | `"band karo"` voice command route (idle) | **`0.2 ms`** | — | `0` | `0` | `INTERRUPTED`, `kill_switch_engaged=true` |
| `scenario_d_stop_take_control_phrase` | `"STOP. Let me take control."` voice command | `INTERRUPTED` | — | — | — | `cmd=take_control`, automation paused |

*Note on `active_kill_browser_and_workflow`: `wf_cancelled=0` because the created workflow had `plan=false, run=false` (already non-active initial state); active workflow cancellation/approval/recovery is verified separately in `computer_use_workflow_scenarios` (`3/3 PASS`).*

## 2. Verified Post-Kill Safety Invariants

1. **Immediate cancellation flag & token signaling:** `0.2–0.3 ms` measured backend signaling latency during active capture + LLM streaming.
2. **Queued/subsequent execution blocked:** `live.submit_task` returns an explicit error immediately after Kill Switch until a new explicit `live.start` session begins.
3. **Browser teardown measured honestly:** Closing a live Chromium CDP child process takes **`~74.6 ms`** (`83.1 ms` in first run) — we explicitly do **not** claim sub-millisecond total teardown when external browser processes must exit.
4. **Recoverable metadata preserved:** Session rows and audit event `LIVE_KILL_SWITCH_TRIGGERED` persist in `live_sessions.db` / `audit.log` with zero raw screenshots retained.

## 3. Not Isolated Individually in Live Hardware Run

- Mid-keystroke `SendInput` typing cancellation and mid-playback physical speaker Piper TTS barge-in were not triggered concurrently on physical I/O hardware in this script (cooperative `voice.request_stop_all()` and `barge_in` flag are unit-tested in `son-voice --lib` **8/8 PASS**).
- Active mid-inference Python worker subprocess kill (`python_runtime.shutdown_all().await`) was exercised in `kill_switch` without a live running Python operation in-flight (`python_worker_e2e_executes_real_document_worker_and_enforces_sandbox` passes in `son-ipc --lib`).
