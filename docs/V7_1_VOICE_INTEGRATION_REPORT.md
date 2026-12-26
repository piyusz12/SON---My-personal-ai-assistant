# SON V7.1 — Real Voice Recognition & Multilingual STT Integration Report

**Date:** 2026-12-23  
**Module:** `crates/son-voice/src/stt.rs` (`OfflineSttEngine`, `SttCapabilityReport`), `crates/son-voice/src/manager.rs`

## 1. Local Hardware & Cache Audit (Zero Downloads Performed)

| Component | Status on Host | Details |
|---|---|---|
| `whisper-cli.exe` / `ggml-*.bin` | **Absent** | Not present in `C:\AI\SON`, `C:\AI`, or `PATH` |
| `C:\AI\.venv` `faster-whisper` | **Installed & Verified** | `faster-whisper 1.2.1`, `ctranslate2 4.8.1` (`cuda=1`), `torch_cuda=True` |
| `Systran/faster-whisper-base` | **Complete (`141 MB`)** | Multilingual (`en`, `hi`, Hinglish) — `model.bin` `145,217,532` bytes |
| `Systran/faster-whisper-large-v3` | **Complete (`2,947.7 MB`)** | Multilingual frontier weights — `model.bin` `3,087,284,237` bytes |
| `Systran/faster-whisper-medium.en` | **Complete (`1,459.6 MB`)** | English-only — `model.bin` `1,527,904,330` bytes |
| `Systran/faster-whisper-large-v2` | **Incomplete (`2.5 MB`)** | Metadata only (no `model.bin`) — **safely skipped by V7.1 detector** |
| `piper.exe` | **Installed** | `C:\AI\.venv\Scripts\piper.exe` |
| Windows SAPI Voices | **Installed (`en-US` only)** | `Microsoft David Desktop`, `Microsoft Zira Desktop` (no native `hi-IN` pack) |
| `ffmpeg.exe` | **Installed** | `Gyan.FFmpeg` via WinGet |

## 2. Source Changes Implemented

- Extended `SttCapabilityReport` (additive `#[serde(default)]` fields) with:
  - `faster_whisper_python`, `faster_whisper_model`, `faster_whisper_available_models`, `active_multilingual_backend`, `microphone_devices_count`.
- Added strict offline `faster-whisper` discovery (`local_files_only=True`) in `crates/son-voice/src/stt.rs`:
  - Honors explicit `SON_FASTER_WHISPER_PYTHON`, `SON_FASTER_WHISPER_MODEL`, and `SON_FASTER_WHISPER_DEVICE` env overrides without changing saved user configs.
  - Verifies snapshot `model.bin > 10 MB` before advertising a model as usable (ignoring incomplete `large-v2`).
  - Defaults to `device="cpu", compute_type="int8"` inside `OfflineSttEngine` so transcription does not evict Ollama models from the `8 GB` RTX 4060 VRAM; supports `cuda` / `int8_float16` via `SON_FASTER_WHISPER_DEVICE=cuda`.
- Updated `manager::tests::verifies_piper_tts_to_offline_stt_roundtrip_and_barge_in` to assert genuine multilingual backend output when `hindi_hinglish_offline_available == true`, and fail-closed `MissingMultilingualModel` only when unavailable.

## 3. Measured 7-Command Recognition Benchmark (`faster-whisper base`, `local_files_only=True`)

Audio generated via local Windows `System.Speech` SAPI (`en-US`) and fed directly to `faster-whisper base`:

- **CPU (`int8`) model load:** `584.2 ms`
- **CUDA (`int8_float16`) model load:** `512.1 ms`

| Expected Utterance | CPU Recognized | CPU Latency | CUDA Recognized | CUDA Latency | Interruption Match |
|---|---|---:|---|---:|---|
| `"SON, open Visual Studio Code."` | `'Sun, Open Visual Studio Code'` *(homophone)* | `546.0 ms` | `'Sun, Open Visual Studio Code'` *(homophone)* | `536.6 ms` | Intent command (wake-word homophone note) |
| `"Find the error in my Rust project."` | `'Find the error in my Rust project.'` | `434.1 ms` | `'Find the error in my Rust project.'` | **`165.1 ms`** | Task request |
| `"Wait."` | `'Wait.'` | `394.2 ms` | `'Wait.'` | **`134.6 ms`** | `VoiceInterruptionCommand::Wait` |
| `"Stop."` | `'stop'` | `399.7 ms` | `'Stop!'` | **`132.3 ms`** | `VoiceInterruptionCommand::Stop` |
| `"Take control."` | `'Take control.'` | `417.3 ms` | `'Take control.'` | **`168.7 ms`** | `VoiceInterruptionCommand::TakeControl` |
| `"Ruko."` | `'Ruko.'` | `707.4 ms` | `'Ruko.'` | **`227.1 ms`** | `VoiceInterruptionCommand::Wait` |
| `"Band karo."` | `'Band karo.'` | `816.3 ms` | `'Band karo.'` | **`223.0 ms`** | `VoiceInterruptionCommand::Stop` |

## 4. V7.1 Hardening Updates (`2026-12-26`)

- **Wake-Word Homophone Fix:** Updated `VoiceManager::contains_wake_word` (`crates/son-voice/src/manager.rs`) to match word boundaries plus acoustic homophones (`"sun"`, `"san"`) when `wake_word == "son"`, handling `faster-whisper base`'s `"Sun, Open Visual Studio Code"` transcription without false positives on `"sunny"` or `"personal"` (unit-tested in `son-voice --lib`: **8/8 PASS**, `19.40 s`).
- **WPF Voice Diagnostics Wired:** Extended `SttCapabilityReportDto` (`SON.Desktop/Models/IpcMessages.cs`) and `VoiceViewModel` (`SON.Desktop/ViewModels/VoiceViewModel.cs`) to display live `active_multilingual_backend`, `faster_whisper_model`, cached models (`['base', 'large-v3', 'medium.en']`), and detected microphone count (`mics=3` verified live via `stt_capabilities` IPC).

## 5. Recognition vs Execution Separation & Honest Limits

- **Verified:** `son-voice --lib` **8/8 PASS**, `SON.Desktop.Tests` Release **93/93 PASS** (`5 s`), live `stt_capabilities` IPC (`backend=faster_whisper_python`, `model=base`, `mics=3`), live Hindi/Hinglish interruption routing (`"ruko"` → `paused`, `"band karo"` → `kill_switch` `0.2 ms`, `"STOP. Let me take control."` → `take_control`), and live mid-sentence TTS interruption (`kill_rtt_ms=0.9 ms`, `interrupted=True`, `WinRT (Microsoft David)`).
- **Not Live-Tested:** Real human room-microphone acoustic echo and Devanagari Hindi speaker audio were not recorded live (no native `hi-IN` SAPI voice pack exists on this host).
