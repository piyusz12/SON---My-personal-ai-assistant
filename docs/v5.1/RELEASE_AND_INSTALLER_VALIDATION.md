# SON V5.1 Release, Migration & Installer Validation (`RELEASE_AND_INSTALLER_VALIDATION.md`)

**Milestone:** SON V5.1 Phase 9  
**Date:** 2026-12-08  
**Branch:** `rustification`

---

## 1. Version Consistency & Binary Packaging

- `SON.Desktop/SON.Desktop.csproj`: `<Version>5.1.0</Version>`, `<AssemblyVersion>5.1.0.0</AssemblyVersion>`, `<FileVersion>5.1.0.0</FileVersion>`
- `installer/SON_V5.iss`: `MyAppVersion=5.1.0`, `AppId={{B4F9A1C2-8D31-4E5B-A211-50A1F0B50001}` (in-place upgrade compatible over V5.0), `OutputBaseFilename=SON-V5.1-Setup-x64`, `PrivilegesRequired=lowest`
- `scripts/package-v5.ps1`: builds clean `dist/SON-V5.1-Release`, `dist/SON-V5.1-Portable-x64.zip`, `dist/SON-V5.1-Setup-x64.exe`, `dist/SON-V5.1-Release/sbom_v5.json`, and `dist/SON-V5.1-SHA256SUMS.txt` without altering any V3 or V5.0 release packages.
- **Authenticode Signing Status:** **Unsigned (developer release build)** — clearly disclosed in `sbom_v5.json`.

---

## 2. Generated Artifact Inventory & Verified SHA-256 Checksums

| Artifact | Size | SHA-256 |
|---|---|---|
| `SON-V5.1-Portable-x64.zip` | 86,565,780 bytes | `6899da420c06342ac120a117f275e575cd5277583b76208193799b2c5696875b` |
| `SON-V5.1-Setup-x64.exe` | 59,673,169 bytes | `634e3edfcc37dfbea58c71e3e56b2dba19bd69716af6ea6e2e30898444eaeb06` |
| `son-backend.exe` | Staged Release binary | `b2062ba27d2fa145e47e251cc15209e4875a2065f14ae49e65f7501a080beaf5` |
| `SON.Desktop.exe` | Self-contained `.NET 8` WPF | `ecf841395f920832bf5d1838cba2cc09a8ceb01e35420e93a3bbecda712305b9` |
| `sbom_v5.json` | Release SBOM JSON | `15452e2e585ccf1b2b1ca86dfaa6405375a6914e1c6d40b78e8309a3805c3984` |

---

## 3. Non-Destructive Migration, Upgrade & Uninstall Rules

- **V4.6 -> V5 / V5.1 Migration (`crates/son-profiles/src/migration.rs`, `store.rs`):**
  - Backs up legacy V4.6 files under `global/backups/pre_v5_<ts>/` before copying cleanly into `profiles/prof_default/` without deleting originals.
  - Uses atomic `.json.tmp` write + `fs::rename` and `profile.json.bak` fallback on corrupted JSON (`recovers_from_corrupted_migration_marker_and_preserves_v50_profiles` **PASS**).
- **Installer Upgrade & Uninstall Preservation (`installer/SON_V5.iss`):**
  - Preserves `%LOCALAPPDATA%\SON` (`data`, `memory`, `profiles`, `global`, `logs`, `screenshots`) with `uninsneveruninstall` + `onlyifdoesntexist` on user templates, and notifies the user cleanly on uninstall.
  - Live interactive GUI silent install/uninstall execution on the host machine was NOT executed in automated tests to avoid modifying user `%LOCALAPPDATA%` install registrations; installer script compilation (`ISCC.exe 6.7.3`) succeeded cleanly (`49.578 sec`) and `son-backend.exe --check-config` exited `0` (`"status": "valid"`).
