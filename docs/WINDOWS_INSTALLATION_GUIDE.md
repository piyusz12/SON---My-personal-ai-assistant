# SON V3 — Windows Installation Guide

## System Requirements
- **OS:** Windows 11 x64 (per-user install, no Administrator privileges required)
- **Runtime:** Self-contained .NET 8 desktop + native Rust backend (`0` Python, Cargo, .NET SDK, or Visual Studio installation needed)
- **Optional Local LLM Server:** Ollama (`http://localhost:11434`) with desired models (`llama3.2:latest`, `qwen3-vl:8b`, `nomic-embed-text:latest`)

---

## Option A — Windows Installer (`SON-V3-Setup-x64.exe`)

1. Verify SHA-256 checksum against [SHA256SUMS.txt](file:///C:/AI/SON/dist/SHA256SUMS.txt):
   ```powershell
   Get-FileHash .\SON-V3-Setup-x64.exe -Algorithm SHA256
   ```
   Expected (`3.0.0`): `A6B75F1C314CE9886571483A5B7124D1549BD3A199085AB196EAAF85500007F1`
2. Run `SON-V3-Setup-x64.exe`:
   - Installs per-user by default into `%LOCALAPPDATA%\Programs\SON V3` (selectable installation folder, no UAC elevation prompt).
   - Creates Start Menu shortcut (`SON V3`) and optional Desktop shortcut.
   - Initializes mutable templates cleanly under `%LOCALAPPDATA%\SON\config`, `%LOCALAPPDATA%\SON\skills`, `data`, `memory`, `logs`, and `screenshots` (`uninsneveruninstall` preserves all user data across upgrades and uninstalls).

---

## Option B — Portable Edition (`SON-V3-Portable-x64.zip`)

1. Verify SHA-256 (`9A91B008D5CB1A95DBB0FDA59EA41488D8B68A440A0252FE4C7BDC9D6E0C4731`) and extract the archive to any writable or read-only folder.
2. Launch `Launch-SON.bat` or `Launch-SON.ps1`.
3. Portable edition isolates all mutable config, databases, and logs strictly under **`%LOCALAPPDATA%\SON-Portable`** — never sharing or modifying `%LOCALAPPDATA%\SON` and never writing into the extracted portable directory.

---

## Backup, Restoration & Local Updates

- **Backup User Data:** `.\scripts\backup-user-data.ps1` (creates timestamped `.zip` + `.zip.json` SHA-256 manifest, excluding nested `backups/`).
- **Restore User Data:** `.\scripts\restore-user-data.ps1 -BackupArchive <path.zip>` (validates ZIP & SHA-256 before confirmation, creates a pre-restore backup, extracts into staging, swaps atomically with rollback on failure).
- **Apply Verified Local Update:** `.\scripts\apply-local-update.ps1 -Package <Setup.exe> -ExpectedSha256 <hash> [-AllowUnsigned] -Execute` (verifies SHA-256 + manifest + Authenticode status locally, backs up data + installation directory, and rolls back automatically on non-zero installer exit).
