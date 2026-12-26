# SON V7.0 — Live Computer Intelligence Architecture

**Date:** 2026-12-23  
**Branch:** `rustification`  
**Repository:** `C:\AI\SON`

## 1. Architectural Preservation

SON V7.0 evolves the existing **22-crate Rust workspace + .NET 8 WPF desktop + Named Pipe IPC** without introducing a second automation engine, changing desktop frameworks, or relaxing `unsafe_code = "forbid"` outside `son-windows`.

```text
                    SON.Desktop (.NET 8 WPF / MVVM)
                     ├── LiveComputerView / LiveComputerViewModel
                     └── LiveOverlayWindow (WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOACTIVATE)
                                      │
                4-byte BE length-prefixed Named Pipe (\\.\pipe\son_desktop_ipc)
                        Constant-time token auth + per-connection handshake
                                      │
                              son-backend.exe (Rust)
                                      │
                                  son-ipc
                        live_handlers.rs (live.*)
                                      │
                        ┌─────────────┴─────────────┐
                        │   SonOrchestrator         │
                        │   ├── live: LiveSessionManager (son-core/src/live_computer.rs)
                        │   ├── HostAgent / AgentEngine / PolicyEngine / ApprovalManager
                        │   ├── WorkflowEngine (son-workflow)
                        │   ├── BrowserManager (CDP, son-browser)
                        │   ├── PythonRuntimeManager (son-python-runtime)
                        │   └── VoiceManager (son-voice) / VisionManager (son-vision)
                        └─────────────┬─────────────┘
                                      │
              ┌───────────────────────┼───────────────────────┐
              ▼                       ▼                       ▼
         son-windows             son-vision              son-voice
       live_capture.rs          perception.rs           live_voice.rs
   (EnumDisplayMonitors,     (FrameDeduplicator,     (detect_voice_interruption,
    is_protected_window,      LatestFrameSlot,        EchoSuppressionGuard,
    check_live_capture_allowed, DesktopObservation,   LiveUtteranceTracker)
    resize_jpeg_if_needed)    ChangeKind)
```

## 2. Module Responsibilities

| Layer | File | Responsibility |
|---|---|---|
| Windows capture & privacy | `crates/son-windows/src/live_capture.rs` | Monitor enumeration (`EnumDisplayMonitors` + `SystemMonitor` fallback), `LiveCaptureTarget` dispatch (`PrimaryDesktop`, `VirtualDesktop`, `Monitor`, `ActiveWindow`, `Window`, `Region`), protected credential/UAC window denylist, interactive/unlocked desktop check, in-memory resolution-aware JPEG downscaling. |
| Perception & dedup | `crates/son-vision/src/perception.rs` | `FrameDeduplicator` wrapping `compute_image_delta`, dialog/app/title/bounds `ChangeKind` classifier, single-slot `LatestFrameSlot` (latest-frame-wins), unified timestamped `DesktopObservation`. |
| In-memory vision helper | `crates/son-vision/src/manager.rs` | `VisionManager::analyze_image_bytes` reuses already-captured JPEG bytes in memory with zero disk writes and zero duplicate capture. |
| Live voice safety | `crates/son-voice/src/live_voice.rs` | `detect_voice_interruption` (English, Hinglish, Hindi Devanagari with word-boundary filtering), `EchoSuppressionGuard` (TTS playback + 350 ms cooldown RMS boost), `LiveUtteranceTracker` (partial staging & final deduplication). |
| Session, safety & SQLite | `crates/son-core/src/live_computer.rs` | `LiveSessionManager` (`live_sessions.db`, metadata only — zero raw media), `LiveSafetySupervisor` (risk tiers, allow/deny lists, protected window guard, coordinate freshness guard, prompt-injection fencing), startup `RecoveryRequired` reconciliation, measured latency counters. |
| Orchestrator & bug fixes | `crates/son-core/src/orchestrator.rs` | Owns `pub live: Arc<LiveSessionManager>`, adds `cancel_all_active_requests()`, fixes `RB-01` (fast-path `record_conversation_exchange`) and `RB-04` (`ChatStreamWireEvent::Metadata` + fast-path `ToolCallStart`/`ToolResult`). |
| IPC transport | `crates/son-ipc/src/live_handlers.rs` | 16 `live.*` actions routed from `ProtocolDispatcher` (`dispatcher.rs`) including `trigger_atomic_kill_switch`, adaptive background capture loop using `spawn_blocking`, and Observe → Plan → Policy → Execute → Observe Again → Verify execution loop. |
| WPF workspace & overlay | `SON.Desktop/Models/LiveComputerModels.cs`, `ViewModels/LiveComputerViewModel.cs`, `Views/LiveComputerView.xaml(.cs)`, `Views/LiveOverlayWindow.xaml(.cs)` | Real IPC-backed controls (Start/Pause/Resume/Take Control/STOP Kill Switch/Acknowledge Recovery, capture/privacy toggles, monitor picker, ephemeral JPEG preview, latency strip, partial/final voice command routing, transparent click-through overlay). |

## 3. Baseline Integration Bugs Resolved

- **`RB-01` (Fixed & Verified):** Fast-path identity (`orchestrator.rs`) and deterministic tool fast-path now call `active_mem.record_conversation_exchange(cid, ...)` instead of `record_exchange(...)`. Verified live over Named Pipe: `conversation.messages` returns `4` persisted messages for identity + `"system info"` turns (previously `0`).
- **`RB-04` (Fixed & Verified):** `ChatStreamWireEvent::Metadata` is now emitted on identity fast-path, deterministic tool fast-path (alongside `ToolCallStart`/`ToolResult`/`TextDelta`), main LLM completion, and `synth_res` completion. Verified live over Named Pipe: `['phase', 'tool_call_start', 'tool_result', 'metadata', 'text_delta', 'completed']`.
