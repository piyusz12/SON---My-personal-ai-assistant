# SON V8.2 — Project Skydive Baseline Audit

## 1. Repository & Git Baseline
- **Root:** `C:\AI\SON`
- **Branch / HEAD:** `rustification` @ `0f191f7`
- **Untracked local directories (preserved untouched):** `memory/`, `rc-staging/`, `docs/evidence/`
- **Prior build artifacts preserved:** `dist\`, `rc-staging\SON-V7.2-RC1\`, `rc-staging\SON-V7.2-RC2\`, `%LOCALAPPDATA%\SON`.

## 2. Target Hardware & Actual Live Measurements
- **GPU:** `NVIDIA GeForce RTX 4060 Laptop GPU` — `8,188 MiB` VRAM total, idle `1,158 MiB` used, `23%` util, `43.23°C`, `3.45 W`, `210 MHz` core.
- **CPU / OS / RAM target:** AMD Ryzen 7 7840HS (`8C/16T`), Windows 11, 16 GB system RAM (note: `Get-CimInstance` remains denied inside the sandbox; no RAM figures fabricated).
- **Audio / SoundDevice CIM:** Denied inside sandbox; runtime microphone discovery continues via `cpal`/WASAPI in `son-voice`.

## 3. Actual Ollama Model Inventory (Discrepancy Noted!)
Queried live from `http://localhost:11434` (`ollama list`, `ollama ps`):
| Prompt Assumed | Actually Installed? | Actual Tag & Size | Role in V8.2 |
|---|---|---|---|
| `Qwen3:8b` | YES | `Qwen3:8b` (`5.2 GB`) | Reasoning & workflow planning |
| `qwen3-vl:8b` | YES | `qwen3-vl:8b` (`6.1 GB`) | Visual understanding |
| `nomic-embed-text:latest` | YES | `nomic-embed-text:latest` (`274 MB`) | Embeddings (never evicts heavy model) |
| `qwen2.5-coder:7b` | **NO** | Replaced earlier by `mimo-v2.6:latest` (`6.6 GB`) | Coding (not used for Skydive loop) |
| `llama3.2:latest` | **NO** | Replaced earlier by `qwen3.5:4b` (`3.3 GB`) | Lightweight fast voice/chat |

**Policy:** Zero model downloads, zero deletions, zero silent cloud fallback, and `OLLAMA_MAX_LOADED_MODELS=1` respected strictly.

## 4. Existing Reusable Subsystems (Verified on Disk)
1. **Screen capture:** [wgc_capture.rs](file:///C:/AI/SON/crates/son-windows/src/wgc_capture.rs) (Windows Graphics Capture + D3D11 staging + RAII cleanup) and [live_capture.rs](file:///C:/AI/SON/crates/son-windows/src/live_capture.rs) (GDI fallback, Per-Monitor V2 DPI, protected window denylist).
2. **Perception / dedup:** [perception.rs](file:///C:/AI/SON/crates/son-vision/src/perception.rs) (`FrameDeduplicator`, `LatestFrameSlot`, `ChangeKind`, `DesktopObservation`).
3. **Vision & OCR:** [manager.rs](file:///C:/AI/SON/crates/son-vision/src/manager.rs) (`VisionManager::analyze_image_bytes` using `qwen3-vl:8b`, SHA-256 LRU-cached WinRT OCR wrapped in `wrap_untrusted_content`).
4. **Voice:** [audio.rs](file:///C:/AI/SON/crates/son-voice/src/audio.rs) (`cpal` WASAPI capture & cached device list), [vad.rs](file:///C:/AI/SON/crates/son-voice/src/vad.rs) (`EnergyVad`), [live_voice.rs](file:///C:/AI/SON/crates/son-voice/src/live_voice.rs) (EN/HI/Hinglish interruption detection, `EchoSuppressionGuard`, `LiveUtteranceTracker`), [stt.rs](file:///C:/AI/SON/crates/son-voice/src/stt.rs) (bounded-timeout `faster-whisper` in system Python).
   - **Verified `faster-whisper` status:** `faster_whisper` is installed in **system Python** (`sys_fw: True`), NOT inside `python\.venv` (`fw: False`). Cached Hugging Face models: `base`, `medium.en`, `large-v2`, `large-v3`.
5. **Session & Kill Switch:** [live_computer.rs](file:///C:/AI/SON/crates/son-core/src/live_computer.rs) (`LiveSessionManager`, metadata-only `live_sessions.db`, restart-to-`RecoveryRequired`), [live_handlers.rs](file:///C:/AI/SON/crates/son-ipc/src/live_handlers.rs) (`trigger_atomic_kill_switch`, prompt-injection fenced `execute_live_task`).
6. **Workflow & V8.1 safety:** `son-workflow` (`WorkflowEngine`, `PlanValidator`, `discover_relevant_tools`, single-pass repair), `son-core::repair_v81`, `idempotency_ledger`, `son-windows` Opera/Notepad automation.
7. **WPF:** `LiveComputerView.xaml`, `LiveComputerViewModel.cs`, `LiveOverlayWindow.xaml.cs` (per-monitor DPI + click-through `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`).

## 5. V8.2 Gaps to Close
1. No unified `MultimodalContext` + bounded observation/transcript ring buffers + `VisualChangeSummary`.
2. No resource-aware `InferenceScheduler` tracking active resident model, swap count, queue depth, and VRAM/temp while switching sequentially between `qwen3-vl:8b`, `qwen3.5:4b`, and `Qwen3:8b` without letting embeddings evict active models.
3. No event-driven VLM gate (`should_trigger_vision_analysis`) deciding when `qwen3-vl:8b` is actually required vs. answering from cached metadata/OCR/observation.
4. No `live.multimodal_ask`, `live.multimodal_status`, `live.set_mic_muted`, or `live.stop_generation` IPC endpoints.
5. No overlapping-chunk audio recorder helper honestly exposing continuous microphone VAD chunking + mute control (vs. single-shot batch push-to-talk).
6. WPF `LiveComputerView` lacks the unified **Live Session** branding, explicit mic mute + mic/screen indicators, granular activity status (`Listening`/`Observing`/`Understanding`/`Planning`/`Executing`/`Speaking`/`Waiting for Approval`/`Interrupted`), active model/inference/VRAM/swap readout, Stop Generation button, End Session button, Live Transcription feed, Visual Observation feed, and Multimodal Ask action.
