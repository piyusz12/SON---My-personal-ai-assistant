# SON V3 — Windows 11 Troubleshooting Guide

## 1. Vision Fails With `unknown model architecture: 'mllama'` or OOM HTTP 500
- **Cause:** Ollama `0.40.19` (`llama-server.exe`) drops `mllama` (`llama3.2-vision:latest`), while unconstrained `qwen3-vl:8b` (`262K` default context) allocates `36 GB` KV cache.
- **Fix:** Ensure `models.vision_model` is `"qwen3-vl:8b"` (default in `son-config`), or run `vision_probe` IPC so `VisionManager` selects `qwen3-vl:8b` with `num_ctx = 2048`. Keep GPU models within the RTX 4060 `8 GB` VRAM cap.

## 2. Screen Capture Fails With `BitBlt failed (0x80070006)` or `HeadlessSession`
- **Cause:** Running SON in a locked screen, disconnected RDP session, or non-interactive service prevents desktop pixel capture. SON fails closed rather than returning black bitmaps.
- **Fix:** Sign in interactively at the Windows 11 console desktop (`WinSta0\Default`), unlock the screen, and launch `SON.Desktop.exe`.

## 3. Hindi Speech Recognition Returns `MissingMultilingualModel`
- **Cause:** Windows built-in `System.Speech.Recognition` on English locales supports `en-US` / `en-IN` only; SON refuses to approximate Hindi with an English model.
- **Fix:** Provision `whisper-cli.exe` and `ggml-medium.bin` (or `ggml-small.bin`) following [VOICE_SETUP.md](file:///C:/AI/SON/docs/VOICE_SETUP.md).

## 4. Windows 11 UWP Apps (Notepad / Calculator) PID Mismatch
- **Behavior:** Windows 11 Store apps run UI inside inner processes (`Notepad.exe`, `CalculatorApp.exe`) beneath `ApplicationFrameWindow` rather than their initial launcher PID.
- **Built-in Handling:** `WindowManager` resolves `ApplicationFrameWindow` inner child PIDs and `UiaClient` binds `IUIAutomation::ElementFromHandle(hwnd)` directly to top-level window handles.

## 5. `401 UNAUTHORIZED` on Named Pipe / HTTP `/ipc` / WebSocket
- **Cause:** `SON.Desktop.exe` launches `son-backend.exe` with an ephemeral per-session `SON_IPC_TOKEN`. Unauthenticated local HTTP/WebSocket callers are rejected with `401 UNAUTHORIZED`.
- **Fix:** Connect via `SON.Desktop.exe` Named Pipe handshake, or supply matching `Authorization: Bearer <token>` / `X-Son-Token` headers.

## 6. Windows SmartScreen Warning on Unsigned Installer / Portable EXE
- **Cause:** `SON-V3-Setup-x64.exe`, `SON.Desktop.exe`, and `son-backend.exe` are currently unsigned (`NotSigned`).
- **Fix:** Always verify file integrity first against [SHA256SUMS.txt](file:///C:/AI/SON/dist/SHA256SUMS.txt) (`Get-FileHash SON-V3-Setup-x64.exe -Algorithm SHA256`) before running, or sign with an organization code-signing certificate prior to public distribution.

## 7. Closing Main Window Leaves Tray/Background Instance Running
- **Behavior:** `App.xaml.cs` sets `ShutdownMode.OnExplicitShutdown`; closing the main window (`CloseMainWindow()`) may hide to background/Mini Companion rather than terminating immediately. Use the app's explicit Exit command from the tray/menu when fully shutting down before updates or uninstall.
