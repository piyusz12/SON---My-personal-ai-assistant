# Installer, Migration & Release QA Test Results (Phase 15)

- **Status:** **PARTIAL** (Scripts fixed & V3 verification + backup/restore passed empirically; pre-built `dist/SON-V6.0-Release` archive needs re-staging to clear `SON.Desktop.pdb`, and clean Windows Sandbox/VM GUI installer run not executed in CLI session).

## 1. Inspected Release Artifacts & Checksums (`dist/`)

- Verified untouched V3 artifacts via `scripts\verify-release.ps1 -ReleaseVersion V3 -RequireInstaller`: **Exit 0** (`SON-V3-Release`, `SON-V3-Portable-x64.zip`, `SON-V3-Setup-x64.exe`, `SHA256SUMS.txt`, `release-manifest.json`, `sbom/`, config boot `--check-config`).
- Inspected pre-existing V6.0 deliverables built at commit `23c7f0b`:
  - `dist\SON-V6.0-Setup-x64.exe` SHA-256: `5FD009699D85DD28162472AE2CEF32F54D9F027AC2D0103B2960DEF6FE2C911F`
  - `dist\SON-V6.0-Portable-x64.zip` SHA-256: `456D299F3D33709FCF1820E7B6FB374FBBD185D06583E3D44B294506397B9036`
  - **Defect Caught (`BUG-QA-007`):** Running `scripts\verify-release.ps1 -ReleaseVersion All` detected `SON.Desktop.pdb` inside pre-existing `dist\SON-V6.0-Release\`. Root cause fixed in `scripts\package-v6.ps1` (added `-p:DebugType=None -p:DebugSymbols=false` + leak check), while `dist\` binaries were preserved untouched per constraint.
  - **Script Consistency Fixed (`BUG-QA-006`):** Extended `scripts\verify-release.ps1` to verify V6 bundles alongside V3, and updated `scripts\apply-local-update.ps1` default `$InstallDirectory` from `SON V3` to `SON V6`.

## 2. Migration, Backup & Atomic Restore Validation

- **Non-Destructive Legacy V4.6 -> V5/V6 Upgrade:** Verified via `v5_platform_scenarios` and `tests/compatibility/migration_compat_tests.rs` (preserves pre-existing SQLite facts, configs, and skill manifests).
- **Backup & Atomic Restore (`backup-user-data.ps1` + `restore-user-data.ps1`):** Executed live against a disposable temp root (`ORIGINAL_USER_DATA_SAFE` -> backed up with SHA-256 manifest -> simulated `CORRUPTED_AFTER_UPDATE` -> atomic restore -> `RestoredContentOK=True`).
- **Clean VM / Sandbox Coverage Gap:** Interactive Inno Setup UI install/repair/uninstall wizard (`SON-V6.0-Setup-x64.exe`) inside a clean Windows Sandbox / VM was **NOT TESTED** in this CLI session (`installer\SON_V6.iss` validated by static inspection: per-user `{localappdata}\Programs\SON V6`, `PrivilegesRequired=lowest`, `uninsneveruninstall` preservation for `%LOCALAPPDATA%\SON` user profiles/memory/credentials).
