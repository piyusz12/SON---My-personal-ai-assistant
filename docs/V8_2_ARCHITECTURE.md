# SON V8.2 — Project Skydive Architecture

## 1. Design Principle
Project Skydive **extends** SON's existing V7 `LiveSessionManager`, V7 `WorkflowEngine`, V8 coworker supervision, V8.1 self-correction/idempotency, and `HostAgent` — zero competing agent engine, zero desktop framework migration, zero silent cloud fallback.

## 2. Unified Multimodal Pipeline
```text
ScreenCapture (WGC preferred, GDI fallback, <=1280px, 0.5-2 FPS, default 1 FPS)
       |
FrameDeduplicator + LatestFrameSlot (bounded: drops stale frames)
       |
VisualContext Ring (max 8 observations) + VisualChangeSummary
       \
        +---> MultimodalContext ---> Event-Driven VLM Gate ---> InferenceScheduler (1 heavy model)
       /        (bounded: 12 transcripts,     |                     |   qwen3-vl:8b  (vision)
Microphone      8 observations,               v                     |   qwen3.5:4b   (fast voice/chat)
(cpal WASAPI)   recent chat, active task,  Wrap Untrusted           |   Qwen3:8b     (planning)
       |        autonomy, approvals)       (audit + fencing)        |   nomic-embed  (blocked from evicting)
EnergyVad + EchoSuppressionGuard              |                     v
       |                               AgentCoordinator --------> Response Text + Optional WinRT TTS
Overlapping Chunk Buffer                      |
(750 ms chunks, bounded max 8)        AuthorizedComputerUse (PolicyEngine + Approvals + Kill Switch)
       |
faster-whisper (local_files_only, bounded timeout)
```

## 3. Core V8.2 Module (`crates/son-core/src/multimodal_v82.rs`)
- **`MultimodalActivityState`**: `Idle`, `Listening`, `Observing`, `Understanding`, `Planning`, `Executing`, `Speaking`, `WaitingForApproval`, `Interrupted`.
- **`InferenceWorkload`**: `LightVoiceChat` (`qwen3.5:4b`), `ReasoningPlan` (`Qwen3:8b`), `VisualUnderstanding` (`qwen3-vl:8b`), `Coding` (`mimo-v2.6:latest`), `Embedding` (`nomic-embed-text:latest`).
- **`InferenceScheduler`**: enforces single-heavy-model VRAM residency (`OLLAMA_MAX_LOADED_MODELS=1`), refuses embedding-induced eviction of resident heavy models, tracks active model, swap count, queue depth, last inference latency, and GPU VRAM/temp telemetry.
- **`should_trigger_vision_analysis`**: skips `qwen3-vl:8b` on unchanged static frames and non-visual questions; triggers only on `Initial`, `AppChanged`, `DialogAppeared`, `SignificantVisualChange`, OCR/title error detection, or explicit visual user questions.
- **`MultimodalContext`**: bounded thread-safe rings (`MAX_VISUAL_OBSERVATIONS = 8`, `MAX_TRANSCRIPTS = 12`, `MAX_RESPONSES = 12`, `MAX_AUDIO_CHUNKS = 8`) with explicit stale-drop accounting.
- **`summarize_visual_change`**: deterministic diff explaining what changed across windows/titles/apps (Scenario D).

## 4. IPC Contract Extensions (`crates/son-ipc/src/live_handlers.rs`)
All existing `live.*` actions remain 100% backward compatible. Four additive endpoints complete Project Skydive:
- `live.multimodal_status`: returns bounded transcript/observation/response feeds, `activity_state`, `mic_muted`, `InferenceScheduler` snapshot, queue depth/drops, and real GPU VRAM/util/temp.
- `live.multimodal_ask`: checks EN/HI/Hinglish interruptions first, fuses fenced visual + audio + window + OCR + project context, runs event-driven `qwen3-vl:8b` sequentially when warranted, then answers with `qwen3.5:4b` (lightweight) or `Qwen3:8b` (planning), explicitly separating **Observed Facts** from **Assumptions**, with optional interruptible WinRT TTS.
- `live.set_mic_muted`: immediately mutes/unmutes microphone capture while keeping session state.
- `live.stop_generation`: cancels active inference & TTS (`cancel_all_active_requests` + `voice.request_stop_all`) without destroying session state.

## 5. Honesty & Safety Guarantees
- Continuous microphone transcription uses **short overlapping chunks via local `faster-whisper`** (`local_files_only=True`, bounded timeout) — honestly documented as chunked near-real-time STT, not native streaming Whisper token decoding.
- All screen/OCR/UIA/browser text enters prompts solely through `son_security::wrap_untrusted_content(..., Some(&orch.audit))`.
- All computer actions route through `HostAgent` → `PolicyEngine` → `ApprovalManager` / `LiveSafetySupervisor`.
- Restart marks active sessions `RecoveryRequired` and never auto-resumes side effects.
