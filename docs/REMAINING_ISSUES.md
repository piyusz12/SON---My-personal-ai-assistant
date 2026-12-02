# SON V3 — Remaining Issues, Environment Constraints & Optional Provisioning

**Updated:** Final Production Readiness Phase (`rustification` branch)  
**Classification Impact:** All P0/P1 Rust backend, local `qwen3-vl:8b` vision, UWP window/UIA detection, HTTP/WS/Pipe token auth, memory persistence, and WPF crash-recovery issues have been **resolved and verified**. Remaining items below are strictly external model/credential provisioning or desktop session prerequisites.

---

## 1. Resolved During Final Production Readiness

| Previous ID | Resolution Verified |
|---|---|
| **ENV-01 (Ollama Vision 500)** | Root cause isolated via `Ollama\server.log`: `llama3.2-vision:latest` uses legacy `mllama` unsupported by Ollama `0.40.19` (`llama-server.exe`), while `qwen3-vl:8b` tried to allocate a 36 GB KV cache at its 262K default context window. Updated default `vision_model` to `qwen3-vl:8b`, capped vision `num_ctx = 2048` (`think: false`), added `OllamaClient::probe_vision_models` local auto-selection and `VisionManager::check_capability`. Verified live VQA (`3,624.74 ms`) and `vision_probe` (`model_loaded_and_verified=true`). |
| **GDI/WPF Silent Black Frame** | Added `ScreenInputController::check_capture_environment()`, RAII GDI handle guards, Win32 error propagation, and non-zero pixel validation in `crates/son-windows/src/input.rs`, plus `if (!BitBlt(...)) return null;` in `SON.Desktop/Services/ScreenCaptureService.cs`. |
| **UWP PID vs HWND Mismatch** | Upgraded `WindowManager` (`crates/son-windows/src/window.rs`) with `GetClassNameW`, `EnumChildWindows` inner `ApplicationFrameWindow` child PID resolution, `QueryFullProcessImageNameW` executable naming, and `UiaClient` (`ui_automation.rs`) `IUIAutomation::ElementFromHandle(hwnd)` root binding. |
| **Loopback HTTP/WS Auth** | Enforced `SON_IPC_TOKEN` verification (`subtle::ConstantTimeEq`) and 10 MB body/frame limits across `crates/son-ipc/src/{http_api.rs, websocket.rs, named_pipe.rs}` (`tests/ipc/ipc_transport_tests.rs`). |
| **WPF Legacy Strings & Crash Recovery** | Updated stale Python paths/labels in `CodeViewModel.cs`, `MainWindowViewModel.cs`, `MiniCompanionViewModel.cs`; fixed `[RelayCommand(AllowConcurrentExecutions = true)]` on Voice stop buttons; wired `ToggleCameraPrivacyCommand` in `VisionView.xaml`/`VisionViewModel.cs`; verified live WPF backend crash auto-recovery (`WPF_CRASH_RECOVERY=True`). |
| **Legacy Chroma Read-Only Search** | Added `VectorStore::search_chroma_documents_readonly` (`crates/son-memory/src/vector.rs`) wired into IPC `memory_search` (`LEGACY_HITS=3` verified). |
| **EOF Error in System.Speech** | Wrapped WAV EOF loop in `crates/son-voice/src/stt.rs` cleanly (`try { while ... } catch {}`). |

---

## 2. Remaining Environment-Dependent & Optional Items

| ID | Area | Status | Reason & Provisioning Path |
|---|---|---|---|
| **EXT-01** | **Hindi / Hinglish Offline STT** | **Environment-Unverified** | Native `whisper-cli.exe` integration, VAD segmentation (`segment_speech_pcm_i16`), `-oj` timestamps, Hinglish prompt tuning, and config fields (`voice.whisper_cli_path`, `voice.whisper_model_path`) are implemented and tested for missing-model honesty (`SttError::MissingMultilingualModel`). Host lacks `whisper-cli.exe` and GGML weights (HF cache holds CTranslate2 `Systran/faster-whisper-*`). See [VOICE_SETUP.md](file:///C:/AI/SON/docs/VOICE_SETUP.md). |
| **EXT-02** | **Hindi Offline TTS Voice** | **Environment-Unverified** | Only `en-US` Piper (`en_US-lessac-medium.onnx`) and Microsoft `en-US` SAPI voices (`David`, `Zira`) are installed. `LocalTtsEngine::synthesize_for_language` rejects `"hi-IN"` transparently via `TtsError::UnsupportedVoice`. See [VOICE_SETUP.md](file:///C:/AI/SON/docs/VOICE_SETUP.md). |
| **EXT-03** | **Live Background GDI Screen Capture** | **Session-Dependent** | In locked/blanked/non-interactive background desktop states, `BitBlt` returns `0x80070006` (`ERROR_INVALID_HANDLE`) and is safely rejected instead of returning blank pixels. Run SON in an active unlocked interactive Windows desktop session for live display grabs. |
| **EXT-04** | **E2B Cloud Sandbox Execution** | **Environment-Unverified (Live)** | Fail-closed policy and audit logging (`SANDBOX_EXECUTION_BLOCKED_OR_FAILED`) verified when `E2B_API_KEY` is absent; live cloud microVM execution requires provisioning `E2B_API_KEY`. See [SANDBOX_SETUP.md](file:///C:/AI/SON/docs/SANDBOX_SETUP.md). |
| **EXT-05** | **Third-Party Live MCP Servers** | **Environment-Unverified (Live)** | Deterministic `stdio` and Streamable HTTP lifecycle, schema validation, timeout, and secret-stripping fixtures pass (`mcp_e2e_tests.rs`); live invocation awaits external server configuration in `config/mcp_servers.json`. See [MCP_SETUP.md](file:///C:/AI/SON/docs/MCP_SETUP.md). |
| **EXT-06** | **Live Physical Webcam Video Frame** | **Environment-Unverified (Live Pixels)** | `HP True Vision FHD Camera` enumeration, default privacy lock (`Disabled`), explicit toggle IPC/UI, and fail-closed `camera_capture` rejection verified; live DirectShow pixel grab awaits interactive user consent toggle. |
