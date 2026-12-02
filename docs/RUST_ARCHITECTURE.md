# SON V3 — Rust-First Architecture

```text
+-------------------------------------------------------------------+
| C# .NET 8 WPF Desktop Presentation (SON.Desktop.exe)              |
|  - Thin MVVM views & ViewModels (no backend business logic/shells)|
|  - BackendProcessManager spawns target\release\son-backend.exe    |
+---------------------------------+---------------------------------+
                                  | Named Pipe: \\.\pipe\son_desktop_ipc
                                  | (4-byte BE len + UTF-8 JSON + SON_IPC_TOKEN)
                                  v
+-------------------------------------------------------------------+
| Native Rust Runtime (apps/son-backend/ -> son-backend.exe)        |
|                                                                   |
|  son-ipc (Named Pipe, ws://127.0.0.1:8765, http://127.0.0.1:8766)  |
|     |                                                             |
|     v                                                             |
|  son-core::HostAgent  <=== CLI / Desktop / Companion / Voice      |
|     |                                                             |
|     +--> IntentRouter (Tier 1/2 fast-path or LLM loop)            |
|     +--> SonOrchestrator                                          |
|           |-- son-security (PolicyEngine, HMAC ApprovalManager,   |
|           |                 AuditLogger JSONL, Sanitizer)         |
|           |-- son-tools    (DefensiveToolRegistry, Web, Adapters) |
|           |-- son-execution(ActionExecutor, 4-Tier Router, E2B)   |
|           |-- son-windows  (Win32 Windows/Process/Shell/UIA/OpenXML)
|           |-- son-memory   (L1 RAM, L2 rusqlite WAL, L3 Vector)   |
|           |-- son-models   (Async Ollama REST + NVML RTX 4060)    |
|           |-- son-mcp      (rmcp v3.12 stdio/HTTP/SSE client)     |
|           |-- son-vision   (DPI coords, BitBlt diff, Vision LLM)  |
|           |-- son-voice    (cpal WASAPI, VAD, barge-in, SAPI TTS) |
|           +-- son-automation (Routines, WPF stores, WhatsApp URL) |
+-------------------------------------------------------------------+
```
