# SON V3 — Dependency Map

See [docs/DEPENDENCY_MIGRATION_REPORT.md](docs/DEPENDENCY_MIGRATION_REPORT.md) and root `Cargo.toml`.

## Key Rust Crates Used
- Async runtime & IPC: `tokio`, `tokio-util`, `axum`, `tokio-tungstenite`, `futures-util`
- Windows & hardware: `windows` (`0.101`), `sysinfo` (`0.40`), `nvml-wrapper` (`0.13`), `cpal` (`0.18`)
- Data & documents: `rusqlite` (`0.43` `bundled`), `lru`, `zip` (`9.9`), `image` (`0.25`), `walkdir`
- Networking & MCP: `reqwest` (`0.13` `rustls`), `scraper`, `url`, `rmcp` (`3.12`)
- Security & CLI: `sha2`, `hmac`, `subtle`, `regex`, `clap`, `tracing`, `tracing-subscriber`
- Desktop UI: `.NET 8.0` WPF (`CommunityToolkit.Mvvm`, `SON.Desktop.csproj`)
