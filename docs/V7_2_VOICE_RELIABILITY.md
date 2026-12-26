# SON V7.2 — Voice Reliability & Honest Capability Matrix

**Date:** 2026-12-26  
**Modules:** `crates/son-voice/src/stt.rs`, `crates/son-voice/src/live_voice.rs`, `crates/son-voice/src/manager.rs`, `SON.Desktop/ViewModels/VoiceViewModel.cs`

## 1. Clear Capability Separation

| Capability | Status | Details & Evidence |
|---|---|---|
| **English STT (offline)** | **Verified (Offline WAV)** | Windows `System.Speech` (`en-US`/`en-IN`) + `faster-whisper base` (`5/5` EN commands; `"Find the error in my Rust project."` `165.1 ms` CUDA). |
| **Hindi / Hinglish STT (offline)** | **Verified (Offline WAV)** | `faster-whisper 1.2.1` (`local_files_only=True`, zero downloads); cached complete models `['base', 'large-v3', 'medium.en']` (incomplete `2.5 MB` `large-v2` skipped). `"Ruko."` `227.1 ms` CUDA, `"Band karo."` `223.0 ms` CUDA verbatim. |
| **Wake-Word & Homophone Handling** | **Verified (Unit)** | `VoiceManager::contains_wake_word` word-boundary check + `"sun"`/`"san"` aliases for `"son"`; accepts `"Sun, Open Visual Studio Code"`, rejects `"sunny personal day"` (`son-voice --lib`: `8/8 PASS`). |
| **Partial / Final Staging & Duplicate Suppression** | **Verified (Unit + Live IPC)** | `LiveUtteranceTracker` never marks partials consequential (`consequential_executed=False`), deduplicates identical finals inside `1,500 ms`. |
| **Stop / Pause / Take Control Commands** | **Verified (Unit + Live IPC)** | `4/4` live voice command trials passed (`"Stop"` → `stopped`, `"Band karo"` → `stopped`, `"Ruko"` → `paused`, `"STOP. Let me take control."` → `manual_control`, backend med **`0.05 ms`**, RTT med `2.70 ms`). |
| **Microphone Enumeration & WPF Diagnostics** | **Verified (Live IPC + UI DTO)** | `stt_capabilities` reports `active_multilingual_backend="faster_whisper_python"`, `faster_whisper_model="base"`, `mics=3`; wired into `VoiceViewModel`. |
| **Speech Output Interruption (TTS)** | **Verified (Live Hardware)** | `4/4` live mid-sentence `WinRT (Microsoft David)` TTS interruptions (`backend_med=0.30 ms`, `rtt_med=0.94 ms`, `rtt_p95=1.28 ms`, `interrupted=True`). |
| **Hindi TTS Voice Generation** | **Unavailable (Honest Fallback)** | Only `en-US` SAPI voices installed (`Microsoft David Desktop`, `Microsoft Zira Desktop`); Devanagari falls back transparently to phonetic Hinglish transliteration with warning (`speech_ext.rs`). No voice packs installed automatically. |
| **Acoustic Echo Cancellation (AEC)** | **Software Guard Only (Not Live Room-Mic Verified)** | `EchoSuppressionGuard` raises VAD RMS threshold `2.6×` during TTS playback + `350 ms` decay cooldown (unit-tested). True physical speaker-to-mic acoustic room cancellation is **not** verified from unit/transcription tests. |
| **Live Room-Microphone Performance** | **Not Live-Tested** | Real human microphone room noise and Devanagari speaker audio were not recorded live during this run. |
