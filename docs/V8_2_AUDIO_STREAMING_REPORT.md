# SON V8.2 — Audio Streaming & Voice Pipeline Report

**Milestone:** Project Skydive (Real-Time Multimodal Intelligence Prototype)  
**Date:** 2026-12-26  
**Status:** Experimental near-real-time overlapping-chunk STT (NOT native streaming Whisper decoding)

## 1. Existing Audio Stack Verified Live (`stt_capabilities` + `voice_devices`)
Measured directly via live Named Pipe IPC on `2026-12-26`:
- **Active Multilingual Backend:** `faster_whisper_python`
- **Python Runtime:** `C:\AI\.venv\Scripts\python.exe`
- **Cached Offline Models:** `base` (active default), `medium.en`, `large-v3`
- **Languages Available Offline:** English (`true`), Hindi/Hinglish (`true`)
- **Microphones Enumerated:** `3` input devices
- **WinRT OneCore TTS Voices:** `5` installed voices
- **GGML `whisper-cli.exe`:** `null` (not provisioned; `faster-whisper` Python path is active instead)

## 2. V8.2 Enhancements Implemented
- **`crates/son-voice/src/live_voice.rs` (re-exported in `lib.rs`):**
  - `slice_overlapping_chunks(samples, sample_rate_hz, chunk_ms, overlap_ms)` — slices mono `i16` PCM into overlapping chunks (`750 ms` default chunk / `150 ms` overlap = `12,000` samples with `2,400`-sample overlap at `16 kHz`).
  - `reconcile_overlapping_transcripts(previous, incoming)` — case/punctuation-insensitive boundary word deduplication supporting ASCII and Devanagari (`\u{0900}..\u{097F}`) while preserving Hinglish phrasing.
- **`crates/son-core/src/multimodal_v82.rs`:**
  - `BoundedAudioChunkBuffer` (`MAX_AUDIO_CHUNKS = 8`) dropping oldest unread chunks and incrementing `dropped_audio_chunks` to guarantee bounded RAM.
  - `MAX_TRANSCRIPTS = 12` bounded transcript ring shown in the WPF **Live Transcription Feed**.
- **`crates/son-core/src/live_computer.rs` & `crates/son-ipc/src/live_handlers.rs`:**
  - Added `mic_muted` and `continuous_chunks_enabled` to `LiveAudioSettings` (with `#[serde(default)]`).
  - Added `live.set_mic_muted` endpoint clearing queued audio chunks and stopping active voice capture when muted.
  - Wired echo suppression (`echo_guard.set_tts_active(true/false)`) around optional WinRT TTS replies in `live.multimodal_ask`.

## 3. Verified Behavior
- **`son-voice --lib`:** `9/9` passed, including `overlapping_chunk_slicer_and_reconciler_dedupe_boundaries` (EN + Hinglish + exact duplicate `"Band karo"` / `"band karo!"`).
- **Live Scenario B (`PASS`):** `live.set_mic_muted` true/false synchronized cleanly (`mute_ok=true`, `unmute_ok=true`), `voice_devices` returned `5` WinRT voices, `stt_capabilities` confirmed `faster_whisper_python`.
- **Live Scenario C (`PASS`):** Partial transcript `"open notepad and"` returned `consequential_executed=false` (never triggers destructive or consequential tools mid-utterance).
- **Live Scenario G (`PASS`):** Hinglish `"Band karo"` engaged the atomic Kill Switch (`kill_ms = 0.4 ms`); Hinglish `"Ruko"` paused the session cleanly.

## 4. Honest Distinctions & Limitations
- **Not True Streaming Whisper:** Overlapping `750 ms / 150 ms` chunking produces near-real-time transcript updates with boundary reconciliation; it is **not** native frame-synchronous Whisper encoder streaming.
- **No Live Room-Microphone / Acoustic Echo Test Executed:** Scenario B verified IPC controls, mute queue clearing, device enumeration, and STT diagnostics — live acoustic room-mic capture with a human speaker and physical loudspeaker bleed testing remain manual QA follow-ups.
- **Hindi TTS Pack:** As previously documented, if no native `hi-IN` WinRT/SAPI voice is present on the host, `speak_conversational` falls back honestly to phonetic Hinglish via the English-India WinRT voice and surfaces `tts_warning`.
