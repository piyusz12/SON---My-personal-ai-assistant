# SON V4.5 — Known Limitations & Scope Boundaries

1. **Live Process Restart Required for Active Production Binary Replacement:**
   Existing live processes (`son-backend.exe` PID `62716` and `SON.Desktop.exe` PID `60864`) were intentionally kept running undisturbed; Release builds targeted isolated paths (`%TEMP%\son-v44-target` and `%TEMP%\son-v45-dotnet`). The live running desktop instance must be closed and rebuilt into default outputs to activate V4.4/V4.5 fixes interactively.
2. **Soak Window Duration & Live Multi-Hour Endurance:**
   This session executed a controlled `50`-second (`30s` mixed + `20s` idle) Release soak directly (`rss 64.70 -> 64.71 MB` plateau). Full 30-minute mixed and 60-minute idle desktop soaks remain deferred to unattended operator execution via `soak_v4_5 --mixed-seconds 1800 --idle-seconds 3600`.
3. **Non-Interactive Session 15 GDI Screen Capture:**
   `ScreenInputController::capture_primary_screen_jpeg` correctly fails closed inside non-interactive terminal sessions (`BitBlt ... 0x80070006`) without reporting healthy capture availability.
4. **Destructive Database Repair Not Automated:**
   By design (`V4.5` conservative safety model), detected SQLite `quick_check` corruption never triggers automatic database deletion or overwrite; operators use confirmed `sqlite_backup` (`VACUUM INTO`) snapshots before manual recovery.
5. **External Environment-Dependent Capabilities:**
   Offline Hindi/Hinglish Whisper weights (`whisper-cli.exe` + GGML model), Hindi Piper TTS voice, `E2B_API_KEY`, and third-party external MCP servers remain absent on this host and report honest `Degraded`/`Unavailable` states when unprovisioned.
