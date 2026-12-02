# SON V3 — Native Rust & WPF Personal AI Computer Assistant

SON V3 is a local-first Windows 11 AI assistant built on a **100% Rust native backend** (`16` workspace crates + `son-backend.exe`) paired with a **C# .NET 8 WPF desktop application** (`SON.Desktop`).

## Key Capabilities
- **Unified HostAgent Orchestration (`crates/son-core`)**: Single control plane serving Desktop WPF, interactive CLI (`--cli`, `--prompt`), WebSocket companions, Voice, and WhatsApp Drafts.
- **Native Windows 11 OS Spine (`crates/son-windows`)**: Direct Win32 window management, allowlisted process launching/closing, controlled zero-shell CLI runner, Windows UI Automation (COM `IUIAutomation`), GDI screen capture, and native pure-Rust OpenXML generators (`.docx`, `.xlsx`, `.pptx`).
- **Four-Tier Hybrid Execution Router (`crates/son-execution`)**: Deterministic Tier 1 Native -> Tier 2 Controlled Shell -> Tier 3 UIA -> Tier 4 Visual fallback (`route_hybrid` falling back strictly on non-mutating `ElementNotFound`) plus fail-closed `E2BSandboxClient` (`allow_host_fallback=false`).
- **Zero-Trust Security (`crates/son-security`)**: `#![forbid(unsafe_code)]` outside `son-windows`, HMAC-SHA256 single-use approval tickets, constant-time `SON_IPC_TOKEN` Named Pipe handshake, SSRF blocking, and tamper-evident `logs/security_audit.jsonl`.
- **Three-Layer Memory & Local Models (`crates/son-memory`, `crates/son-models`)**: L1 RAM working memory, L2 `rusqlite` WAL persistence (`memory/son_structured.db`), L3 cosine vector store + read-only `chroma.sqlite3` compatibility, async Ollama client, and direct RTX 4060 NVML telemetry (`<= 95%` cap).
- **MCP Integration (`crates/son-mcp`)**: `rmcp` v3.12 stdio (sanitized environment), Streamable HTTP, and SSE client bridging external tools through `DefensiveToolRegistry`.

## Quick Start
```powershell
# Build Rust release backend (produces target\release\son-backend.exe)
cargo build --workspace --release

# Build & run WPF Desktop UI (automatically launches son-backend.exe via Named Pipe IPC)
.\SON.bat
# Or run interactive CLI directly:
.\target\release\son-backend.exe --cli
```

## Verification
```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
dotnet test SON.sln -c Release
```

For full migration details, see [docs/RUSTIFICATION_REPORT.md](docs/RUSTIFICATION_REPORT.md) and [docs/RUST_ARCHITECTURE.md](docs/RUST_ARCHITECTURE.md).
