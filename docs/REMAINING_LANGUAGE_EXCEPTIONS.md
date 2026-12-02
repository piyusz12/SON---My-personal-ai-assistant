# SON V3 — Remaining Language Exceptions

## Production Backend Languages After Migration
- **Rust (`13,131` LOC across 71 files)**: 100% of first-party backend orchestration, security, IPC, memory, Win32 OS control, MCP, tools, execution, vision orchestration, audio/VAD coordination, and CLI.
- **C# / XAML (`8,898` LOC across 56 files in `SON.Desktop`)**: Preserved explicitly by architectural requirement for Windows Presentation Foundation (WPF) desktop UI & presentation layer (`BackendProcessManager`, Named Pipe client, MVVM views). No backend execution logic remains in C#.
- **First-Party Python (`0` LOC)** & **First-Party C/C++ (`0` LOC)**: Completely retired from the runtime.

## Documented Technical Note (Neural Audio Weights)
- **WASAPI Audio, VAD, Barge-In & Windows SAPI TTS**: Executed natively in Rust (`son-voice` via `cpal` + Windows SAPI synthesis).
- **Optional Future Local Neural Whisper/Piper Weights**: `C:\AI\SON\models\` is currently absent on disk. If local `faster-whisper` / `piper-tts` ONNX model files are provisioned later, either prebuilt ONNX native executables (e.g. `whisper-cli.exe` / `piper.exe`) or an explicitly opt-in isolated inference sidecar can be attached via `VoiceConfig` paths in `son-voice` without adding any Python dependency to `son-backend.exe` startup.
