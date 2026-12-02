# RUST_MIGRATION_PLAN.md — SON V3 Staged Python-to-Rust Modernization Plan

**Project**: SON V3 — Personal AI Operating Companion  
**Repository**: `C:\AI\SON`  
**Document Version**: 1.0 (Stage 0 Deliverable)  
**Date**: December 1, 2026  
**Target Environment**: Windows 11 x64 (`x86_64-pc-windows-msvc`), AMD Ryzen 7 7840HS (8C/16T), NVIDIA RTX 4060 Laptop GPU (8,188 MB VRAM), 16 GB DDR5

---

## 1. Migration Philosophy & Architectural Guardrails

1. **Incremental, Verified, Single-Authority Cutovers**: Never run Python and Rust policy engines or orchestrators as dual independent authorities, and never perform a big-bang rewrite. Each stage completes behind an explicit verification gate before the next stage begins.
2. **Preserve Existing User Experience & Data**: `.NET 8` WPF (`SON.Desktop`), Named Pipe wire protocol (`\\.\pipe\son_desktop_ipc`), SQLite structured facts/biometrics (`memory/son_structured.db`), ChromaDB embeddings (`memory/chroma.sqlite3`), security audit logs (`logs/security_audit.jsonl`), and config files (`config/*.json`, `data/*.json`) remain intact and compatible.
3. **Pragmatic Hybrid AI/ML Boundary**: Rust owns control-plane orchestration, security, execution, Windows OS spine, IPC, MCP, memory orchestration, and resource supervision. Python stays isolated inside `python_workers/` strictly where GPU/ONNX/ML bindings (`faster-whisper`, `piper-tts`, `openwakeword`, `rapidocr-onnxruntime`, OpenCV camera/face biometrics) provide clear technical advantage.
4. **Zero-Trust Security Parity or Better**: Every security invariant established in Phases 1–4 (fail-closed `SecurityContext`, HMAC-verified single-use `ApprovalManager` bound to exact SHA-256 argument hashes, path guards, SSRF checks, prompt injection fencing `<untrusted_external_content>`, secret scrubbing) is preserved and enforced at compile time where possible.

---

## 2. Target Rust Workspace Architecture Proposal

We will introduce the Cargo workspace incrementally (starting in Stage 1 with foundational crates only — **never creating empty placeholder crates**). At full maturity, the workspace takes the following DAG shape:

```mermaid
flowchart TD
    APP[apps/son-backend\nBinary Entrypoint] --> IPC[crates/son-ipc\nNamed Pipe + WebSocket]
    APP --> CLI[crates/son-cli\nInteractive Terminal]
    APP --> CORE[crates/son-core\nHostAgent, Orchestrator, Intent, Planner]

    IPC --> CORE
    CLI --> CORE

    CORE --> RT[crates/son-runtime\nSupervisor, EventBus, Health]
    CORE --> SEC[crates/son-security\nPolicy, Approvals, Sanitizer, Audit]
    CORE --> EXEC[crates/son-execution\n4-Tier Router, Verification]
    CORE --> TOOLS[crates/son-tools\nSchemas, Registry, Adapters]
    CORE --> MEM[crates/son-memory\nL1/L2/L3 + Cache]
    CORE --> MOD[crates/son-models\nOllama, NVML VRAM Governor]
    CORE --> MCP[crates/son-mcp\nMCP Client, Lifecycle, rmcp]
    CORE --> VOICE[crates/son-voice\nAudio Capture + Worker Client]
    CORE --> VIS[crates/son-vision\nCapture, Coords + Worker Client]

    EXEC --> WIN[crates/son-windows\nWin32 API, FS, Proc, Shell, UIA]
    EXEC --> SEC
    TOOLS --> SEC
    TOOLS --> WIN
    MCP --> TOOLS
    MCP --> SEC

    RT --> CFG[crates/son-config\nTOML + Env + Secret Refs]
    RT --> TEL[crates/son-telemetry\nTracing & Metrics]
    SEC --> CFG
    MOD --> CFG

    VOICE -.->|Authenticated Local IPC| PW_VOICE[python_workers/son_voice_worker]
    VIS -.->|Authenticated Local IPC| PW_VIS[python_workers/son_vision_worker]
    MEM -.->|Temporary Bridge Until Parity| PW_MEM[python_workers/son_memory_worker]
```

### Target Dependency Rules
- Strictly acyclic crate graph (`son-config` and `son-telemetry` at the base; `son-security` & `son-windows` mid-tier; `son-core` & `son-ipc` at the top; `apps/son-backend` assembling everything).
- Target triple: **`x86_64-pc-windows-msvc`**, Rust edition `2021` (or `2024` once `rustup` toolchain >=1.85 is confirmed).
- Commit `Cargo.lock` for deterministic builds; build with `cargo check --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`, and `cargo test --workspace`.

---

## 3. Evaluated Rust Crate Stack (Windows 11 x64 MSVC)

| Responsibility | Recommended Crate(s) | Evaluation Notes & Safety Posture |
|---|---|---|
| **Async Runtime** | `tokio` (full: `rt-multi-thread`, `macros`, `sync`, `time`, `process`, `net`, `signal`) | Native IOCP Windows Named Pipes via `tokio::net::windows::named_pipe`. Avoid blocking Tokio worker threads (`spawn_blocking` for CPU/FFI). |
| **Serialization & Config** | `serde`, `serde_json`, `toml` | Typed contracts matching C# `IpcMessages.cs` (`System.Text.Json` snake_case) verbatim. |
| **Errors** | `thiserror` (library crates), `anyhow` (app/CLI) | Typed error enums across crate boundaries; no `.unwrap()`/`.expect()` in runtime paths. |
| **Logging & Tracing** | `tracing`, `tracing-subscriber` (`fmt`, `json`, `env-filter`), `tracing-appender` | Rolling diagnostic logs (`logs/son.log`, `errors.log`, `performance.log`), strictly separate from `son-security::audit`. |
| **HTTP & WebSocket** | `reqwest` (rustls), `tokio-tungstenite`, `axum` (only if HTTP bridge needed) | Reuses persistent connection pools to Ollama (`127.0.0.1:11434`) & E2B; SSRF IP validation prior to outbound web fetches. |
| **SQLite (L2 Memory)** | `rusqlite` (with `bundled` feature) | Avoids external SQLite DLL mismatch on Windows; uses `PRAGMA journal_mode=WAL`, `synchronous=NORMAL`, parameterized prepared queries. |
| **Windows APIs** | `windows` (`windows-rs`, pinned stable v0.58+ / latest verified compatible) | Official Microsoft Win32/COM bindings (`ProcessStatus`, `Threading`, `UI::WindowsAndMessaging`, `UI::Accessibility`, `Graphics::Gdi`, `System::Power`). Isolate `unsafe` wrappers inside `crates/son-windows`. |
| **Cryptography & Random** | `sha2`, `hmac`, `subtle`, `rand` (`OsRng`), `uuid` (v4) | OS CSPRNG + constant-time comparisons (`subtle::ConstantTimeEq`) for `SON_IPC_TOKEN` and approval signatures. |
| **Concurrency** | `dashmap`, `parking_lot`, `tokio_util::sync::CancellationToken` | High-throughput concurrent session/approval tracking + graceful structured shutdown. |
| **Regex & Security** | `regex`, `aho-corasick` | Linear-time `regex` DFA prevents ReDoS on prompt-injection & secret scrubbing filters. |
| **MCP SDK** | `rmcp` (official Rust MCP SDK — inspect supported transports at Stage 5) | Verify `stdio` + `streamable_http` + SSE parity; keep behind `son-mcp` adapter trait so `PolicyEngine` remains authoritative. |
| **GPU Telemetry** | `nvml-wrapper` | Safe Rust bindings to `nvml.dll` for RTX 4060 utilization & VRAM ceiling (<95%). |
| **Audio & Screen** | `cpal` (WASAPI audio), `xcap` or Win32 BitBlt (`windows-rs`), `image` | Native Windows capture & WASAPI capture before worker IPC. |
| **CLI & Testing** | `clap` (`derive`), `proptest`, `criterion` | Property tests for path security / sanitizer / JSON framing; Criterion micro-benchmarks. |

> **Pre-Stage 1 Action Required**: Install Rust toolchain via `winget install Rustlang.Rustup` (or official `rustup-init.exe`) and verify `rustc --version`, `cargo --version`, `clippy`, and `rustfmt` with MSVC linker (`Visual Studio\18` already detected on host).

---

## 4. Staged Migration Roadmap (Stages 0–10)

### Stage 0 — Baseline & Design *(CURRENT STAGE — COMPLETE)*
- Inspect entire repo, entrypoints, IPC contracts, security, tests, benchmarks.
- Produce `docs/RUST_MIGRATION_INVENTORY.md` and `docs/RUST_MIGRATION_PLAN.md`.
- Record exact baseline test & benchmark measurements without altering production behavior.

### Stage 1 — Rust Workspace Foundation
- Verify/install Rust (`x86_64-pc-windows-msvc`).
- Create root `Cargo.toml`, `Cargo.lock`, `.cargo/config.toml`, and initial crates:
  - `crates/son-config`: typed config loading (`SON_*` env overrides, model defaults, paths, secret references).
  - `crates/son-telemetry`: `tracing` subscriber + metrics aggregation.
  - `crates/son-runtime`: Tokio supervisor, `CancellationToken` lifecycle, `EventBus` types, graceful shutdown.
  - `apps/son-backend`: minimal binary loading config, logging health (`--health-check` / JSON health), exiting cleanly on Ctrl+C/SIGTERM.
- Absorb/retire standalone `native_rust/` prototype cleanly into the workspace.
- **Gate**: `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test --workspace`, binary cold startup measured (<25ms).

### Stage 2 — Leaf Module Migration
- Migrate low-risk independent subsystems into Rust:
  - Shared `InterfaceRequest` / `InterfaceResponse` / IPC envelope structs (`son-core::contracts` / `son-ipc::protocol`).
  - `core/event_bus.py` -> `son-runtime::event_bus` (bounded channels, backpressure, zero security-event drops).
  - `core/gpu_manager.py` -> `son-models::gpu_manager` (`nvml-wrapper`, 95% VRAM/compute cap).
  - `core/ollama_client.py` + `embedding.py` -> `son-models::ollama` (streaming, health TTL, retries, TTFT metrics).
  - `core/cache.py` -> `son-memory::cache` (byte-bounded LRU).
  - `core/intent_router.py` + `_son_accel` -> `son-core::intent` (microsecond DFA classification).
  - `core/execution/tier1_native/system.py` -> `son-windows::monitoring`.
- **Gate**: Golden serialization parity tests against Python `InterfaceRequest`/`InterfaceResponse`/`IpcMessages.cs`; native microbenchmarks vs Python baseline (`benchmark_native.py` & `test_intent.py`).

### Stage 3 — Windows OS & Execution Infrastructure
- Create `crates/son-windows`, `crates/son-execution`, `crates/son-tools`.
- Migrate:
  - `core/security/secure_file_service.py` + `tier1_native/filesystem.py` -> `son-windows::filesystem` (canonical paths, drive-root/Windows/Program Files/credential blocking, traversal & junction safety, zip-slip defense).
  - `tier1_native/process.py` & `windows.py` -> `son-windows::process` & `window` (executable allowlist, Win32 window enum/snap/focus).
  - `tier2_shell/*` -> `son-windows::shell` (`tokio::process::Command` with arg vectors, never `shell=True`, metacharacter/flag injection validation, timeouts, output caps).
  - `tools/docker_control.py`, `tools/web.py` (SSRF IP blocking), `core/security/schemas.py`, and load `skills/*/manifest.json` declarative schemas.
  - `core/execution/execution_router.py` -> `son-execution::router`.
- **Gate**: Exact behavioral equivalence with all 63 tests in `tests/execution/`, SSRF tests, and path security property tests (`proptest`).

### Stage 4 — Security Core Migration
- Create `crates/son-security`.
- Migrate:
  - `context.py`, `identity.py`, `session_manager.py`.
  - `policy.py` & `policy_engine.py` & `execution_policy.py` (unified into one single source of truth).
  - `approval_manager.py` & `approval_interface.py` (UUID4 tickets, SHA-256 canonical args hash, 120s TTL, atomic consume, replay prevention, constant-time checks, restart invalidation).
  - `audit_logger.py` (append-only `logs/security_audit.jsonl`, backward-compatible JSON schema + secret scrubbing).
  - `sanitizer.py` & `result_validator.py` (prompt injection scan, `<untrusted_external_content>` isolation fencing, 512 KB cap).
  - `action_executor.py` (execution locks, deduplication) & `services/sandbox/e2b_service.py` (strict no-host-fallback).
- **Gate**: Cross-language golden test suite translating all 22 tests from `test_identity_session_approval.py`, `test_security_defenses.py`, and `test_secure_tool_execution.py`. Audit JSONL reader verifies compatibility with historical Python logs.

### Stage 5 — Memory & MCP Integration
- Create `crates/son-memory` and `crates/son-mcp`.
- Migrate:
  - L1 `ram_memory.py` -> `son-memory::working`.
  - L2 `structured_memory.py` -> `son-memory::structured` (`rusqlite` reading/writing existing `memory/son_structured.db` without schema breakage).
  - L3 `semantic_memory.py` -> `VectorStore` trait initially backed by `python_workers/son_memory_worker` (ChromaDB) while evaluating native vector storage (`usearch`/`sqlite-vec`) with retrieval-quality & migration benchmarks.
  - `codebase.py` -> `son-memory::indexer`.
  - `core/mcp/*` -> `son-mcp` (`rmcp` transports: `stdio`, `streamable_http`, `sse`; 9-state lifecycle + exponential backoff with jitter; `SAFE_CHILD_ENV_VARS` sanitization; bounded schema depth `MAX_SCHEMA_DEPTH=5`; registration into `son-tools` + gating by `son-security`).
- **Gate**: Non-destructive test copy of `son_structured.db` verifies zero data loss across all 5 tables; full Rust MCP parity against the 30 scenarios in `tests/mcp/`.

### Stage 6 — Agent Orchestration & HostAgent Authority
- Complete `crates/son-core` (`HostAgent`, `SonOrchestrator`, `Planner`, tool-calling agent loop replacing `pydantic_agent.py` + `commands.py` + `agents/*`).
- Integrate `services/whatsapp` drafting workflow (state machine, contact registry, validated Click-to-Chat URL builder, strictly no auto-send).
- Route all interfaces (CLI, Desktop IPC, Voice, Automation scheduler) cleanly through Rust `HostAgent`.
- **Gate**: End-to-end orchestration parity (multi-step tool calling, deferred human approval pause/resume, concurrent user isolation without deadlock/blocking).

### Stage 7 — Voice, Vision & UIA/Visual Bridges
- Create `crates/son-voice`, `crates/son-vision`, and `python_workers/` worker protocol.
- Rust owns:
  - WASAPI microphone capture (`cpal`), lock-free audio ring buffer, VAD routing, barge-in playback queue, device recovery.
  - Screen capture (`xcap`/BitBlt), DPI coordinate mapping (`CoordinateMapper`), window bounds checks, in-memory image resizing, pre/post action verification, and `SendInput` failsafes.
  - Tier 3 Windows UIA (`windows-rs` COM STA worker evaluation against `tests/gui/` 45 test scenarios).
- Python Workers (`python_workers/`):
  - `son_voice_worker`: `faster-whisper` CUDA STT, `piper-tts` ONNX TTS, `openwakeword`.
  - `son_vision_worker`: `rapidocr-onnxruntime` OCR, OpenCV camera HOG/face recognition (preserving 3-second hardware camera killswitch), and Office document generators (until Rust crates verified).
- **Gate**: Voice roundtrip latency benchmark (target `< 800 ms` wake-to-first-audio), GUI automation parity (45/45 GUI cases), worker crash + auto-restart recovery tests.

### Stage 8 — IPC & Native Backend Cutover
- Complete `crates/son-ipc` implementing `\\.\pipe\son_desktop_ipc` (`PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_REJECT_REMOTE_CLIENTS`, 4-byte Big-Endian Int32 length + UTF-8 JSON, `SON_IPC_TOKEN` constant-time handshake, 10 MB cap) + WebSocket event gateway (`ws://127.0.0.1:8765`).
- Ensure `ProtocolDispatcher` routes `chat_send` directly through Rust **`HostAgent`** (resolving the current Python `ProtocolDispatcher -> SonOrchestrator` gap).
- Update `SON.Desktop/Services/BackendProcessManager.cs` behind config/feature flag (`SON_BACKEND_ENGINE=rust|python`) so `SON.Desktop.exe` spawns `target/release/son-backend.exe` under its Win32 Job Object while preserving instant rollback to Python if needed.
- **Gate**: All 18 `.NET` tests + live WPF desktop smoke suite (Handshake, Chat stream, Approval resolve, Hardware telemetry, Memory CRUD, Vision analyze) pass against `son-backend.exe`.

### Stage 9 — Python Retirement & Deduplication
- Retire verified duplicate/legacy Python modules (`core/brain.py`, `brain.py`, `commands.py`, `core/async_brain.py`, `core/router.py`, `core/api_boundaries.py`, `config.py`, `memory.py`, `tools/registry.py`, `tools/windows_control.py`, `plugins/*`, `agents/*`, `services/ipc/*`, `native_core/`, `native_vision/`, `native/son_accel.c`, `native_windows/`).
- Prune unused dependencies from `requirements.txt` -> split into minimal `python_workers/requirements-workers.txt`.
- Confirm zero unused imports or dual backend authorities remain.
- **Gate**: Clean workspace build + full Rust, Worker Python, and .NET suites green.

### Stage 10 — Hardening, Profiling & Release Packaging
- Security audit (`cargo audit`, `cargo deny`, `unsafe` block review, fuzz/proptest on IPC + paths + sanitizer).
- Comparative before/after performance & memory benchmarks (cold startup, IPC latency, resident RAM vs Python `<550 MB` baseline, RTX 4060 VRAM stability).
- Crash/recovery testing (worker kill recovery, Ollama restart recovery, unclean client pipe disconnect).
- Final `son-backend.exe` MSVC Release build + updated `SON.bat` & documentation + Final Language Ownership Report.

---

## 5. Interoperability & Protocol Design

### 5.1 Frontend <-> Backend Contract (`SON.Desktop` <-> `son-backend.exe`)
- **Transport**: Windows Named Pipe `\\.\pipe\son_desktop_ipc`, binary framing `[u32 BE length][UTF-8 JSON]`, max frame `10 MiB`.
- **Actions Preserved Verbatim** (matching `SON.Desktop/Models/IpcMessages.cs` & `services/ipc/protocol_dispatcher.py`):
  - `ping` -> `{"status": "PONG", "server_time", "version"}`
  - `handshake` -> verifies `auth_token` against `SON_IPC_TOKEN`, issues `session_id`, returns `active_model`, `features_enabled`
  - `chat_send` -> invokes `HostAgent.process_request`, returns `status`, `response`, `tool_results`, `pending_approval`, `duration_ms`, `session_id` (plus optional `STREAM_CHUNK` frames)
  - `approval_resolve`, `approvals_list`, `security_status`
  - `memory_list`, `memory_add`, `memory_delete`
  - `hardware_telemetry` (`cpu_percent`, `ram_*`, `gpu_percent`, `vram_*`, `ollama_active`, `model_name`)
  - `vision_analyze` (`image_path`, `prompt`, `mode`)

### 5.2 Rust Backend <-> Python AI/ML Workers (`python_workers/`)
- **Launch & Supervision**: `son-backend.exe` spawns workers directly via `tokio::process::Command` (never shell) with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` / kill-on-drop.
- **Transport**: Localhost-isolated stdio JSON-RPC / length-prefixed framing over stdin/stdout (or per-worker ephemeral Named Pipe `\\.\pipe\son_worker_<name>_<pid>` with per-launch 256-bit `SON_WORKER_TOKEN`).
- **Envelope Schema**:
  ```json
  {
    "version": "1.0",
    "request_id": "req_uuid",
    "correlation_id": "corr_uuid",
    "worker": "voice | vision | memory",
    "op": "transcribe | synthesize | ocr | detect_faces | semantic_search",
    "timeout_ms": 5000,
    "auth_token": "...",
    "payload": { ... }
  }
  ```
- **Guardrails**: Bounded payload size (`16 MiB` max for raw frames/audio), sanitized child env vars (mirroring `SAFE_CHILD_ENV_VARS`), per-op deadlines + cancellation tokens, exponential backoff restart policy on crash, and zero capability for a Python worker to invoke Rust tools back.

---

## 6. Database & Persistent State Migration Strategy

1. **Zero Destructive Schema Changes (`memory/son_structured.db`)**:
   - Rust `son-memory::structured` opens the exact SQLite file in WAL mode (`PRAGMA journal_mode = WAL`, `PRAGMA synchronous = NORMAL`).
   - Exact preservation of existing 5 tables & indexes: `user_preferences`, `facts`, `enrolled_people`, `episodic_events`, `conversation_summaries`.
   - New metadata or migration versioning uses additive tables (`_schema_migrations`) only after automated snapshot backups (`memory/backups/son_structured.<timestamp>.db`).
2. **Semantic Store Preservation (`memory/chroma.sqlite3` + HNSW segment directories)**:
   - Do **not** touch or re-index existing ChromaDB files during Stages 1–4.
   - Expose `VectorStore` trait in Stage 5; wrap ChromaDB via `python_workers/son_memory_worker` first, keeping `nomic-embed-text:latest` (768-dim) intact.
   - Any transition to a pure-Rust vector store requires an offline dual-read verification harness confirming >=98% top-K recall agreement on existing embeddings.
3. **Security Audit Trail (`logs/security_audit.jsonl`)**:
   - Rust `son-security::audit` appends identical JSONL fields (`timestamp`, `event_type`, `actor`, `session_id`, `request_id`, `tool_name`, `args_hash`, `arguments`, `risk_level`, `approval_id`, `status`, `details`) so both historical Python records and new Rust records parse uniformly.
4. **Configuration & Data Files (`config/mcp_servers.json`, `config/contacts.json`, `config/routines.json`, `data/app_settings.json`, `data/automations.json`)**:
   - Read and write backward-compatible JSON schemas alongside a new `config/son.toml` backend config file (never storing API keys/tokens in tracked files).

---

## 7. Security Migration & Cutover Feature Flags

### Migration Configuration (`config/son.toml`)
```toml
[backend]
engine = "python"              # "python" | "rust" (flipped at Stage 8 cutover)
allow_python_workers = true

[migration]
enable_rust_config = false
enable_rust_models = false
enable_rust_windows = false
enable_rust_security = false   # Single-authority rule: false = Python PolicyEngine; true = Rust PolicyEngine
enable_rust_memory = false
enable_rust_mcp = false
enable_rust_orchestrator = false
enable_rust_ipc = false
```
- **Single-Authority Invariant**: When a subsystem flag is `false`, Python owns it exclusively. When flipped to `true` after passing its stage gate, Python delegates or ceases owning that subsystem. **Both engines are never allowed to execute a side-effecting action simultaneously for comparison.**
- **Rollback Strategy**: At Stage 8, setting `SON_BACKEND_ENGINE=python` (or toggling `app_settings.json` / `BackendProcessManager`) reverts `SON.Desktop` to launching `python -m services.ipc.named_pipe_server` cleanly without altering databases or IPC contracts.

---

## 8. Stage 0 Risks, Blockers & Mitigations

| Risk / Blocker | Severity | Mitigation |
|---|---|---|
| **Rust toolchain (`rustc`/`cargo`) not installed yet** | Blocker for Stage 1 | Install `rustup` (`x86_64-pc-windows-msvc`) via `winget` / official installer before starting Stage 1. |
| **COM STA sensitivity in Win32 UIA (`tier3_uia`) & WASAPI/pywinauto edge cases** | High | Keep Tier 3 UIA isolated in a dedicated Win32 STA thread inside `son-windows::ui_automation` and verify all 45 `tests/gui/` specs before retiring Python `tier3_uia`. |
| **Live-LLM concurrency stall (`test_concurrent_user_isolation`)** | Medium | Observed >30s stall when firing 10 unmocked Ollama turns concurrently. Rust `son-models` will enforce bounded request concurrency semaphore + explicit queue timeouts + mocked CI tests separate from live Ollama integration tests. |
| **ChromaDB lock contention during hybrid Phase 5 transition** | Medium | Enforce single-writer ownership via `son-memory::manager` (never allow Python worker and Rust process to open the same SQLite/Chroma files concurrently with write access). |
| **`ProtocolDispatcher -> SonOrchestrator` bypass gap in current Python code** | Medium | Will be explicitly closed in Stage 6/8 when Rust `son-ipc` dispatches strictly to Rust `HostAgent`. |
