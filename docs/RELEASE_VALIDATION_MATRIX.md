# SON V3 — Release Validation Matrix

| Category | Check / Requirement | Status | Measured Evidence |
|---|---|---|---|
| **Code & Static Hygiene** | `cargo fmt --all -- --check`, `cargo check`, `cargo clippy -D warnings` | **PASS** | `0` formatting issues, `0` compiler/clippy warnings |
| **Rust Automated Tests** | `cargo test --workspace` | **PASS** | `68 passed, 0 failed, 0 ignored` (`16` crates + `11` suites) |
| **Desktop Automated Tests** | `dotnet build/test SON.sln -c Release` | **PASS** | `19 passed, 0 failed, 0 skipped` (`0` warnings) |
| **Staged Self-Contained Release** | `dist\SON-V3-Release\` (`scripts\package-release.ps1`) | **PASS** | Self-contained `.NET 8` + Rust `x64` (`0x8664`), `0` `.pdb`/`.db`/`.env` leaks |
| **Inno Setup 6 Installer Build** | `dist\SON-V3-Setup-x64.exe` (`ISCC.exe` 6.7.3) | **PASS** | `57,061,956` bytes, SHA-256 `A6B75F...0007F1`, `AppId` upgrade key, per-user `{localappdata}` |
| **Portable Distribution Live** | `dist\SON-V3-Portable-x64.zip` (`Launch-SON.ps1`/`.bat`) | **PASS** | `82,326,632` bytes; isolated `%LOCALAPPDATA%\SON-Portable`; HTTP `401` auth gate verified |
| **Backup & Restore Recovery** | `backup-user-data.ps1`, `restore-user-data.ps1` | **PASS** | `9/9` synthetic & adversarial tests passed (SHA-256, corrupt ZIP, locked rollback) |
| **Local Update & Rollback** | `apply-local-update.ps1` | **PASS** | `8/8` validation & failed-installer directory rollback tests passed |
| **Release Metadata & Checksums** | `release-manifest.json`, `SHA256SUMS.txt`, SBOM, `verify-release.ps1` | **PASS** | `491` checksums verified, `485` SBOM file hashes + `Cargo.lock` |
| **Fresh Install / Upgrade / Repair / Uninstall** | Live Inno Setup interactive install/uninstall lifecycle | **NOT RUN** | Requires clean Windows 11 VM / Sandbox (unavailable on host without modifying live profile) |
| **Code Signing** | Authenticode Publisher Certificate | **UNSIGNED** | `NotSigned` honestly recorded across manifest & setup executable |
| **Optional: Ollama / LLMs** | `llama3.2:latest`, `qwen3-vl:8b`, `nomic-embed-text:latest` | **EXTERNAL** | Installed separately on host; verified live (`qwen3-vl:8b` VQA `3.62s`) |
| **Optional: Hindi Whisper STT & TTS** | `whisper-cli.exe` + `ggml-medium.bin` / Hindi SAPI | **ENV-UNVERIFIED** | Native code & config ready; fails closed honestly (`MissingMultilingualModel`) |
| **Optional: E2B / External MCP** | `E2B_API_KEY` / third-party MCP endpoints | **ENV-UNVERIFIED** | Verified fail-closed + audit logged / deterministic test fixtures |
