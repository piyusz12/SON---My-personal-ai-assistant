# SON V5.0 Packaging & Distribution

Managed cleanly via [`scripts/package-v5.ps1`](../scripts/package-v5.ps1) and [`installer/SON_V5.iss`](../installer/SON_V5.iss) (Inno Setup 6).

## Distribution Artifacts (`dist/`)
- `dist/SON-V5-Release/`: Self-contained .NET 8 `win-x64` `SON.Desktop.exe` + release `son-backend.exe` + `templates/{config, skills}` + managed `python/` runtime + `sbom_v5.json`.
- `dist/SON-V5-Portable-x64.zip`: Portable ZIP archive of `dist/SON-V5-Release/`.
- `dist/SON-V5-Setup-x64.exe`: Per-user Inno Setup 6 Windows installer (`AppId={{B4F9A1C2-8D31-4E5B-A211-50A1F0B50001}`, installs into `{localappdata}\Programs\SON V5`, preserves existing `{localappdata}\SON` user profiles and memory on upgrade/uninstall).
- `dist/SON-V5-SHA256SUMS.txt`: SHA-256 verification checksums.

## Preservation & Signing Honesty
- `dist/SON-V3-*` and `installer/SON.iss` remain untouched.
- Binaries are **unsigned** developer builds (no Authenticode code-signing certificate configured in this workspace).
