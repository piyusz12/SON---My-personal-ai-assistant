# SON V3 — Release Known Limitations & Optional Dependencies

## 1. Release Blockers vs Optional Integrations

### Current Public-Distribution Conditions
1. **Installer Lifecycle Testing (`NOT RUN` Live):** `SON-V3-Setup-x64.exe` compiled cleanly (`57,061,956` bytes) with verified PE metadata, manifest, and checksums, and per-user data/shortcut rules were inspected directly in [SON.iss](file:///C:/AI/SON/installer/SON.iss), but end-to-end interactive Install -> Upgrade -> Repair -> Uninstall has not yet run inside a disposable Windows 11 VM or Windows Sandbox.
2. **Unsigned Binaries (`NotSigned`):** Neither `SON-V3-Setup-x64.exe` nor `SON.Desktop.exe`/`son-backend.exe` carries a trusted Authenticode publisher certificate yet. Users should verify SHA-256 checksums against [SHA256SUMS.txt](file:///C:/AI/SON/dist/SHA256SUMS.txt) and will encounter Windows SmartScreen warnings until signed.
3. **Close-to-Tray Desktop Shutdown Behavior:** Closing the main WPF window hides/keeps the app alive (`ShutdownMode.OnExplicitShutdown`); automated terminators or users updating in-place must use explicit Exit before running an update.

### Optional External Integrations (Not Release Blockers; Fail Closed Safely)
- **Ollama & Local Model Weights:** Not bundled (to keep installer ~`54 MB`). App launches without Ollama; AI inference/vision/embeddings prompt clearly if Ollama isn't running (`ollama` health probe reports offline/degraded).
- **Hindi / Hinglish Offline Whisper STT & Hindi TTS:** Requires manual provisioning of `whisper-cli.exe` + `ggml-medium.bin` / `hi_IN` voice per [VOICE_SETUP.md](file:///C:/AI/SON/docs/VOICE_SETUP.md). Unavailable languages return structured `MissingMultilingualModel` / `UnsupportedVoice` errors — never fake English approximations.
- **E2B Cloud MicroVM (`code_exec`):** Disabled fail-closed without `E2B_API_KEY`; emits `SANDBOX_EXECUTION_BLOCKED_OR_FAILED` audit events rather than falling back to host shell.
- **Third-Party MCP Servers:** Optional in `config/mcp_servers.json`; startup succeeds independently with zero remote dependency.
- **Interactive Screen Capture & Physical Webcam Streaming:** Screen capture refuses invalid/locked desktop frames (`0x80070006`) rather than returning black images; camera hardware remains privacy-locked (`Disabled`) until toggled by the user.
