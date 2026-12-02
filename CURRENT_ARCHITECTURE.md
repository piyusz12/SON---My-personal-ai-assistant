# SON V3 — Current Architecture

See [docs/RUST_ARCHITECTURE.md](docs/RUST_ARCHITECTURE.md) and [docs/RUSTIFICATION_REPORT.md](docs/RUSTIFICATION_REPORT.md).

## Runtime Ownership
- **Backend Runtime (`apps/son-backend`, `crates/*`)**: 100% Rust (`71` files, `13,131` LOC), delivering `target/release/son-backend.exe` (`19,210,240` bytes).
- **Desktop Presentation (`SON.Desktop`)**: C# .NET 8 WPF (`56` files, `8,898` LOC) acting strictly as a thin MVVM presentation layer communicating over `\\.\pipe\son_desktop_ipc`.
- **First-Party Python / C++ Backend Code**: `0` files (`0` LOC); retired cleanly on branch `rustification`.

## Core Crates
`son-config`, `son-telemetry`, `son-runtime`, `son-security`, `son-windows`, `son-tools`, `son-execution`, `son-memory`, `son-models`, `son-mcp`, `son-voice`, `son-vision`, `son-automation`, `son-core`, `son-ipc`, `son-backend`.
