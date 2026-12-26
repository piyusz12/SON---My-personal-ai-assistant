# SON V6.0 — Release Build & Packaging Audit Report

**Audit Date:** 2026-12-23  
**Repository:** `C:\AI\SON`  
**Git Branch:** `rustification` (all pre-existing uncommitted modifications and untracked docs preserved; zero resets, stashes, discards, commits, or pushes executed).  
**Verdict:** **BUILD PASSED / PACKAGING & DISTRIBUTION NOT YET SIGNED OFF** (see [RELEASE_BLOCKERS.md](file:///C:/AI/SON/docs/RELEASE_BLOCKERS.md)).

---

## 1. Repository & Process Preservation

- **Modified/untracked workspace state preserved verbatim:** 26 modified tracked files plus existing untracked `data/` WAL/SHM files, `memory/`, and `docs/HARDWARE_*.md`.
- **Host processes locking Release outputs before rebuild:**
  - `SON.Desktop.exe` (PID `1776`, path `C:\AI\SON\SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.exe`) — closed cleanly via `CloseMainWindow()`, falling back to `Stop-Process -Id 1776 -Force` because the shell uses tray-resident `ShutdownMode.OnExplicitShutdown`.
  - `son-backend.exe` (PID `16928`, path `C:\AI\SON\target\release\son-backend.exe`) — exited automatically with its parent Job Object when `SON.Desktop.exe` closed (zero orphan processes).
  - `ollama.exe` (PID `13512`) and `ollama app.exe` (PID `13108`) were left untouched and running.

---

## 2. Cargo Workspace Metadata

Discovered via `cargo metadata --manifest-path C:\AI\SON\Cargo.toml --no-deps --format-version 1`:
- **Total workspace crates:** `22`
- **Binary package(s):** `son-backend v3.0.0` (`[[bin]] name = "son-backend"`, path `apps/son-backend/src/main.rs`)
- **Optional Cargo features:** None across the entire workspace (`features=[]` on all 22 packages).
- **Release profile (`Cargo.toml`):** `opt-level = 3`, `lto = "thin"`, `codegen-units = 1`, `strip = "debuginfo"`.
- **Workspace lints:** `unsafe_code = "forbid"`, `clippy::unwrap_used = "warn"`, `clippy::expect_used = "warn"`, `clippy::panic = "warn"`.

---

## 3. Release Build & Static Analysis Status

| Stage | Command | Result | Duration | Notes |
|---|---|---|---|---|
| WPF Release Build | `dotnet build SON.Desktop\SON.Desktop.csproj -c Release --no-restore` | **PASS** (`0` warnings, `0` errors) | `0.71s` | Outputs in `SON.Desktop\bin\Release\net8.0-windows\` |
| WPF Release Tests | `dotnet test SON.Desktop.Tests\SON.Desktop.Tests.csproj -c Release --no-restore` | **PASS** (`88/88`, `0` failed, `0` skipped) | `3s` | Full suite green in Release configuration |
| Rust Release Build | `cargo build --workspace --release` | **PASS** | `4m 18s` | Built `son-backend.exe` and all 22 workspace crates |
| Rust Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | **PASS** (`0` warnings) | `3.14s` | Clean across all targets including tests/examples |
| Fresh Backend Config Boot | `target\release\son-backend.exe --root-dir <temp> --check-config` | **PASS** (exit `0`) | `< 1s` | `main_model: "qwen3.5:4b"`, `ollama_host: "http://localhost:11434"`, `status: "valid"` |

---

## 4. Exact Locations, Hashes & Code-Signing Status of Newly Built Release Binaries

| Artifact | Path | Size (bytes) | Last Modified (local) | SHA-256 | Authenticode Status |
|---|---|---|---|---|---|
| Rust Backend (`son-backend`) | [son-backend.exe](file:///C:/AI/SON/target/release/son-backend.exe) | `35,933,184` | `2026-12-23 01:35:50` | `4cd3e3d6a50b739c6f9c99c2883c4fe0a5a358b0f5dec740123dbba3d14ff6b3` | **`NotSigned`** |
| WPF Desktop Launcher | [SON.Desktop.exe](file:///C:/AI/SON/SON.Desktop/bin/Release/net8.0-windows/SON.Desktop.exe) | `284,160` | `2026-12-23 01:29:53` | `fcdac3278003d068ed21d5dc717b9e8e7d3d0d4678f513a27cb42007f3a666eb` | **`NotSigned`** |
| WPF Desktop Assembly | [SON.Desktop.dll](file:///C:/AI/SON/SON.Desktop/bin/Release/net8.0-windows/SON.Desktop.dll) | `1,873,920` | `2026-12-23 01:29:53` | `f592c5c14a35d69753769c5d0db893a5ea075e1c0d1573d085894aa76fb6cb03` | **`NotSigned`** |

### WPF Output Directory Dependencies (`SON.Desktop\bin\Release\net8.0-windows\`)
- `CommunityToolkit.Mvvm.dll` (`146,760` bytes)
- `Microsoft.Extensions.DependencyInjection.dll` (`94,504` bytes)
- `Microsoft.Extensions.DependencyInjection.Abstractions.dll` (`64,848` bytes)
- `SON.Desktop.deps.json` (`2,642` bytes)
- `SON.Desktop.runtimeconfig.json` (`681` bytes) — confirms `TieredCompilation: true`, `TieredCompilation.QuickJitForLoops: true`, `TieredPGO: true`, and notes `System.Runtime.Serialization.EnableUnsafeBinaryFormatterSerialization: true`.
- `SON.Desktop.pdb` (`599,620` bytes) — present in build output (`bin\Release`); `scripts/package-v6.ps1` strips `*.pdb` during `dotnet publish -p:DebugType=None -p:DebugSymbols=false`.
- Note: `bin\Release\net8.0-windows\` is a **framework-dependent** build (requires .NET 8 Desktop Runtime); `scripts/package-v6.ps1` produces the **self-contained** `win-x64` published bundle.

---

## 5. Existing `dist\` Packaging Validation (Existing Artifacts NOT Overwritten)

Existing release directories (`SON-V3-Release`, `SON-V5-Release`, `SON-V5.1-Release`, `SON-V6.0-Release`) were preserved untouched and audited read-only:

| Check | Result | Detail |
|---|---|---|
| `verify-release.ps1 -ReleaseVersion V3` | **PASS** (exit `0`) | All V3 checksums, manifest, and leak checks passed; V3 binary reports legacy `main_model: "llama3.2:latest"`. |
| `verify-release.ps1 -ReleaseVersion V6` | **FAIL** (exit `1`) | Failed leak check: `Disallowed dev/data files in release package (C:\AI\SON\dist\SON-V6.0-Release): SON.Desktop.pdb`. |
| `dist\SON-V6.0-Release` freshness | **STALE** | Staged `2026-12-09 01:16:55` (before `package-v6.ps1` was updated at `2026-12-09 19:24:43`, and before V6 hardware optimization & integration fixes). `son-backend.exe --check-config` returns `main_model: "llama3.2:latest"`. |
| `dist\SON-V6.0-Release` signing | **`NotSigned`** | Both `SON.Desktop.exe` and `son-backend.exe` are unsigned. |
| `dist\SON-V6.0-Release\templates\` | **Present** | Contains `config/{contacts,mcp_servers,routines}.json` and 7 skill directories (`docker`, `files`, `git`, `monitoring`, `terminal`, `vscode`, `windows`). |
| `dist\SON-V6.0-Release\python\` | **Partial (scripts only)** | Contains `pyproject.toml`, `uv.lock`, `README.md`, `schemas/`, `workers/`, and `scripts/` — **does not** bundle a CPython binary or `.venv`, although `sbom_v6.json` describes it as `"python/ (CPython uv runtime)"`. |
| Inno Setup 6 (`ISCC.exe`) | **Installed locally** | Found at `%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe` (not on `PATH`); `scripts/package-v6.ps1` hardcodes `C:\Users\piyush\AppData\Local\Programs\Inno Setup 6\ISCC.exe`. |
| Data preservation (`SON_V6.iss`, `SonPaths.cs`) | **Verified by code inspection** | `%LOCALAPPDATA%\SON\{data,memory,profiles,global,logs,screenshots}` marked `uninsneveruninstall`; config/skill templates copied `onlyifdoesntexist`; `SonPaths.DataRoot` honors `SON_ROOT_DIR` cleanly. |
