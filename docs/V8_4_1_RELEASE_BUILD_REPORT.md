# SON V8.4.1 — Isolated Release Build & Test Report

**Date:** 2026-12-27

## 1. Isolated Release Output Paths & SHA-256 Hashes

| Component | Path | Size (Bytes) | SHA-256 |
|---|---|---|---|
| Rust `son-backend.exe` | `C:\AI\SON\target-v841-release-acceptance\release\son-backend.exe` | `38,656,512` | `8653AD2B3AC20B97FEC4B0582C3E4A59DD509D87FA4A8E41A8055E41A057DBB2` |
| WPF `SON.Desktop.exe` | `C:\AI\SON\build-v841-release-acceptance\bin\SON.Desktop\release\SON.Desktop.exe` | `284,160` | `C1553B3E2DE5C6AE76CD7B26BEB1E6AA592DDE3029D483DD718B9469B95E22E7` |
| WPF `SON.Desktop.dll` | `C:\AI\SON\build-v841-release-acceptance\bin\SON.Desktop\release\SON.Desktop.dll` | — | `7DA5FE56627A79C54614E5C6CCF8991418106C1CA9105C2DC749BF4105DD7197` |

> Note: `SON.Desktop.exe` is the standard .NET 8 apphost stub; application logic resides in `SON.Desktop.dll`. V8.3.1 Release directories (`target-v831-release-acceptance`, `build-v831-release-acceptance`) were verified bit-for-bit unchanged.

## 2. Build & Static Analysis Status

- `cargo clippy --workspace --all-targets -- -D warnings`: **PASS (0 warnings, 0 errors)** (`19.71 s`)
- `cargo build --release --bin son-backend` (`CARGO_TARGET_DIR=C:\AI\SON\target-v841-release-acceptance`): **PASS** (full clean Release workspace + test run: `17m 33s`)
- `dotnet build SON.Desktop\SON.Desktop.csproj -c Release --artifacts-path C:\AI\SON\build-v841-release-acceptance`: **PASS (`0` warnings, `0` errors, `27.12 s`)**

## 3. Release Test Totals

| Suite | Passed | Failed | Skipped | Duration |
|---|---|---|---|---|
| `cargo test --release -p son-security --lib` | `12` | `0` | `0` | `0.03 s` |
| `cargo test --release -p son-core --lib` | `19` | `0` | `0` | `2.42 s` |
| `cargo test --release -p son-core --test v84_multi_app_computer_use` | `4` | `0` | `0` | `0.02 s` |
| `cargo test --release -p son-ipc --test v841_computer_security` | `9` | `0` | `0` | `0.63 s` |
| `cargo test --release -p son-windows --lib` | `19` | `0` | `0` | `1.28 s` |
| `cargo test --release -p son-browser --lib` | `4` | `0` | `0` | `0.01 s` |
| **Total Rust Release tests** | **`67`** | **`0`** | **`0`** | — |
| `dotnet test SON.Desktop.Tests -c Release --artifacts-path ...` | **`93`** | **`0`** | **`0`** | `8 s` |

## 4. Signing Status

Local unsigned isolated Release acceptance binaries (zero fake signatures, zero certificate modifications).
