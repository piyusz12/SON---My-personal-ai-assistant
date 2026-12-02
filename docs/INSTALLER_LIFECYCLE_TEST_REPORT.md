# SON V3 — Installer Lifecycle & Distribution Test Report

**Host Evaluated:** `C:\AI\SON` (Windows 11 x64, non-elevated session `IS_ADMIN=False`, `WindowsSandbox.exe=NOT_FOUND`, `HyperV_vmms=NOT_INSTALLED`)

---

## 1. Safety & Environment Decision

To comply strictly with zero-risk isolation rules (never mutating the user's real profile registry/shortcuts or production databases), the host was checked for Windows Sandbox, Hyper-V, or an interactive disposable test VM:
- **Windows Sandbox:** Not installed (`WindowsSandbox.exe = NOT_FOUND`).
- **Hyper-V (`vmms`):** Not installed (`NOT_INSTALLED`).
- **Session Privilege:** Non-elevated (`IS_ADMIN=False`).

Therefore:
- **Installer Compilation, Release Integrity, Portable Execution (isolated `%LOCALAPPDATA%\SON-Portable`), and Backup/Restore/Update Rollback (`%TEMP%` synthetic profiles)** were **EXECUTED AND VERIFIED LIVE**.
- **Interactive Setup Execution (`Fresh Install`, `Upgrade`, `Repair`, `Uninstall/Reinstall`)** were kept **STRICTLY `NOT RUN`** (never simulated or faked).

---

## 2. Executed Verification Summary

| Test Area | Result | Evidence |
|---|---|---|
| **Inno Setup 6 Compiler Verification (`ISCC.exe` 6.7.3)** | **PASSED** | Fixed per-user `%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe` detection in `create-installer.ps1`, fixed `{localappdata}\SON` & silent uninstall guard in `SON.iss`, added `VersionInfoVersion=3.0.0.0` & `DisableDirPage=no`. Compiled `dist\SON-V3-Setup-x64.exe` (`57,061,956` bytes, SHA-256 `A6B75F1C...007F1`, `0` errors). |
| **Release Integrity & Leak Scan (`verify-release.ps1 -RequireInstaller`)** | **PASSED** | `0` `.pdb`/`.db`/`.sqlite3`/`.env`/`.log` leaks in `dist\SON-V3-Release`; `491` checksums in `SHA256SUMS.txt` match; `release-manifest.json` matches; SBOM contains `485` release files + `Cargo.lock`; `son-backend.exe --check-config` returned `valid`. |
| **Portable Edition Live (`Launch-SON.ps1` & `Launch-SON.bat`)** | **PASSED** | Extracted `SON-V3-Portable-x64.zip` (`82,326,632` bytes) to `%TEMP%`; verified `SON.Desktop.exe` + `son-backend.exe` spawned from extracted dir (`PE 0x8664` x64), `%LOCALAPPDATA%\SON-Portable` initialized (`config/`, `memory/son_structured.db`, `logs/`), `%LOCALAPPDATA%\SON` untouched, unauth HTTP `/ipc` rejected (`401`), `Launch-SON.bat` restart healthy. Note: closing main window keeps tray/background instance (`OnExplicitShutdown`); clean kill left `0` processes. |
| **Backup & Restoration Matrix (9 Cases on `%TEMP%`)** | **PASSED (9/9)** | Verified valid backup + manifest, `-WhatIf` confirmation gate, rejection of tampered SHA-256, corrupt ZIP, missing manifest/archive, invalid schema (`99`), empty ZIP, locked-file swap preservation, and valid restore creating pre-restore safety backup. |
| **Local Update & Rollback Matrix (8 Cases on `%TEMP%`)** | **PASSED (8/8)** | Verified dry validation with matching SHA-256 & manifest, default rejection of `NotSigned` without `-AllowUnsigned`, rejection of bad SHA-256 / missing / 0-byte / malformed manifest / invalid PE signature, and full rollback of `InstallDirectory` when failing installer exited non-zero. |

---

## 3. Lifecycle Tests Marked `NOT RUN` (Manual Clean-VM Procedure Required)

The following tests require a clean Windows 11 VM or Windows Sandbox (`.wsb`) before unconditional public release:

| Lifecycle Case | Status | Exact Verification Procedure on Clean Windows 11 VM |
|---|---|---|
| **Fresh Install (`SON-V3-Setup-x64.exe`)** | **`NOT RUN`** | 1. Run `SON-V3-Setup-x64.exe` interactively without elevation -> verify custom dir selectable & Start Menu / optional Desktop shortcuts created.<br>2. Confirm binaries installed to `%LOCALAPPDATA%\Programs\SON V3` (`son-backend.exe`, `SON.Desktop.exe`, zero `.pdb`/dev files).<br>3. Launch shortcut -> confirm `%LOCALAPPDATA%\SON\{config,skills,data,memory,logs,screenshots}` initialized and UI connects to backend IPC cleanly. |
| **Upgrade Over Previous Release** | **`NOT RUN`** | 1. Populate synthetic preferences, memory facts, skills, and logs under `%LOCALAPPDATA%\SON`.<br>2. Run newer `SON-V3-Setup-x64.exe` over existing install.<br>3. Verify single Apps & Features entry (`{A7D3278C-0C45-45D0-97C4-48A4FB1458CC}`), updated version `3.0.0`, preserved user files (`onlyifdoesntexist`), and clean IPC launch. |
| **Repair / Overwrite Reinstall** | **`NOT RUN`** | Run `SON-V3-Setup-x64.exe` again over an installation with a missing DLL to confirm binary repair without resetting `%LOCALAPPDATA%\SON`. |
| **Uninstall & Reinstall Preservation** | **`NOT RUN`** | 1. Run `unins000.exe` (both UI & `/VERYSILENT`) -> verify `SON.Desktop.exe` / `son-backend.exe` stopped cleanly (`CloseApplications=yes`), `%LOCALAPPDATA%\Programs\SON V3` + shortcuts removed, and **`%LOCALAPPDATA%\SON` preserved intact**.<br>2. Reinstall `SON-V3-Setup-x64.exe` and confirm existing memory & preferences reload seamlessly. |
