# SON V7.0 — Live Computer Intelligence Baseline Audit

**Date:** 2026-12-23  
**Repository:** `C:\AI\SON` (branch `rustification`)  
**Target Hardware:** AMD Ryzen 7 7840HS (`8C/16T`), NVIDIA RTX 4060 Laptop GPU (`8 GB` VRAM), `16 GB` RAM, Windows 11 x64 (`Build 26300`).

---

## 1. Existing Architecture & Reusable Spine

```text
SON.Desktop (C# / .NET 8 WPF, MVVM)
   │  4-slot length-prefixed Named Pipe (\\.\pipe\son_desktop_ipc, 4-byte BE)
   ▼
son-backend.exe (Rust, 22 workspace crates, unsafe_code = "forbid")
   ├── son-ipc (ProtocolDispatcher + workflow/computer_use/automation/python/v5 handlers)
   ├── son-core (SonOrchestrator, HostAgent, AgentEngine, ComputerUseTools, V5Platform)
   ├── son-windows (Win32 WindowManager, COM STA UiaClient, SendInput/GDI capture, WinRT OCR, JobObject)
   ├── son-vision (VisionManager, compute_image_delta, CoordinateMapper, WebcamPrivacyController)
   ├── son-voice (cpal WASAPI, EnergyVad, OfflineSttEngine, LocalTtsEngine, VoiceManager)
   ├── son-browser (Isolated Chromium CDP, Fetch network policy, prompt-injection wrapper)
   ├── son-workflow (Durable SQLite DAG engine, checkpoints, approvals, recovery)
   ├── son-security (PolicyEngine, ApprovalManager, AuditLogger, wrap_untrusted_content)
   ├── son-models / son-providers (OllamaClient, ModelResourceManager, ProviderRouter, DPAPI vault)
   ├── son-runtime (AdaptiveResourceGovernor, CircuitBreakerRegistry, SupervisionRegistry)
   └── son-memory (WAL SQLite + rayon parallel vector slab + conversations/projects/goals)
```

---

## 2. Existing Feature Inventory vs V7.0 Gaps

| Subsystem | Status Today | Reusable Components | V7.0 Gaps to Build |
|---|---|---|---|
| **Screen Capture** | **Partial** | `ScreenInputController::capture_primary_screen_jpeg`, `capture_region_jpeg`, `compute_image_delta` (`35.4 ms` median) | Continuous session-scoped adaptive capture loop, monitor/active-window/region target selection, frame dedup, latest-frame-wins slot, low-resource throttling, protected-window/lock-screen exclusion, privacy indicator |
| **Multimodal Perception** | **Partial** | `VisionManager`, `WindowManager`, `UiaClient`, `NativeOcr`, `BrowserManager::inspect_tab`, `qwen3-vl:8b` (`44.86 tok/s`) | Unified timestamped `DesktopObservation` merging foreground window + UIA + optional OCR/CDP/vision, meaningful change classification (app switch, dialog appeared, title/content change), untrusted-content fencing |
| **Live Voice** | **Partial** | `VoiceManager`, `EnergyVad`, `segment_speech_pcm_i16`, `OfflineSttEngine` (EN; Whisper CLI unprovisioned), `LocalTtsEngine` (Piper + SAPI) | Instant interruption phrase detector (EN + Hindi/Hinglish), echo-suppression/cooldown guard against self-triggering during TTS, partial-transcript staging tracker (no premature side effects) |
| **Live Agent Loop** | **Partial** | `AgentEngine`, `WorkflowEngine`, `SonOrchestrator`, `computer_use_tools.rs` | Session-coupled Observe→Understand→Plan→Policy→Execute→Observe→Verify loop, async read-only preparation from partial transcripts, live latency instrumentation |
| **Computer Control** | **Working** | `WindowsComputerUse`, `UiaClient`, `ScreenInputController`, `BrowserManager` (CDP) | Observation-freshness guard before coordinate clicks (reject stale coords after window resize/move/switch), semantic-first adapter routing |
| **Visual Overlay** | **Missing** | WPF `.NET 8`, `WindowBackdropHelper` | Transparent click-through (`WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`) multi-monitor/DPI-aware `LiveOverlayWindow` showing bounding box, target app, task step, click pulse, instant hide |
| **Safety & Kill Switch** | **Working (core)** | `PolicyEngine`, `ApprovalManager`, `AuditLogger`, `wrap_untrusted_content`, `voice_stop` | Unified `LiveSafetySupervisor` with protected credential-window denylist, app allow/deny lists, instant `KillSwitch` cancelling tasks, voice, capture, and input atomically |
| **Session Management** | **Missing** | `son-runtime::RuntimeLeaseStore`, `son-workflow` SQLite persistence | Durable `live_sessions` SQLite table (metadata/state/events only — zero raw screenshots/audio persisted by default), Start/Pause/Resume/Stop/TakeControl, safe `RecoveryRequired` posture on restart |
| **Live Workspace UI** | **Missing** | `ComputerUseViewModel` (manual one-shot), `BrowserSessionsViewModel`, `VoiceViewModel` | Dedicated `LiveComputerView` + `LiveComputerViewModel` wired end-to-end to `live.*` IPC commands with zero fake controls or telemetry |
| **Known Baseline Bugs (`RB-01`, `RB-04`)** | **Open** | `orchestrator.rs` | Fast-path identity (`:3484`) & tool (`:3626`) turns skip `record_conversation_exchange`; `ChatStreamWireEvent::Metadata` has zero emitters |

---

## 3. Performance Baseline (From Verified V6 Benchmarks)

- `screen_capture_primary_jpeg`: `35.392 ms` median (`26.9 FPS` ceiling raw GDI + JPEG)
- `uia_shared_repeated_lookup`: `26.240 ms` median (`37.1 ops/s`)
- `ipc_named_pipe_ping_rtt`: `0.017 ms` median (`50.6k ops/s`)
- `qwen3.5:4b` (`4096` ctx): `63.48 tok/s` warm (`4,578 MiB` VRAM)
- `mimo-v2.6:latest` (`4096` ctx): `41.51 tok/s` warm (`7,165 MiB` VRAM)
- `Qwen3:8b` (`4096` ctx): `43.70 tok/s` warm (`6,338 MiB` VRAM)
- `qwen3-vl:8b` (`2048` ctx): `44.86 tok/s` warm (`7,684 MiB` VRAM — **`273 MiB` free**)
- `nomic-embed-text:latest`: `17 ms` warm 2-input embed (`768d`)
- **Key RTX 4060 constraint:** `OLLAMA_MAX_LOADED_MODELS=1` — never load `qwen3-vl:8b` and `mimo-v2.6:latest` / `Qwen3:8b` simultaneously; keep perception event-driven and frame-deduplicated.

---

## 4. Technical Risks & Mitigations

1. **8 GB VRAM exhaustion:** Enforce event-driven deduplicated capture and on-demand `qwen3-vl:8b` analysis (never per-frame LLM calls).
2. **Untrusted screen/DOM prompt injection:** Always fence UIA text, OCR output, window titles, and CDP DOM through `redact_secrets_str` and `wrap_untrusted_content`; screen content never authorizes actions.
3. **Credential/password exposure:** Hard-block capture and control on credential/UAC/password-manager windows (`Windows Security`, `Credential`, `KeePass`, `1Password`, `Bitwarden`, `LastPass`, `LogonUI`) and pause on inaccessible/locked desktop.
4. **Stale coordinates:** Require `HWND` + bounds + observation age check before any coordinate-based mouse action.
5. **Unintended autonomous replay after crash:** Persist live sessions in SQLite with `RecoveryRequired` reconciliation on startup; never auto-resume consequential steps.
6. **Hardware/sandbox boundaries:** Chromium CDP fails inside nested Windows sandbox (`0xffff7001`), and offline Hindi/Hinglish Whisper binaries are not provisioned on this machine (English Windows `System.Speech` + Piper TTS are active).

---

## 5. Implementation Sequence (Milestones V7.0.1 – V7.0.7)

1. **V7.0.1:** Native active-window & monitor enumeration (`son-windows`), adaptive `LivePerceptionEngine` with dedup & latest-frame-wins slot (`son-vision`), and durable `LiveSessionManager` (`son-core`).
2. **V7.0.2:** Live voice interruption classifier, echo-suppression guard, and partial-transcript read-only staging (`son-voice`).
3. **V7.0.3–V7.0.4:** Observe→Plan→Policy→Execute→Verify loop, coordinate freshness guard, durable workflow linkage, and `RB-01`/`RB-04` fixes (`son-core`).
4. **V7.0.5:** `LiveSafetySupervisor` (protected windows, allow/deny lists, risk tiers) and atomic Kill Switch across Rust, voice, capture, workflow, Python, and browser (`son-core`).
5. **V7.0.6:** `live.*` IPC endpoints (`son-ipc`), WPF `LiveComputerView`/`LiveComputerViewModel`, and transparent click-through `LiveOverlayWindow` (`SON.Desktop`).
6. **V7.0.7:** Unit + integration + safety + E2E tests, performance instrumentation, Release build check, and complete V7 documentation set.
