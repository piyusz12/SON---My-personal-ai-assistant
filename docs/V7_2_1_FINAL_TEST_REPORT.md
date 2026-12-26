# SON V7.2.1 — Final RC2 Test & Acceptance Report

**Date:** 2026-12-26  
**Target Package:** `C:\AI\SON\rc-staging\SON-V7.2-RC2\` (`513` files total, `197.47 MB`, `0` `*.pdb`, `NotSigned`)  
**Scope:** Packaging-only verification of the existing V7.2 implementation (`rustification` @ `5a32aad`). Zero product source edits made.

## 1. Static Analysis & Release Builds

| Command | Result | Duration |
|---|---|---:|
| `cargo clippy --workspace --all-targets -- -D warnings` | **PASS** (`0` warnings, `0` errors) | `1.06 s` |
| `cargo build --release --bin son-backend` | **PASS** | `1.03 s` |
| `dotnet restore SON.Desktop\SON.Desktop.csproj -r win-x64` (`BypassSandbox: true`) | **PASS** | `1.54 s` |
| `dotnet publish SON.Desktop\SON.Desktop.csproj -c Release -r win-x64 --self-contained true -p:PublishSingleFile=false -p:DebugType=None -p:DebugSymbols=false --no-restore -o C:\AI\SON\rc-staging\SON-V7.2-RC2` | **PASS** (`0` PDBs emitted) | `< 40 s` *(incl. staging & audit)* |

## 2. Targeted Rust Test Gap Closure (`son-windows` & `son-ipc`)

*Requires MSVC `vcvars64.bat` (`18\BuildTools\VC\Auxiliary\Build\vcvars64.bat`) on `PATH` to build `zstd-sys`.*

| Test Suite | Mode | Result | Duration | Notes |
|---|---|---|---:|---|
| `cargo test -p son-windows --lib` | Sandboxed | **19/19 PASS** (`0` failed, `0` ignored) | `0.24 s` | Closes V7.2 post-`window.rs` unit-test gap |
| `cargo test -p son-windows --test v72_notepad_reliability` | Physical desktop (`BypassSandbox: true`) | **1/1 PASS** | `0.95 s` | All 5 phases (`launch`, `hwnd=526258`, tab title match, `NativeWin32` input `243.8 ms`, UIA readback `37` chars) + `ctrl+s` disk readback `37` bytes |
| `cargo test -p son-windows --test windows_computer_use_scenarios` | Physical desktop (`BypassSandbox: true`) | **1/1 PASS** | `1.36 s` | Discovery, allowlist denial, UIA inspect, missing element error, typing, readback, capture, close verification |
| `cargo test -p son-ipc --test v71_hardware_e2e` | Live Chromium CDP (`BypassSandbox: true`) | **2/2 PASS** | `2.76 s` | `v71_scenario_b_browser_cdp_rust_docs_navigation` + `v71_scenario_e_prompt_injection_cdp_and_active_kill_switch` |

*(Sandbox behavior note: Running `v72_notepad_reliability` inside the sandbox passed Phases 1–5 UIA readback `37` chars, failing only at `ctrl+s` hotkey persistence because simulated keyboard hotkeys are blocked from Notepad inside the sandbox; re-running outside the sandbox passed end-to-end.)*

## 3. Clean RC2 Staging Runtime Validation (`validate_rc2_runtime.py`)

Executed directly against `C:\AI\SON\rc-staging\SON-V7.2-RC2\son-backend.exe` and `C:\AI\SON\rc-staging\SON-V7.2-RC2\SON.Desktop.exe` with **`SON_ROOT_DIR` isolated in `%TEMP%`** and **zero `.pdb` files** present.

- **Sandboxed baseline run:** `8/11` script checks passed (`localhost:11434` Ollama and Chromium CDP blocked by sandbox network/port restriction; `rc2_wpf_desktop_and_overlay_no_pdb` already passed inside the sandbox). Script assertion for `rc2_chat_local_inference` was tightened afterward to require `"RC2_LOCAL_OK"` and reject `"error"` / `"unreachable"`.
- **Full live run (`BypassSandbox: true`):** **`11/11 PASSED, 0 FAILED`** (`21 s`):

| Check | Result | Key Observed Evidence |
|---|---|---|
| `rc2_backend_check_config` | **PASS** | `rc=0`, `model=qwen3.5:4b`, `pipe=\\.\pipe\son_desktop_ipc` |
| `rc2_ipc_fail_closed` | **PASS** | `Unauthorized: handshake required` |
| `rc2_ipc_handshake` | **PASS** | `status=AUTHENTICATED` |
| `rc2_model_discovery` | **PASS** | `5` live Ollama models: `mimo-v2.6:latest`, `qwen3.5:4b`, `qwen3-vl:8b`, `nomic-embed-text:latest`, `Qwen3:8b` |
| `rc2_chat_local_inference` | **PASS** | `elapsed_ms=10918`, exact reply `'RC2_LOCAL_OK'` |
| `rc2_screen_capture_live_preview` | **PASS** | `w=1280`, `data_base64` length `176,568` |
| `rc2_notepad_inspect_and_capture` | **PASS** | `uia_els=40`, `bytes=64,767` (isolated temp file) |
| `rc2_browser_cdp_session_and_inspect` | **PASS** | `tabs=1`, `has_obs=True` (headless Chrome CDP) |
| `rc2_kill_switch` | **PASS** | `backend_ms=79.9`, `rtt_ms=80.92`, `browsers_closed=1`, post-kill `live.submit_task` rejected |
| `rc2_python_worker_lifecycle` | **PASS** | `['ai_ml_worker', 'document_worker', 'template_worker']`, `start_err=None` |
| `rc2_wpf_desktop_and_overlay_no_pdb` | **PASS** | `rc=0`, `125%` DPI (`window_dpi=120`), `ex_style_hex='0x80800A8'`, `click_through_passed=True`, `focus_preserved=True`, `visible_after_hide=False` |

*(Boundary note: `rc2_wpf_desktop_and_overlay_no_pdb` verified WPF launch, DPI, overlay flags, click-through, focus preservation, hide behavior, and clean exit via `--verify-overlay-dir=`; `son-backend.exe` was exercised separately over Named Pipe IPC — both directly from the PDB-free RC2 folder.)*

## 4. Prior V7.2 Results Retained (Unchanged Code — Not Re-Run in V7.2.1)

- `SON.Desktop.Tests` Release: `93/93 PASS` (unit/mocked ViewModels + `100/125/150/200%` DPI math)
- `son-voice --lib`: `8/8 PASS`
- `run_v72_kill_switch_assurance.py`: `24/24 PASS` monotonic active cancellation trials

## 5. Orphan Processes & Post-Run Checksum Check

- **Running `son-backend` / `SON.Desktop` after validation:** **`ORPHANS=0`**
- **Post-runtime `verify-rc2-checksums.ps1`:** **`512/512 VERIFIED_OK`**, `MISSING=0`, `MODIFIED=0`, `UNEXPECTED=0`, **`STATUS=PASSED`** (`exit 0`)

## 6. RC2 Acceptance Criteria Checklist

1. PDBs excluded from distribution (`0` `*.pdb` in RC2; dev PDB preserved): **PASS**
2. Every packaged file has a verified checksum (`512/512`, negative tamper tests fail `exit 1`): **PASS**
3. Modified `son-windows` crate passed its tests (`19/19` lib + `1/1` Notepad + `1/1` scenarios): **PASS**
4. Release binaries start successfully (no PDBs required): **PASS**
5. Real IPC and local model interaction work (`5` models + `'RC2_LOCAL_OK'`): **PASS**
6. Core computer-use functions still work (capture, overlay, Notepad, browser CDP + navigation E2E, Python worker, Kill Switch): **PASS**
7. Shutdown leaves no orphan processes (`ORPHANS=0`): **PASS**
8. RC1 (`960` files, `361.34 MB`) and existing `dist\` artifacts remain unchanged: **PASS**
9. Signing status and limitations accurately documented (**`NotSigned`**): **PASS**

## 7. Honest Remaining Limitations (Not Production-Certified)

- **Unsigned binaries:** `son-backend.exe`, `SON.Desktop.exe`, and `SON.Desktop.dll` remain **`NotSigned`** (no certificate installed or trust modified).
- **Single physical monitor:** Hardware validation covers `\\.\DISPLAY1` (`1920x1080` px / `1536x864` DIPs at `125%` DPI); multi-monitor physical validation remains pending.
- **Voice limits:** No native `hi-IN` SAPI TTS voice pack on host (phonetic Hinglish fallback retained), and live room-mic acoustic echo cancellation is not hardware-verified.
- **Packaging format:** Portable directory staging only (no Inno Setup `.exe` installer built, preserving `dist\`). `SON.Desktop.csproj` assembly version remains `6.0.0.0`.
- **Kill Switch micro-race:** Mid-mouse-drag coordinate interleaving was not physically injected on live cursor hardware.
