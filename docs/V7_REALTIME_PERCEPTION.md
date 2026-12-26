# SON V7.0 — Real-Time Perception & Adaptive Capture

**Date:** 2026-12-23  
**Modules:** `crates/son-windows/src/live_capture.rs`, `crates/son-vision/src/perception.rs`, `crates/son-vision/src/manager.rs`

## 1. Adaptive Capture Pipeline

1. **Privacy Gate First:** Every capture calls `check_live_capture_allowed(excluded_windows, active_window)`:
   - Verifies `ScreenInputController::check_capture_environment().interactive` (blocks lock screen, secure desktop, UAC, session mismatch).
   - Evaluates `is_protected_window` against `DEFAULT_PROTECTED_WINDOW_KEYWORDS` (`windows security`, `credential`, `keepass`, `1password`, `bitwarden`, `lastpass`, `dashlane`, `nordpass`, `proton pass`, `password manager`, `user account control`, `consent.exe`, `logonui`, `bitlocker`, `keychain`, `authy`, `yubico`) plus user-configured `excluded_windows`.
2. **In-Memory Capture & Resize:** Reuses `ScreenInputController` (`BitBlt` + `PrintWindow` fallback) and downscales proportionally via `image::imageops::FilterType::Triangle` when `width > max_width` (default `1280px`, JPEG quality `72`). Zero screenshots are written to disk.
3. **Frame Deduplication:** `FrameDeduplicator::evaluate` wraps `son_vision::compute_image_delta` (`as_chunks::<6>()` subsampled RGB delta) and compares `WindowSnapshotMeta` (`hwnd`, `process_name`, `title`, `class_name`, `bounds`). Classifies:
   - `Initial`, `DialogAppeared` (`#32770` or dialog/error/warning/confirm/save as/download title), `AppChanged`, `TitleChanged`, `WindowMoved`, `SignificantVisualChange` (`>= 12.0`), `ContentChanged` (`>= 2.0`), or `None`.
4. **Latest-Frame-Wins Buffering:** `LatestFrameSlot` holds at most **1** frame in memory. Publishing a new frame overwrites any unconsumed older frame and increments `frames_dropped_stale`, preventing stale screenshot queues from growing.
5. **Resource-Adaptive Cadence:** `LiveSessionManager::effective_capture_interval_ms` clamps base intervals (`250..=10,000 ms`) and throttles automatically for `low_resource_mode` (`>= 2,000 ms`) and `AdaptiveResourceGovernor::pressure_state`:
   - `Normal`: configured interval (default `1,000 ms` / `1.0 FPS`)
   - `Elevated`: `>= 1,500 ms`
   - `High`: `>= 3,000 ms`
   - `Critical`: `>= 5,000 ms`

## 2. Unified `DesktopObservation`

Each observation records `frame_seq`, `timestamp_epoch_ms`, `sources`, `window`, `change_kind`, `mean_abs_diff`, `meaningful_change`, `capture_ms`, `perception_ms`, and optional fenced payloads:
- **Window Metadata** (`WindowManager::get_active_window`)
- **UI Automation Tree** (`UiaClient::shared().inspect_window`, up to 40 elements, summarized top 18 named controls)
- **WinRT OCR** (`NativeOcr::extract_text_from_image_bytes`, invoked **only** when `meaningful_change == true`)
- **Browser CDP Summary** (active tab titles & URLs from `BrowserManager::list_sessions` / `list_tabs`)
- **Optional Vision Model (`qwen3-vl:8b`)** via `VisionManager::analyze_image_bytes` — **disabled by default** (`include_vision_model: false`) to protect the RTX 4060 `8 GB` VRAM budget under `OLLAMA_MAX_LOADED_MODELS=1`.

## 3. Untrusted Data Guarantee

All text extracted from UIA, OCR, browser tabs, and vision output passes through `LiveSafetySupervisor::fence_untrusted`:
1. `redact_secrets_str` strips credentials/keys/tokens.
2. `detect_prompt_injection` records injection indicators into `audit.log` and `LiveSessionSnapshot.injection_warnings`.
3. `wrap_untrusted_content` fences text inside passive untrusted delimiters before it can enter any LLM prompt.

## 4. Limitations (Verified Honestly)

- Current capture backend uses GDI `BitBlt` + `PrintWindow` fallback (not yet Windows Graphics Capture / `Direct3D11CaptureFramePool`). GDI captures at `~35 ms` median (`~27 FPS` ceiling), which is far faster than the adaptive `0.2–4 FPS` live observation cadence.
- Continuous live microphone streaming STT for Hindi/Hinglish depends on external `whisper-cli.exe` and GGML model provisioning; currently EN Windows `System.Speech` + Piper TTS are active locally.
