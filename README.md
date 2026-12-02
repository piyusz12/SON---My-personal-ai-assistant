# SON — Local-First Autonomous Windows AI Companion

SON is a local-first Windows 11 AI assistant built on a **100% native Rust backend** (`18` workspace members delivering `son-backend.exe`) paired with a **C# .NET 8 WPF desktop application** (`SON.Desktop`).

## Project Structure
- `apps/son-backend/` — Authoritative Rust runtime binary (`son-backend.exe`), ordered startup/shutdown, supervised background workers
- `crates/` — Modular Rust workspace crates (`son-config`, `son-telemetry`, `son-runtime`, `son-security`, `son-windows`, `son-browser`, `son-tools`, `son-execution`, `son-memory`, `son-models`, `son-mcp`, `son-voice`, `son-vision`, `son-automation`, `son-workflow`, `son-core`, `son-ipc`)
- `SON.Desktop/` & `SON.Desktop.Tests/` — C# .NET 8 WPF desktop application and xUnit suite (`13` workspaces including Workflows, Automation Center, Settings, Security, and System Health)
- `tests/` — Workspace integration tests (security, memory, voice, vision, GUI, MCP, migration, recovery)
- `config/`, `skills/`, `data/`, `memory/` — Local user configuration templates, skill manifests, settings, and persistent SQLite WAL stores
- `installer/` & `scripts/` — Windows Inno Setup definition (`SON.iss`) and release packaging/backup PowerShell tooling
- `docs/` — Architecture, performance, reliability, and setup documentation ([docs/INDEX.md](file:///C:/AI/SON/docs/INDEX.md))

## Key Capabilities
- **Autonomous Durable Workflows (`son-workflow`)**: Multi-step DAG planning, validation, HMAC single-use approvals, idempotent retries, and crash recovery.
- **Browser & Multi-App Computer Use (`son-browser`, `son-windows`, `son-execution`)**: Native Chromium CDP isolation, SSRF protection, prompt-injection fencing, COM STA UI Automation, and hybrid tiered execution.
- **Persistent Background Scheduler (`son-automation`)**: DST-aware calendar/interval triggers, `notify` filesystem watchers, process monitors, and event-driven idle backoff.
- **Adaptive Resource Governor (`son-runtime`, `son-models`)**: `Auto`/`Balanced`/`Performance`/`BatterySaver` policy modes, RTX 4060 8 GB VRAM coordination, singleflight model loading, and idle WAL maintenance.
- **Self-Healing Runtime & Observability (`son-telemetry`, `SON.Desktop`)**: 19-component liveness/readiness/capability health model, circuit breakers (`Closed`/`Open`/`HalfOpen`), bounded supervised restarts, redacted diagnostics ring buffer, and user-approved ZIP support bundles.

## Quick Start
```powershell
# Build Rust release backend (produces target\release\son-backend.exe)
cargo build --workspace --release

# Start WPF Desktop UI (automatically manages son-backend.exe via Named Pipe IPC)
.\SON.bat
# Or run interactive CLI directly:
.\target\release\son-backend.exe --cli
```

## Verification
```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace -j 2 -- --test-threads=1
dotnet test SON.sln -c Release --nologo
```

For full documentation navigation, see [docs/INDEX.md](file:///C:/AI/SON/docs/INDEX.md).
