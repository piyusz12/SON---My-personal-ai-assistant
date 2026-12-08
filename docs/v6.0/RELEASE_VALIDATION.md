# SON V6.0 Release Validation & Checksums (`RELEASE_VALIDATION`)

**Packaging Command:** `pwsh -NoProfile -File C:\AI\SON\scripts\package-v6.ps1`  
**Inno Setup Compiler:** Inno Setup 6.7.3 (`SON_V6.iss`)

## 1. Staged V6.0 Artifacts (`C:\AI\SON\dist\`)

| Artifact | Size (Bytes) | SHA-256 Digest (`SON-V6.0-SHA256SUMS.txt`) |
|---|---|---|
| `SON-V6.0-Portable-x64.zip` | `87094002` | `456d299f3d33709fcf1820e7b6fb374fbbd185d06583e3d44b294506397b9036` |
| `SON-V6.0-Setup-x64.exe` | `59991448` | `5fd009699d85dd28162472ae2cef32f54d9f027ac2d0103b2960def6fe2c911f` |
| `SON-V6.0-Release\son-backend.exe` | `35184128` *(33.55 MB)* | `042cd106c9b539dfbc6e13d67efd5a5a568f80f33a295e6b715d6dd4be68ba07` |
| `SON-V6.0-Release\SON.Desktop.exe` | `284160` *(0.27 MB)* | `7630c56ea9be48fa2418da999093c632a495d7af63006ebb15b2e229b742f038` |

*(Raw digest manifest located at [SON-V6.0-SHA256SUMS.txt](file:///C:/AI/SON/dist/SON-V6.0-SHA256SUMS.txt).)*

## 2. Historical Release Preservation Verification

The following prior milestone bundles in `C:\AI\SON\dist\` were verified present and untouched:
- `SON-V3-Portable-x64.zip` (`82326632` bytes), `SON-V3-Setup-x64.exe` (`57061956` bytes)
- `SON-V5-Portable-x64.zip` (`86186900` bytes), `SON-V5-Setup-x64.exe` (`59440641` bytes), `SON-V5-SHA256SUMS.txt`
- `SON-V5.1-Portable-x64.zip` (`86565780` bytes), `SON-V5.1-Setup-x64.exe` (`59673169` bytes), `SON-V5.1-SHA256SUMS.txt`

## 3. Release Verification Checks

- `son-backend.exe --check-config`: **Exit 0** (`26 ms`)
- `son-backend.exe --health`: **Exit 0** (`746 ms`)
- `SON.Desktop.exe --visual-qa-dir=...`: **Exit 0** (`19,435 ms`, 33/33 PNG renders)
- **Authenticode Signing Status:** **Unsigned** development build (no OV/EV Authenticode certificate provisioned in build environment; SmartScreen warning expected on non-local Windows hosts until signed in CI).
