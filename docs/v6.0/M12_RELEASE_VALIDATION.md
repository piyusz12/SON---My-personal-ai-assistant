# Milestone 12 — Release Validation (`M12_RELEASE_VALIDATION`)

**Status:** Packaged & Validated (Unsigned Dev Distribution)  
**Scripts:** [package-v6.ps1](file:///C:/AI/SON/scripts/package-v6.ps1), [SON_V6.iss](file:///C:/AI/SON/installer/SON_V6.iss)

## Completed Release Engineering Tasks

1. **Multi-Target Clean Build & Packaging**
   - Compiled release Rust workspace (`cargo build --workspace --release --bin son-backend`) with zero warnings.
   - Published self-contained `.NET 8.0-windows` `win-x64` WPF application into `C:\AI\SON\dist\SON-V6.0-Release` alongside bundled Python worker sources, skill templates, and SBOM (`sbom_v6.json`).
   - Packaged portable archive (`SON-V6.0-Portable-x64.zip`) and Inno Setup 6.7.3 Windows installer (`SON-V6.0-Setup-x64.exe`).
   - Computed SHA-256 verification ledger (`C:\AI\SON\dist\SON-V6.0-SHA256SUMS.txt`).

2. **Visual & Shutdown UI Validation**
   - Ran end-to-end WPF Visual QA (`--visual-qa-dir=...`) over `SON.Desktop.exe` inside the staged `SON-V6.0-Release` folder.
   - Inspected rendered Obsidian Dark (`1366x840`), Porcelain Light (`1366x840`), and Compact (`1280x720`) screenshots, catching and resolving sidebar reachability (`My Work`, `Goals & Projects`), unlabeled form inputs, and a UI-thread exit deadlock in `BackendProcessManager.Dispose()`.
   - Re-verified clean exit (`ExitCode=0`, 33 PNGs captured in `19.435s`).

3. **Artifact Continuity**
   - Confirmed existing `SON-V3-*`, `SON-V5-*`, and `SON-V5.1-*` release packages in `C:\AI\SON\dist\` remain byte-for-byte intact.
