# SON V7.2.1 — RC2 Complete SHA-256 Checksum Verification

**Date:** 2026-12-26  
**Package Directory:** `C:\AI\SON\rc-staging\SON-V7.2-RC2\`  
**Manifest File:** `C:\AI\SON\rc-staging\SON-V7.2-RC2\SHA256SUMS.txt`  
**Manifest SHA-256:** `FC82506C63BE384475CCA21AC445C1FF4A01B8D60BE81F5A93E01FE5C394E8D0`  
**Verifier Script:** `C:\AI\SON\rc-staging\verify-rc2-checksums.ps1` *(kept outside the package directory so it never triggers an unexpected-file failure)*

## 1. Manifest Format & Reproducibility

- Covers **every single distributable file** (`512` files) under `C:\AI\SON\rc-staging\SON-V7.2-RC2\`.
- Excludes `SHA256SUMS.txt` itself (to avoid self-referential hashing) and contains zero temporary validation files.
- Format: `<64-char-uppercase-hex>  <relative/path/with/forward/slashes>` (two ASCII spaces delimiter, UTF-8 without BOM, LF line endings, ordinal-sorted relative paths for deterministic output).

### Key File Hashes

| Relative Path | SHA-256 | Authenticode |
|---|---|---|
| `son-backend.exe` | `30CC86FC496FB964D73879292294D898EDD64C8AD511D40D077332FC276B510A` | `NotSigned` |
| `SON.Desktop.exe` | `FCDAC3278003D068ED21D5DC717B9E8E7D3D0D4678F513A27CB42007F3A666EB` | `NotSigned` |
| `SON.Desktop.dll` | `C3814D4EF727F51332A243505A20C4FE6EC968B53D25F9BE54AD9496679CFD34` | `NotSigned` |
| `SON.Desktop.deps.json` | `BFBB2EBD99A81934324ED2CA8E816DF7E68EEB7615EB5AC37C8F990908AB2A79` | N/A |
| `SON.Desktop.runtimeconfig.json` | `20A7A85375AF60AA557C5CEDB2368C7E23D39F58D73CAEB3F336C51F5BB6A0D3` | N/A |
| `rc-metadata.json` | `4442993C78599CA0BBE78C11DC7DB39DEBF3A36401CB0C32D3F27A1F0586F00E` | N/A |

*(Note: `SON.Desktop.dll` differs from RC1's `AD119CCA...050D4B` because RC2 was freshly published with `-p:DebugType=None -p:DebugSymbols=false`, stripping the embedded debug directory reference.)*

## 2. How to Verify

```powershell
pwsh -NoProfile -ExecutionPolicy Bypass -File C:\AI\SON\rc-staging\verify-rc2-checksums.ps1 -PackageDir C:\AI\SON\rc-staging\SON-V7.2-RC2
```

The verifier exits **`0`** only when:
- Every manifest line matches `<64-hex>  <safe-relative-path>` with no duplicates or path traversal.
- Every manifest entry exists on disk and matches its SHA-256 digest.
- No unexpected extra files exist inside the package directory.

## 3. Executed Verification Results

### A. Initial Post-Staging Run
```text
PACKAGE_DIR=C:\AI\SON\rc-staging\SON-V7.2-RC2
MANIFEST=C:\AI\SON\rc-staging\SON-V7.2-RC2\SHA256SUMS.txt
MANIFEST_ENTRIES=512
ACTUAL_FILES=512
VERIFIED_OK=512
MISSING=0
MODIFIED=0
UNEXPECTED=0
MALFORMED=0
DUPLICATES=0
STATUS=PASSED
POS_EXIT=0
```

### B. Negative Tamper Tests (Isolated `%TEMP%` Fixture)

| Condition | Output | Exit Code |
|---|---|---:|
| Deleted file (`b.txt`) | `MISSING=1`, `STATUS=FAILED` | **`1`** |
| Modified byte (`a.txt`) | `MODIFIED=1`, `STATUS=FAILED` | **`1`** |
| Unexpected extra file (`extra.tmp`) | `UNEXPECTED=1`, `STATUS=FAILED` | **`1`** |

### C. Post-Runtime Re-Verification (After Live RC2 Execution Suite)
```text
MANIFEST_ENTRIES=512
ACTUAL_FILES=512
VERIFIED_OK=512
MISSING=0
MODIFIED=0
UNEXPECTED=0
MALFORMED=0
DUPLICATES=0
STATUS=PASSED
VERIFY_EXIT=0
```

Proves running `son-backend.exe` and `SON.Desktop.exe` from RC2 staging (with `SON_ROOT_DIR` isolated) left **zero** stray files and modified **zero** packaged bytes.
