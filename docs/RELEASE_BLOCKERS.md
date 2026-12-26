# SON V6.0 — Release Candidate Blockers & Environment Limitations

**Audit Date:** 2026-12-23  
**Release Candidate Verdict:** **HOLD — Not cleared for signed production distribution** until the `P1` blockers below are resolved and `dist\SON-V6.0-Release` is freshly restaged and re-verified.

---

## P1 — Release Blockers (Must Fix Before Distribution)

| ID | Category | Issue | Evidence | Recommended Fix |
|---|---|---|---|---|
| **RB-01** | Integration Defect | Fast-path identity and tool turns do **not** persist into SQLite `conversation_messages` | `verify_release_ipc.py` `conversation_crud_full`: `msg_count=0` after `chat_send("system info")`. Verified at [orchestrator.rs:3484](file:///C:/AI/SON/crates/son-core/src/orchestrator.rs#L3484) and [orchestrator.rs:3626](file:///C:/AI/SON/crates/son-core/src/orchestrator.rs#L3626), which call `record_exchange(...)` instead of `record_conversation_exchange(cid, ...)` (unlike LLM turns at lines `4224` and `4509`). | Route fast-path identity/tool responses through `active_mem.record_conversation_exchange(cid, &req.message, ...)` when `privacy.memory_enabled` is true, and add a regression test calling `conversation.messages`. |
| **RB-02** | Packaging Defect | Existing `dist\SON-V6.0-Release\` is **stale** and **fails** `verify-release.ps1 -ReleaseVersion V6` | Built `2026-12-09 01:16:55` (reports legacy `main_model: "llama3.2:latest"`); fails leak check with `SON.Desktop.pdb` present inside `dist\SON-V6.0-Release\`. | After fixing `RB-01`/`RB-04`, re-stage cleanly with `scripts/package-v6.ps1` (which now passes `-p:DebugType=None -p:DebugSymbols=false` and deletes `*.pdb`), regenerate checksums/installer, and pass `verify-release.ps1 -ReleaseVersion All -RequireInstaller`. |
| **RB-03** | Security / Distribution | All Release binaries are **unsigned** (`NotSigned`) | `Get-AuthenticodeSignature` reports `NotSigned` for `target\release\son-backend.exe`, `SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.exe`, `SON.Desktop.dll`, and existing `dist\SON-V6.0-Release\*.exe`. | Provision an Authenticode code-signing certificate and sign `SON.Desktop.exe`, `son-backend.exe`, and `SON-V6.0-Setup-x64.exe` with timestamping in CI before public release. Do **not** distribute unsigned binaries as signed or production-certified. |

---

## P2 — Pre-GA Hardening & Packaging Hygiene

| ID | Category | Issue | Evidence | Recommended Fix |
|---|---|---|---|---|
| **RB-04** | Stream Contract Gap | `ChatStreamWireEvent::Metadata` is never emitted during streaming; fast-path tool calls do not emit `tool_call_start`/`tool_result` | `verify_release_ipc.py` `chat_stream_metadata_event`: `meta=None`; `Select-String` confirms `ChatStreamWireEvent::Metadata` has zero emitters in `crates/son-core/src/orchestrator.rs`. (`ToolResult` emits only on the ReAct loop at line `4388`.) | Emit `ChatStreamWireEvent::Metadata` once routing resolves provider/model/profile, and emit `ToolCallStart` + `ToolResult` on fast-path tool execution so live WPF badges and tool cards populate immediately mid-stream. |
| **RB-05** | Security Hardening | `SON.Desktop.runtimeconfig.json` leaves `System.Runtime.Serialization.EnableUnsafeBinaryFormatterSerialization: true` | Observed in `SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.runtimeconfig.json:17` (default .NET 8 WPF setting). | Set `<EnableUnsafeBinaryFormatterSerialization>false</EnableUnsafeBinaryFormatterSerialization>` in `SON.Desktop.csproj` after verifying no dependency uses `BinaryFormatter`. |
| **RB-06** | Packaging Portability | `scripts/package-v6.ps1` hardcodes `C:\Users\piyush\AppData\Local\Programs\Inno Setup 6\ISCC.exe` and `sbom_v6.json` mislabels `python/` | Observed at [package-v6.ps1:19](file:///C:/AI/SON/scripts/package-v6.ps1#L19) and line `80` (`"python/ (CPython uv runtime)"` even though no Python interpreter or `.venv` is bundled, only worker scripts/manifests/lockfile). | Resolve `ISCC.exe` via `Get-Command ISCC` / `$env:LOCALAPPDATA`, and describe `python/` accurately in `sbom_v6.json` as `"python/ (worker scripts, schemas, and uv lockfile; interpreter optional)"`. |
| **RB-07** | Packaging Hygiene | `BackendProcessManager.FindRustBackendExecutable()` has hardcoded developer fallback paths | [BackendProcessManager.cs:238-239](file:///C:/AI/SON/SON.Desktop/Services/BackendProcessManager.cs#L238-L239) checks `C:\AI\SON\target\release\son-backend.exe` and `debug`. | Guard developer fallback paths with `#if DEBUG` or an explicit env flag so Release builds resolve `AppContext.BaseDirectory\son-backend.exe` strictly. |

---

## Environment Limitations (NOT Application Defects)

- **Nested sandbox Chromium restriction (`0xffff7001`):** `demo_d_and_security_recovery_ipc_tests_26_to_43`, `computer_use_ipc_auth_and_named_pipe_roundtrip`, and `computer_use_workflow_scenarios` fail inside the nested Windows tool sandbox with `Browser exited early during launch with status exit code: 0xffff7001.` Outside the sandbox, all **5/5 pass deterministically** (`3.89s`, `1.18s`, `8.32s`).
- **Offline Hindi/Hinglish Whisper provisioning:** `stt_capabilities` truthfully reports `english_offline_available: true`, `hindi_hinglish_offline_available: false`, `whisper_binary_found: null`, `whisper_model_found: null` (`piper_available: true`, `6` audio devices). Offline Hindi/Hinglish STT requires user provisioning of `whisper-cli.exe` and a GGML model under `C:\AI\SON\models\`.
- **Unverified external / interactive flows in this automated audit:**
  - Live paid cloud AI vendor API calls (OpenAI, Anthropic, Gemini) and live OAuth flows (GitHub, Google Calendar) were **not** exercised with real credentials (only local privacy gate / dummy provider verified).
  - Live microphone hardware capture/playback and full manual click-through across all 25 WPF views were **not** executed headlessly.
