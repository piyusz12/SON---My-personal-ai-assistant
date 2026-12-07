# SON V4.7 — Polyglot Architecture Design (Phase 2)

This document defines the runtime architecture, trust boundaries, protocol selection, and execution invariants for SON V4.7's multi-language platform (**Rust + Python + C#/.NET 8**, with optional C ABI extension hooks for future **C++**).

---

## 1. Unified System Topology

```text
                    SON WPF DESKTOP
                      C# / .NET 8
                           │
            Authenticated Named Pipe (JSON + U32 BE)
                           │
                           ▼
                     SON RUST CORE
        (apps/son-backend + son-ipc + son-core)
                           │
       ┌───────────────────┼───────────────────┐
       ▼                   ▼                   ▼
  Workflow Engine     Security Engine     Tool Registry
  (son-workflow)      (son-security)      (son-tools)
       │                   │                   │
       └───────────────────┼───────────────────┘
                           │
                    Execution Router
                (son-execution + Policy)
                           │
               ┌───────────┴───────────┐
               ▼                       ▼
        Native Rust Tools      Python Worker Host
     (Windows, CDP, Ollama,   (crates/son-python-runtime
       Voice, Vision, DB)      + son-windows::WinJobObject)
                                       │
                        Length-Prefixed Stdin/Stdout JSON
                                       │
                          ┌────────────┴────────────┐
                          ▼                         ▼
                   document_worker            ai_ml_worker
                (PDF/DOCX/CSV/Hash)    (Eval/Rerank/DataStats)
                          │                         │
                          └────────────┬────────────┘
                                       │
                        Structured Untrusted Result JSON
                                       │
                                       ▼
                        Rust Validation & Auditing
```

---

## 2. Ten Architectural Principles

1. **Rust is the system authority** — Security decisions, workflows, approvals, IPC tokens, and persistent databases remain 100% in Rust.
2. **Python is an isolated extension runtime** — Workers run as separate OS child processes started on demand and torn down after idle TTL or explicit stop.
3. **C# is the desktop presentation layer** — `SON.Desktop` presents Python runtime/worker controls exclusively through Rust IPC (`python.*`).
4. **C++ is optional and profiling-gated** — Introduced only behind a safe `extern "C"` ABI when a concrete native SDK or measured hotspot justifies it.
5. **Every integration uses a versioned contract** — Worker protocol uses `protocol_version = "1.0"` with strict request/response schemas and compatibility verification during worker handshake.
6. **All Python results are untrusted until validated by Rust** — Rust enforces response size limits (`max_output_bytes`), request ID/worker ID correlation, schema conformance, and path/secret scrubbing before returning outputs to `HostAgent` or `WorkflowEngine`.
7. **Python workers cannot directly authorize tools** — Workers only execute bounded registered operations; if an extension proposes follow-up actions, Rust must plan/validate/authorize them via `SecurityPolicyEngine`.
8. **Base SON operates cleanly without Python** — All core V3–V4.6 capabilities run identically when `python_runtime` is unavailable or disabled.
9. **No silent cloud fallback & no runtime `pip install`** — Missing dependencies fail deterministically (`DependencyMissing` / `WorkerUnavailable`) with clear diagnostic guidance.
10. **No duplicate subsystems** — `DefensiveToolRegistry`, `SecurityPolicyEngine`, `HealthMonitor`, `CircuitBreakerRegistry`, and `WorkflowEngine` remain singular across the platform.

---

## 3. Why Stdin/Stdout Length-Prefixed Framing Was Chosen Over Desktop Named Pipes for Workers

The WPF desktop already uses `\\.\pipe\son_desktop_ipc` with a global `SON_IPC_TOKEN`. Reusing that pipe architecture for Python child workers was evaluated and rejected for four engineering reasons:
1. **Least-privilege isolation:** Child workers inherit private anonymous kernel handles for `stdin`/`stdout`/`stderr` only — zero shared pipe namespace, zero token exposure (`SON_IPC_TOKEN` is stripped via `env_clear()`), and zero cross-worker spoofing risk.
2. **Instant OS crash detection:** Closing of the child's `stdout` pipe on crash delivers an immediate EOF to Rust's `BufReader`, eliminating polling delays.
3. **Channel hygiene:** `stdout` carries exclusively framed binary `[u32 BE payload_len][UTF-8 JSON]` frames; Python `logging`, warnings, and redirected `sys.stdout` prints go exclusively to `stderr` so accidental `print()` calls can never corrupt protocol framing.
4. **Clean Windows Job Object coupling:** Pairing `Command` + anonymous pipes with `WinJobObject` (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) ensures both handles and process trees terminate atomically on shutdown or backend crash.

---

## 4. Runtime & Worker State Machines

### Runtime Resolution Order
1. **SON-managed runtime:** `<root_dir>\python\.venv\Scripts\python.exe` or `<repo_root>\python\.venv\Scripts\python.exe` or `<install_dir>\python-runtime\python.exe` (when installed and validated against `>= 3.12, < 3.15`).
2. **Explicitly configured compatible Python:** `config.python.configured_executable` or `SON_PYTHON_EXE` env override (strictly verified version + stdlib baseline).
3. **Worker Unavailable:** Deterministic degraded/unavailable status (`python_runtime` in `HealthMonitor`); arbitrary `PATH` discovery is disabled unless explicitly opt-in via configuration.

### Worker Lifecycle States
`Discovered` → `Available` → `Starting` → `Ready` ⇄ `Busy` → `Stopping` → `Stopped` (or `Failed` → bounded backoff restart / `Disabled`).  
Duplicate startup of exclusive workers (`max_concurrency == 1`) is prevented by per-worker serialized startup locks and state guards.
