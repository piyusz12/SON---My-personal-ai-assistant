# SON Initial Codebase Audit (Phase 0)

- **Repository:** `C:\AI\SON`
- **Git Branch & Base Commit:** `rustification` at `23c7f0b` (`feat(v6.0): implement unified coworker agent engine, durable runtime, memory/goals, scoped connectors, WPF workspaces & release validation`)
- **Working Tree at Audit Start:** 40 modified files preserved intact (`SON.Desktop/`, `crates/son-*`), untracked QA docs/tests added strictly cleanly without modifying V3/V5/V5.1/V6.0 release archives.
- **Target Hardware Inspected:** AMD Ryzen 7 7840HS-class CPU (16 logical CPUs, ~15.3 GB usable RAM), NVIDIA GeForce RTX 4060 Laptop GPU (8188 MiB VRAM), Windows 11 x64, active Ollama (`llama3.2:latest`, `qwen3-vl:8b`, `qwen2.5-coder:7b`, `deepseek-r1:8b`, `nomic-embed-text:latest`, `Qwen3:8b`, `llama3.1:latest`, `llama3.2-vision:latest`, `whisper-large-v2:latest`).

## Technology Inventory

| Layer | Implementation | Location | Classification |
|---|---|---|---|
| **Rust Core Backend** | 22-crate Cargo workspace (`2021` edition, `unsafe_code = "forbid"`) + `son-backend` binary | `Cargo.toml`, `crates/*`, `apps/son-backend` | **Working** |
| **WPF Desktop UI** | .NET 8 (`net8.0-windows`) WPF + MVVM (`CommunityToolkit.Mvvm` 8.4.2, `Microsoft.Extensions.DependencyInjection`), Obsidian/Porcelain themes + `SON.Desktop.Tests` (xUnit) | `SON.Desktop/`, `SON.Desktop.Tests/` | **Working** |
| **Python AI/ML Runtime** | Isolated `uv` workspace (`Python 3.14.3`, stdio framed JSON-RPC v1.0, `document_worker`, `ai_ml_worker`, `template_worker`) supervised by `son-python-runtime` | `python/`, `crates/son-python-runtime/` | **Working** |
| **C++ Extensions** | None present (Windows native APIs consumed safely via `windows` crate `0.101` & .NET WPF) | N/A | **Not Applicable (Optional)** |
| **Packaging & Installers** | Inno Setup 6 (`SON.iss`, `SON_V5.iss`, `SON_V6.iss`) + PowerShell staging/checksum/backup/restore scripts | `installer/`, `scripts/`, `dist/` | **Partially Working** (V6 pre-built stage contained `SON.Desktop.pdb` & stale metadata until fixed in scripts) |

## Subsystem Audit Matrix

| Subsystem | Location | Status | Key Findings |
|---|---|---|---|
| Configuration & Env Overrides | `crates/son-config` | **Working** | Enforces secret rejection in `son.toml`, 95% GPU/VRAM safety caps, loopback WS & local `\\.\pipe\` namespace. |
| Telemetry & Diagnostics | `crates/son-telemetry` | **Working** | Structured diagnostic ring buffer, secret redaction, redacted ZIP bundle export (`diagnostics.preview_bundle` / `export_bundle`). |
| Core Orchestrator & Agent Engine | `crates/son-core` | **Working** | 9-stage agent loop, `IntentRouter`, `PolicyMediator`, `AgentLoopGuard`, `OutcomeVerifier`, `SkillsManager` static checks, five-layer prompts. |
| Runtime Supervisor & Governor | `crates/son-runtime` | **Working** | `ResourceGovernor`, `CircuitBreakerRegistry`, `HealthMonitor`, SQLite WAL `lease_store` for durable posture tracking. |
| Security Policy, Auth & Audit | `crates/son-security` | **Working** | Fail-closed `SecurityPolicyEngine`, HMAC approvals, append-only JSONL audit logger with secret scrubbing. |
| Windows Automation & Vault | `crates/son-windows` | **Working** | UIA STA worker, `DpapiSecretVault` (`CryptProtectData`/`CryptUnprotectData`), `WinJobObject` shell confinement. |
| Browser Automation | `crates/son-browser` | **Working** | Chromium CDP isolation, `Fetch.enable` interceptor, exact `host[:port]` credential binding, HTTPS default & IPv6 SSRF blocking. |
| Tool Registry & Execution | `crates/son-tools`, `crates/son-execution` | **Working** | 3-tier execution, SSRF-hardened web fetch (`Policy::none()` + per-hop checks), redacted outcomes. |
| Memory, Vector, Projects & Goals | `crates/son-memory` | **Working** | SQLite WAL + `busy_timeout = 5000` + `PRAGMA foreign_keys = ON`; batch milestone loading in `goals.rs`. |
| Model Residency & Privacy | `crates/son-models` | **Working** | Task-aware context sizing & adaptive VRAM residency tracking. |
| MCP Supervisor | `crates/son-mcp` | **Working** | Clean disconnect on reconnect, Job Object cleanup on failed probe. |
| Voice & Vision Pipelines | `crates/son-voice`, `crates/son-vision` | **Working** | Whisper/System.Speech/Piper discovery & OCR caching; explicit refusal on budget/quota silent fallback. |
| Workflows & Background Automation | `crates/son-workflow`, `crates/son-automation` | **Working** | Cycle-checked DAGs, `WorkflowState` transition matrix, `taint`-guarded templates, idempotent scheduler dequeue. |
| Profiles, Providers & Connectors | `crates/son-profiles`, `crates/son-providers`, `crates/son-connectors` | **Working** | Multi-profile physical storage separation, genuine SSE streaming across OpenAI/Anthropic/Gemini/Ollama, loopback PKCE OAuth, bound ledger. |
| IPC Server (`NamedPipe`, `WS`, `HTTP`) | `crates/son-ipc` | **Working** | Constant-time `SON_IPC_TOKEN` handshake (`auth_token`), 32-client semaphore, 4-slot pooled WPF client. |
| WPF Desktop Presentation | `SON.Desktop` | **Working** | Responsive Obsidian/Porcelain UI; fixed isolated `SON_ROOT_DIR` legacy-seeding leak, hardcoded hardware string, version badges (`V6.0`), health card title, Chat empty-state overlap, and empty states. |
