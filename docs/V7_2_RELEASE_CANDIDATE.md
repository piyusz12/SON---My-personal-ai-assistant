# SON V7.2 — Release Candidate Report (`SON-V7.2-RC1`)

**Date:** 2026-12-26  
**Staging Directory:** `C:\AI\SON\rc-staging\SON-V7.2-RC1\` *(isolated from existing `dist\` artifacts — V3/V5/V5.1/V6 untouched)*  
**Status:** **Controlled Unsigned Release Candidate (RC1)** — **Ready for local single-monitor Windows 11 testing; NOT code-signed or production-certified.**

## 1. Staged Artifact Integrity (`SHA256SUMS.txt`)

- **Total staged files:** `960` (`361.34 MB`), **`1` `*.pdb` file** (`desktop\win-x64\SON.Desktop.pdb`, `577,996` B — debug symbols left from the `win-x64` copy), **`0` `data/` or `memory/` DBs**, **`0` secrets/tokens**.

| Artifact | Size (bytes) | SHA-256 | Authenticode Status |
|---|---:|---|---|
| `backend\son-backend.exe` | `36,583,424` | `30CC86FC496FB964D73879292294D898EDD64C8AD511D40D077332FC276B510A` | **`NotSigned`** |
| `desktop\SON.Desktop.exe` | `284,160` | `FCDAC3278003D068ED21D5DC717B9E8E7D3D0D4678F513A27CB42007F3A666EB` | **`NotSigned`** |
| `desktop\SON.Desktop.dll` | `1,997,312` | `AD119CCA1B88796C737AC588A42A5209BCA25EA1AF87D6FC40A9F76EC6050D4B` | **`NotSigned`** |

## 2. Separated Test Evidence (No Inflated/Overlapping Sums)

- **Static Analysis & Release Builds:**
  - `cargo clippy --workspace --all-targets -- -D warnings`: **PASS** (`0` warnings, `12.55 s`)
  - `cargo build --release --bin son-backend`: **PASS** (`4m 12s`)
  - `dotnet build SON.Desktop\SON.Desktop.csproj -c Release --no-restore`: **PASS** (`0` warnings, `1.20 s`)
- **Unit & Mock-Based Tests:**
  - `SON.Desktop.Tests` Release: **93/93 PASS** (`2 s`) *(includes mocked `LiveComputerViewModel` + `100/125/150/200%` DPI math)*
  - `son-voice --lib`: **8/8 PASS** *(incl. wake-word homophone & Hindi `faster-whisper`)*
- **Live Local-Service Integration Tests (`BypassSandbox: true`):**
  - `verify_v7_live_ipc.py` (Release `son-backend.exe` Named Pipe): **16/16 PASS**
  - `run_v72_kill_switch_assurance.py` (Release `son-backend.exe`, 24 active monotonic trials): **24/24 PASS**
  - `v71_hardware_e2e` (live Chromium CDP `https://doc.rust-lang.org/` + local prompt-injection HTML): **2/2 PASS** (`1.60 s`)
- **Physical Hardware Tests (`BypassSandbox: true`):**
  - `v72_notepad_reliability` (5-phase Windows 11 tabbed Notepad isolated temp file + disk readback): **1/1 PASS** (`2.36 s`)
  - Physical `125%` DPI single-monitor `LiveOverlayWindow` (`v71_overlay_visible.png` / `hidden.png`, click-through, zero focus steal, instant hide): **PASS** (`2026-12-23`, unchanged overlay code)
  - Physical WGC vs GDI benchmark (`bench_capture.exe`): **PASS** (`2026-12-23`, unchanged capture code)

## 3. Exact Source Changes Since V7.1

- `crates/son-windows/src/window.rs` (`IsWindowVisible` active-tab child edit preference)
- `crates/son-windows/tests/v72_notepad_reliability.rs` (new 5-phase isolated Notepad test)
- All V7.0/V7.1 source files preserved verbatim (see `docs/V7_2_REPOSITORY_INVENTORY.md`).

## 4. Honest Remaining Pre-GA Blockers

1. **Code Signing:** All RC1 binaries remain **`NotSigned`** (requires EV/OV certificate; none installed without permission).
2. **Physical Multi-Monitor Testing:** Only **`1` physical monitor** (`\\.\DISPLAY1`, `125%`) is connected — physical multi-monitor & live DPI-switching validation remains pending.
3. **Hindi TTS Voice Pack & Live Room-Mic AEC:** No native `hi-IN` SAPI voice pack exists on host (honest phonetic Hinglish fallback active); physical room-mic acoustic echo cancellation is not hardware-verified.
4. **Installer Packaging:** `SON-V7.2-RC1` is staged as a portable directory tree (Inno Setup installer build not executed to avoid modifying existing `dist\` / `scripts/package-v6.ps1` artifacts).
