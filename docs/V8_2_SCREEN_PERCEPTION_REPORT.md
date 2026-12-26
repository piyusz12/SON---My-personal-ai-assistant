# SON V8.2 — Screen Perception Report

**Milestone:** Project Skydive (Real-Time Multimodal Intelligence Prototype)  
**Date:** 2026-12-26  
**Baseline:** `C:\AI\SON` (branch `rustification`, HEAD `0f191f7`)

## 1. Architecture Reused (No Duplicate Capture Engine)
- **Preferred Capture:** Windows Graphics Capture (`wgc_capture.rs`, Direct3D 11 staging texture + RAII cleanup).
- **Fallback Capture:** GDI `BitBlt` / `PrintWindow` (`live_capture.rs`) with Per-Monitor V2 DPI scaling and protected-window denylist.
- **Deduplication & Bounded Slots:** `FrameDeduplicator` and `LatestFrameSlot` (`son-vision/src/perception.rs`) dropping stale frames rather than queuing unbounded images.
- **OCR / UIA:** WinRT native OCR (SHA-256 LRU cache) and Windows UI Automation metadata.

## 2. Project Skydive Envelope & Clamping
Implemented in `crates/son-core/src/multimodal_v82.rs` and enforced inside `LiveSessionManager::update_settings`:
- **Sampling Interval:** Clamped strictly to `500–2000 ms` (`0.5–2.0 FPS`), default `1000 ms` (`1.0 FPS`).
- **Model Input Long Edge:** Clamped to `320–1280 px` (default `1280 px`; `0` normalizes to `1280 px`).
- **Bounded Observation Ring:** `MAX_VISUAL_OBSERVATIONS = 8` metadata-only notes (no raw JPEG persistence to SQLite or disk).
- **Frame Access:** Added `LiveSessionManager::latest_frame_jpeg()` returning only the single latest ephemeral JPEG for event-driven vision analysis.

## 3. Event-Driven Vision Gate (`should_trigger_vision_analysis`)
Prevents flooding `qwen3-vl:8b` with static frames:
- **Triggers on:**
  - `ChangeKind::Initial`, `ChangeKind::AppChanged`, or `ChangeKind::DialogAppeared` (fixed during V8.2 testing so switching apps always refreshes stale summaries from the prior window!).
  - Visual questions (`screen`, `visible`, `dialog`, `error`, `kya dikh`, `screen pe`, etc.) when unseen or changed.
  - Error cues in window title / OCR on changed frames (`error`, `exception`, `failed`, `fatal`, `crash`, `panic`, `access denied`).
  - Explicit `force_vision: true`.
- **Skips on:** Unchanged static frames with non-visual questions (verified in unit tests and Scenario H: `vision_skipped_unchanged` incremented `1 -> 2 -> 3` across 3 consecutive turns!).

## 4. Measured Live-Hardware Results
- **Monitor Enumeration (WPF UI):** `\\.\DISPLAY1 (1920x1080) · Primary`
- **Scenario A:** Captured frame `#2`, triggered `qwen3-vl:8b` (`visual_question_on_changed_or_unseen_screen`), accurately identified `Antigravity IDE.exe` and `computer_use_tools.rs`.
- **Scenario D:** Detected `dialog_appeared` / app transition (`SON.Desktop.exe` -> `opera.exe` — `'Local JARVIS Setup Guide (1) - Opera'`), produced deterministic `change_summary`, and did not hallucinate off-screen content.
- **Scenario H:** `dropped_visual_frames = 38` under bounded `LatestFrameSlot` while running sequential multi-model inference (expected stale-drop behavior keeping memory flat).
- **Verification:** `v82_multimodal_skydive` tests `vision_gate_skips_unchanged_static_screens_and_triggers_on_meaningful_events`, `bounded_rings_and_change_summarizer_enforce_memory_limits`, and `skydive_clamps_fps_and_resolution_and_builds_fenced_prompt` all passed.

## 5. Known Limitations
- Multi-monitor hot-plug and 100%/125%/150%/200% live scaling matrices were not re-swept in V8.2 (single primary `1920x1080` monitor present).
- Continuous background VLM polling at 1 FPS is intentionally disabled due to `OLLAMA_MAX_LOADED_MODELS=1` swap latency on 8 GB VRAM.
