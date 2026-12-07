# SON V4.7 — Polyglot Architecture Audit (Phase 0)

**Repository:** `C:\AI\SON`  
**Git Branch / Base Commit:** `rustification` @ `e4d12f2` (`176` preserved local working-tree modifications; no `git reset` / `git clean` permitted)  
**Target Hardware:** Windows 11 x64 | AMD Ryzen 7 7840HS | NVIDIA RTX 4060 Laptop GPU (8 GB VRAM) | 16 GB RAM  
**Installed Toolchains Observed:** `rustc`/`cargo` (workspace v3.0.0), `.NET 8` (`dotnet`), `uv 0.11.2`, Python `3.13.6` (`C:\Program Files\Python313\python.exe`), `Astral/CPython 3.14.3` (`uv` cache), `pytest 9.0.3`, `ollama` (9 local models incl. `qwen3-vl:8b`, `llama3.2:latest`, `qwen2.5-coder:7b`, `deepseek-r1:8b`, `nomic-embed-text:latest`).

---

## 1. Current Language & Crate Inventory

### A. Rust Backend Workspace (`Cargo.toml` — 18 member crates, 131 source files)
Note: `[workspace.lints.rust]` enforces `unsafe_code = "forbid"` workspace-wide; only `crates/son-windows/Cargo.toml` sets `unsafe_code = "allow"` for explicit, documented Win32/COM/Job Object interop.

| Crate | Core Responsibility | Key Integration Entrypoints |
|---|---|---|
| `apps/son-backend` | Backend daemon CLI, 7-stage startup, 10-step graceful shutdown | `main.rs` |
| `crates/son-config` | `SonConfig` (TOML + `app_settings.json` + env), plaintext secret ban | `lib.rs` |
| `crates/son-core` | `SonOrchestrator`, `HostAgent` ReAct loop, `IntentRouter`, `Planner`, CU tools | `orchestrator.rs`, `host_agent.rs`, `intent_router.rs` |
| `crates/son-runtime` | `HealthMonitor` (19 components), `SupervisionRegistry`, `CircuitBreakerRegistry`, `AdaptiveResourceGovernor`, `EventBus` | `health.rs`, `supervisor.rs`, `governor.rs` |
| `crates/son-security` | `IdentityManager`, `SessionManager`, `SecurityPolicyEngine`, HMAC `ApprovalManager`, `SecurityAuditLogger`, `Sanitizer` | `policy_engine.rs`, `approval.rs`, `audit.rs` |
| `crates/son-tools` | `DefensiveToolRegistry` (generation-cached Ollama schemas, arg validation), `WebClient` (SSRF guard), skill manifests | `registry.rs`, `web.rs`, `adapters.rs` |
| `crates/son-execution` | `ActionExecutor`, `ExecutionRouter` (Tier 1–4 hybrid routing), `ComputerUseRouter`, `E2BSandboxClient` | `router.rs`, `executor.rs`, `e2b.rs` |
| `crates/son-windows` | Win32 window/UWP PID resolution, UIA STA worker, `SendInput`, WinRT OCR, `SafeFilesystem`, allowlisted shell/process, monitoring | `window.rs`, `ui_automation.rs`, `filesystem.rs`, `process.rs` |
| `crates/son-memory` | L1 RAM ring + `history.jsonl`, L2 SQLite WAL (`son_structured.db`), L3 SQLite WAL + vector pool + Chroma read-only search | `manager.rs`, `structured.rs`, `vector.rs` |
| `crates/son-models` | Async `OllamaClient` (singleflight embeddings), NVML GPU telemetry, `ModelResourceManager` (8 GB VRAM residency) | `ollama.rs`, `resource_manager.rs`, `gpu.rs` |
| `crates/son-workflow` | Durable DAG `WorkflowEngine`, `WorkflowPlanner`, `PlanValidator`, SQLite checkpoints, crash recovery, HMAC step binding | `engine.rs`, `store.rs`, `validator.rs`, `recovery.rs` |
| `crates/son-automation` | DST-aware `AutomationScheduler`, `notify` FS/process/internal triggers, `AutonomyProfile`, WhatsApp confirmation flow | `engine.rs`, `scheduler.rs`, `triggers.rs`, `autonomy.rs` |
| `crates/son-browser` | Native CDP WebSocket `BrowserManager`, `Fetch.enable` SSRF/redirect defense, isolated profiles, download containment | `manager.rs`, `cdp.rs`, `policy.rs` |
| `crates/son-voice` | WASAPI capture, VAD, `System.Speech` EN + Whisper CLI hook, Piper neural TTS + SAPI fallback with barge-in | `manager.rs`, `audio.rs`, `stt.rs`, `tts.rs` |
| `crates/son-vision` | `qwen3-vl:8b` VQA, coordinate normalization (`CoordinateMapper`), `CameraManager` privacy lock | `manager.rs`, `coordinates.rs`, `privacy.rs` |
| `crates/son-ipc` | Length-prefixed Named Pipe server, Axum HTTP (`:8766`), WebSocket (`:8765`), `ProtocolDispatcher`, bundle export | `dispatcher.rs`, `named_pipe.rs`, `diagnostics.rs` |
| `crates/son-mcp` | `rmcp` MCP client lifecycle (stdio / Streamable HTTP / SSE) with sanitized env and schema depth caps | `manager.rs`, `lifecycle.rs` |
| `crates/son-telemetry` | Rolling tracing logs, `DiagnosticBuffer`, error classification, secret scrubbing | `lib.rs`, `diagnostics.rs` |

### B. C#/.NET 8 Desktop (`SON.Desktop` — 66 C# files + XAML design system + 57 xUnit tests)
- `SON.Desktop` implements a 3-zone WPF MVVM shell with Obsidian Dark / Porcelain Light themes, `NamedPipeIpcClient` (4-slot pooled pipe IPC with `SON_IPC_TOKEN` handshake), `BackendProcessManager` (bounded backend crash supervision), `NotificationCenterService`, `ModelsView`, `SystemHealthView`, `ChatView`, `WorkflowsView`, `AutomationView`, `ComputerUseView`, `BrowserSessionsView`, `VisionView`, `VoiceView`, `MemoryView`, `SecurityView`, `ActivityAndAuditView`, and `SettingsView`.

### C. Existing Integrations Evaluated for Python Eligibility

| Existing Integration | Current Implementation | Keep in Rust or Add Python Extension? | Rationale |
|---|---|---|---|
| **Ollama inference & embeddings** | `son-models` (`OllamaClient`, `ModelResourceManager`) | **Keep authoritative in Rust** | Rust already coalesces embeddings, enforces 8 GB VRAM residency, and avoids duplicate model loads; Python can offer *evaluation/benchmarking* tools without owning Ollama weights. |
| **Whisper & Piper Voice** | `son-voice` (`System.Speech`, Whisper CLI, Piper, WASAPI) | **Keep in Rust** | Low-latency native audio I/O and barge-in cancellation already work well without Python overhead. |
| **Native OCR & Screen VQA** | `son-windows` (`Windows.Media.Ocr`) + `son-vision` (`qwen3-vl:8b`) | **Keep in Rust** | WinRT OCR completes in ~23 ms; `son-vision` already grounds and constrains context for RTX 4060 8 GB. Add Python vision worker *only* if specialized CV pipelines are needed later. |
| **Office & PDF Document Processing** | `son-windows/src/filesystem.rs` only *creates* OOXML (`docx`/`xlsx`/`pptx`) via `zip`; **no PDF text/table extraction or rich DOCX parsing exists** | **Genuine Python Win (`document_worker`)** | Python ecosystem (`pypdf` / stdlib OOXML XML parser / `python-docx` / `openpyxl`) fills a real extraction, table parsing, metadata, and structured JSON gap while keeping write/storage authority in Rust. |
| **AI/ML Evaluation, Reranking & Data Pipelines** | Rust stores embeddings & exact cosine vectors (`son-memory`), but lacks TF-IDF/MMR reranking metrics, embedding clustering/evaluation, and CSV/tabular dataset profiling | **Genuine Python Win (`ai_ml_worker`)** | Python excels at specialized text/embedding evaluation, lightweight scikit-learn/numpy analytics, structured dataset schema inspection, and rapid ML prototyping without touching Ollama's GPU budget. |
| **Browser & Windows UIA** | `son-browser` (CDP) & `son-windows` (COM UIA) | **Keep in Rust** | Already native, fast, memory-safe, and tightly bound to `SecurityPolicyEngine`. |
| **Workflow & Security** | `son-workflow`, `son-security` | **Keep exclusively in Rust** | Single source of truth for HMAC approvals, audit logs, and checkpoints. |

---

## 2. Dependency Map & Subsystem Ownership

```text
SON.Desktop (C#/.NET 8)  ──[Named Pipe + Auth Token]──▶  son-ipc (ProtocolDispatcher)
                                                               │
                                                               ▼
                                                        son-core (SonOrchestrator)
                                   ┌───────────────┬───────────┴───────────────┬──────────────┐
                                   ▼               ▼                           ▼              ▼
                            son-workflow     son-security               son-tools       son-runtime
                         (DAG & Recovery)  (Policy & HMAC)        (DefensiveToolRegistry) (Health & Gov)
                                                   │                           │
                                                   └───────────┬───────────────┘
                                                               ▼
                                                        son-execution (ActionExecutor)
                                              ┌────────────────┴────────────────┐
                                              ▼                                 ▼
                                     Native / Windows / Browser        son-python-runtime
                                     (Rust & Win32/COM/CDP)            (Process & Job Guard)
                                                                                │
                                                                    [Length-Prefixed JSON]
                                                                    [via Stdin/Stdout Pipe]
                                                                                │
                                                                                ▼
                                                                    Python Workers (Isolated)
                                                                 (document_worker, ai_ml_worker)
```

---

## 3. Integration Risks & Mitigations

| Risk | Concrete Mitigation in V4.7 Design |
|---|---|
| **Python stdout noise (`print()`) corrupts JSON IPC** | Protocol frames use explicit 4-byte BE length + JSON magic header over `stdout` only after redirecting Python `logging` and `sys.stdout` prints away from the raw protocol file descriptor (`protocol.py` keeps the real `sys.stdout.buffer` handle privately and rebinds `sys.stdout = sys.stderr`). |
| **Parent environment secret leakage (`SON_IPC_TOKEN`, `E2B_API_KEY`, keys)** | Worker spawn uses `cmd.env_clear()` with an explicit minimal allowlist (`SYSTEMROOT`, `TEMP`, `TMP`, `PATH` scoped to venv, `PYTHONUNBUFFERED`, `PYTHONDONTWRITEBYTECODE`). |
| **Runaway worker RAM / orphaned child trees on RTX 4060 16 GB host** | `son-windows::job_object::WinJobObject` attaches `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, configurable `JobMemoryLimit` (default 512–1024 MiB), and `ActiveProcessLimit = 1` (blocks sub-shell spawning by default). |
| **Duplicating Ollama VRAM residency** | `ai_ml_worker` operates purely on text, vectors, and tabular data on CPU/bounded RAM unless explicitly granted GPU headroom by `ModelResourceManager`; zero duplicate LLM weights loaded. |
| **Archive bombs / path traversal in Document Worker** | Rust validates canonical paths against worker `allowed_roots` before dispatch; Python enforces `MAX_INPUT_BYTES`, `MAX_DECOMPRESSED_BYTES`, `MAX_FILES_IN_ARCHIVE`, zero `eval`/macro execution, and UTF-8 bounded output truncation. |
| **Mandatory Python breaking base SON users** | When no managed/configured Python is found, `python_runtime` reports `Unavailable` cleanly (`HealthMonitor`), native Rust tools keep working with zero startup prompts or auto-downloads. |

---

## 4. Migration Recommendations

1. **Add `crates/son-python-runtime`** strictly as a managed worker supervisor + length-prefixed stdin/stdout IPC host governed by `son-runtime::HealthMonitor`, `CircuitBreakerRegistry`, and `son-security::SecurityPolicyEngine`.
2. **Add `crates/son-windows/src/job_object.rs`** cleanly exposing RAII Windows Job Object process-tree & memory containment to safe Rust crates without relaxing `[workspace.lints.rust] unsafe_code = "forbid"`.
3. **Register `py.*` tools inside `DefensiveToolRegistry`** and add explicit allowlist + risk classification rules in `SecurityPolicyEngine`.
4. **Build `python/` with `uv`** (`pyproject.toml` + `uv.lock`), starting with standard-library-capable SDK (`workers/common/`) plus two real workers (`document_worker` and `ai_ml_worker`) + `template_worker` scaffold.
5. **Do NOT migrate** Voice, Vision/OCR, Workflow, Automation, Security, Browser CDP, or Memory out of Rust.
