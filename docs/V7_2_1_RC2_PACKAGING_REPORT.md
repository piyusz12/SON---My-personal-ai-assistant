# SON V7.2.1 — Release Candidate RC2 Packaging Report

**Date:** 2026-12-26  
**Repository:** `C:\AI\SON` (`rustification` @ `5a32aad`)  
**RC2 Staging Directory:** `C:\AI\SON\rc-staging\SON-V7.2-RC2\`  
**Preserved RC1 Directory:** `C:\AI\SON\rc-staging\SON-V7.2-RC1\` *(unchanged)*  
**Status:** **Controlled Unsigned Local Release Candidate (`SON-V7.2-RC2`)** — **NOT code-signed and NOT production-certified.**

## 1. Package Summary & Comparison Against RC1

| Metric | `SON-V7.2-RC1` (Preserved) | `SON-V7.2-RC2` (Clean) |
|---|---:|---:|
| Total files on disk (incl. manifest) | `960` | **`513`** (`512` checksummed + `SHA256SUMS.txt`) |
| Total size on disk | `361.34 MB` | **`197.47 MB`** (`163.87 MB` smaller) |
| `*.pdb` debug symbol files | `1` (`desktop\win-x64\SON.Desktop.pdb`, `577,996` B) | **`0`** |
| Duplicate `win-x64\` / `publish\` trees | Present (mixed framework-dependent + stale Dec 1 `win-x64\`) | **Eliminated** (single fresh self-contained publish) |
| Side-by-side backend discovery | Nested (`backend\son-backend.exe` vs `desktop\SON.Desktop.exe`) | **Root side-by-side** (`son-backend.exe` beside `SON.Desktop.exe`, matching `BackendProcessManager.cs:237` and `resolve_workers_root`) |
| Personal / test config files | Empty `config\` | Sanitized `templates\config\routines.json` only (`contacts.json` and test `mcp_servers.json` excluded) |
| Checksum coverage | `3` binaries only | **`512 / 512` distributable files (`100%`)** |
| Authenticode status | `NotSigned` | **`NotSigned`** |

### RC1 Root Cause Found & Fixed in RC2
1. **Stale nested publish tree:** RC1 copied `SON.Desktop\bin\Release\net8.0-windows\`, inadvertently bundling both the Dec 26 framework-dependent build (`SON.Desktop.dll` `1,997,312` B) and a stale Dec 1 `win-x64\` publish folder containing `SON.Desktop.pdb` (`577,996` B).
2. **Clean RC2 publish:** After restoring `win-x64` packages, RC2 was published directly via:
   ```powershell
   dotnet publish C:\AI\SON\SON.Desktop\SON.Desktop.csproj -c Release -r win-x64 `
     --self-contained true -p:PublishSingleFile=false -p:DebugType=None -p:DebugSymbols=false `
     --no-restore -o C:\AI\SON\rc-staging\SON-V7.2-RC2
   ```
3. **Development PDBs preserved:** `C:\AI\SON\SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.pdb` (`646,664` B) remains intact for developer debugging.
4. **RC1 byte-size audit note:** Actual disk size of `RC1\backend\son-backend.exe` is **`36,583,936` bytes** (identical SHA-256 `30CC86FC496FB964D73879292294D898EDD64C8AD511D40D077332FC276B510A` as RC2 and `target\release\son-backend.exe`). The earlier V7.2 doc printed `36,583,424`, a minor `512`-byte transcription typo.

## 2. Included Contents

- **Rust Backend:** `son-backend.exe` (`36,583,936` B, `x86_64-pc-windows-msvc` Release, `NotSigned`).
- **WPF Desktop (.NET 8 self-contained `win-x64`):** `SON.Desktop.exe` (`284,160` B), `SON.Desktop.dll` (built with `DebugType=None` / `DebugSymbols=false`), `SON.Desktop.deps.json`, `SON.Desktop.runtimeconfig.json`, satellite resources, and .NET 8 runtime assemblies.
- **Python Worker Assets:** `python/` (`pyproject.toml`, `uv.lock`, `README.md`, `schemas/`, `workers/`, `scripts/`).
- **Templates:** `templates/skills/` (`7` declarative skills: `docker`, `files`, `git`, `monitoring`, `terminal`, `vscode`, `windows`) and `templates/config/routines.json`.
- **Metadata & Manifest:** `rc-metadata.json` and `SHA256SUMS.txt`.

> **Assembly Version Note:** `SON.Desktop.csproj` retains `<Version>6.0.0</Version>` / `<AssemblyVersion>6.0.0.0</AssemblyVersion>` intentionally because RC2 is a packaging-only milestone with zero product source edits.

## 3. Excluded Items & Supply-Chain Leak Audit

Automated extension and directory scans against `C:\AI\SON\rc-staging\SON-V7.2-RC2\` returned **`LEAK_COUNT=0`** and **`BAD_DIR_COUNT=0`**:

- `0` `*.pdb` files (debug symbols excluded)
- `0` `*.db`, `*.sqlite`, `*.sqlite3`, `*.jsonl`, `*.log`, `*.tmp`, `*.bak`, `*.pyc` files
- `0` `*.env`, `*.key`, `*.pem`, `*.pfx`, `*.token` files
- `0` `data/`, `memory/`, `logs/`, `browser_profiles/`, `downloads/` directories
- `0` `python/.venv`, `__pycache__`, `.pytest_cache`, `.ruff_cache` directories
- `0` local Ollama model weights bundled
- `config/contacts.json` excluded (contains personal contact schema fields: `display_name`, `phone_number`, `aliases`, `notes`)
- `config/mcp_servers.json` excluded (contains developer test server entry `integration-srv`)

## 4. Runtime Configuration Defaults

- **Ollama endpoint:** `http://localhost:11434` (`main=qwen3.5:4b`, `coding=mimo-v2.6`, `planner=Qwen3:8b`, `vision=qwen3-vl:8b`, `embed=nomic-embed-text:latest`).
- **IPC transport:** Named Pipe `\\.\pipe\son_desktop_ipc` (fail-closed token handshake required before all RPCs).
- **Data / Logs / Memory isolation:** Controlled via `SON_ROOT_DIR` (`data/`, `logs/`, `memory/` relative to root). Validated with isolated temp root so the staged RC2 directory remained unchanged post-execution.

## 5. Repository & Artifact Preservation

- **Git branch / HEAD:** `rustification` @ `5a32aad`
- **Git status count before V7.2.1 report files:** `95` entries (`84` pre-V7.2 + `11` V7.2 entries), **`0` staged**, **`0` deleted**
- **RC1 preserved:** `960` files, `361.34 MB`, exact SHA-256 hashes verified unchanged
- **`dist\` preserved:** `SON-V3`, `SON-V5`, `SON-V5.1`, and `SON-V6.0` installers, ZIPs, and checksums untouched (timestamps Dec 1–9, 2026)
- **Signing status:** All binaries remain **`NotSigned`**. No fake signatures, no self-signed certificates installed, and no Windows trust store changes made.
