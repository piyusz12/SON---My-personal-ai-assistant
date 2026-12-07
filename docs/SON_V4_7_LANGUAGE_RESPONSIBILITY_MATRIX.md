# SON V4.7 — Official Language Responsibility Matrix (Phase 1)

This matrix defines the permanent engineering boundaries across **Rust**, **Python**, **C#/.NET 8**, and **C++** in `C:\AI\SON`. Every new subsystem must obey these ownership boundaries so SON never duplicates security, workflow state, memory persistence, or inference coordination across languages.

---

## 1. Master Ownership Matrix

| Capability Area | Primary Owner | Secondary / Helper | Explicitly Forbidden Ownership |
|---|---|---|---|
| **Backend Boot, Config & Supervision** | **Rust** (`son-backend`, `son-config`, `son-runtime`) | None | Python or C# spawning unmonitored daemons or owning health truth |
| **Authentication, Policy & HMAC Approvals** | **Rust** (`son-security`) | None | Python or C# granting approvals, bypassing `SecurityPolicyEngine`, or handling `SON_IPC_TOKEN` / HMAC secrets |
| **Orchestration, ReAct Loop & Tool Registry** | **Rust** (`son-core`, `son-tools`, `son-execution`) | Python workers (bound handlers for `py.*` tools) | Python registering dynamic tools, constructing shell commands, or executing model-generated Python |
| **Durable Workflows & Recovery** | **Rust** (`son-workflow`) | Python workers (execute pure/bounded step ops) | Python writing workflow SQLite state or re-running unknown side-effect steps |
| **Background Scheduler & Event Triggers** | **Rust** (`son-automation`) | Python workers (optional step tasks) | Python owning background cron/scheduler daemons |
| **Persistent Memory (L1/L2/L3 SQLite)** | **Rust** (`son-memory`) | Python (`ai_ml_worker` scores/reranks chunks passed in memory) | Python opening `son_structured.db`, `son_vectors.db`, `son_workflows.db`, or `son_automations.db` directly |
| **Local LLM & Vision Inference (Ollama + VRAM)** | **Rust** (`son-models`, `son-vision`) | Python (`ai_ml_worker` eval/metrics without loading duplicate LLM weights) | Python launching competing local LLM runtimes in VRAM without `ModelResourceManager` coordination |
| **Windows OS, UIA, Input, Browser CDP & Voice** | **Rust** (`son-windows`, `son-browser`, `son-voice`) | C# (`ScreenCaptureService` preview, WPF tray/window chrome) | Python performing Win32 `SendInput`, registry edits, arbitrary filesystem traversal, or CDP control |
| **Document Parsing, Table & Metadata Extraction** | **Python** (`document_worker`) | Rust (pre-validates paths, size caps, and outputs) | Python writing outside explicitly authorized output directories |
| **Specialized ML Analytics, Reranking & Data Pipelines** | **Python** (`ai_ml_worker`) | Rust (`DefensiveToolRegistry` + `ExecutionRouter`) | Python mutating system state, exfiltrating telemetry, or bypassing `network_allowed` |
| **Desktop Presentation, MVVM & User Approvals UI** | **C# / .NET 8 WPF** (`SON.Desktop`) | Rust IPC (`son-ipc`) | C# embedding backend business logic, SQLite queries, or launching raw `python.exe` directly |
| **Specialized Native Performance / C SDK Bridges** | **C++** (Optional, profiling-gated only) | Rust FFI (`son-windows` / dedicated C ABI wrapper) | Creating C++ modules without a measured bottleneck or duplicating Rust logic |

---

## 2. Language-by-Language Rules

### A. Rust — SON Core Platform (System Authority)
- Owns process lifecycle, authentication, IPC transport (`NamedPipe` + `HTTP` + `WebSocket`), `SecurityPolicyEngine`, `ApprovalManager`, `DefensiveToolRegistry`, `ActionExecutor`, `WorkflowEngine`, `AutomationEngine`, `MemoryManager`, `ModelResourceManager`, `AdaptiveResourceGovernor`, `HealthMonitor`, `CircuitBreakerRegistry`, and `PythonWorkerHost` (`son-python-runtime`).
- All outputs returned by Python workers are **untrusted input** until schema-checked, size-bounded, and secret-redacted by Rust.

### B. Python — Isolated AI/ML & Document Extension Runtime
- Treated as an **on-demand, manifest-governed worker pool** (`python/workers/`).
- Permitted domains:
  1. **Document processing:** PDF/DOCX/CSV/JSON extraction, structure & table parsing, content hashing, bounded extractive summarization.
  2. **AI/ML utilities & analytics:** MMR / cosine / BM25-hybrid text reranking & scoring, dataset/CSV statistical profiling, embedding similarity evaluation, lightweight local ML pipelines within CPU/RAM budgets.
  3. **Research & SDK templates:** Opt-in experimental worker templates isolated behind manifests and optional `uv` dependency groups.
- Zero ambient authority: receives sanitized arguments and validated path scopes; must fail closed when dependencies or permissions are missing.

### C. C# / .NET 8 — Windows Desktop Presentation
- Remains native WPF MVVM (`SON.Desktop`).
- Displays Python runtime readiness, worker status, resource usage, restart counts, diagnostics, and Start/Stop/Enable/Disable/Inspect controls strictly over authenticated Rust Named Pipe IPC (`python.*` actions).
- Never prompts blocking modals on startup when optional Python extensions are absent.

### D. C++ — Optional Native Extensions (Not Currently Required)
- No C++ module is added in V4.7 because all current hot paths (Win32 Job Objects, NVML GPU polling, WASAPI audio, WinRT OCR, SQLite cosine search, UIA STA worker) are already served natively by Rust crates (`windows`, `nvml-wrapper`, `cpal`, `rusqlite`) and Python (`numpy`, `pypdf`).
- Admission criteria for any future C++ extension:
  1. Measured CPU/latency bottleneck verified by benchmark/profile where Rust cannot match native SDK availability.
  2. Narrow, documented `extern "C"` ABI boundary (`repr(C)`, explicit buffer lengths, zero unwinding across FFI).
  3. Out-of-process or crash-contained execution when wrapping third-party vendor SDKs.
