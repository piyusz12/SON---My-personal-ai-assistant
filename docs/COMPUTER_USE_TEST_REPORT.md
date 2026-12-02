# SON V4.1 — Browser & Computer-Use Test & Benchmark Report

## 1. Test Coverage Matrix

| Suite | Scope Verified | Result |
|---|---|---|
| `crates/son-browser` unit + live Chrome CDP (`browser_scenarios_all_18_live_cdp_and_security_gates`) | Discovery (`chrome.exe`), isolated profiles, tab CRUD, DOM/AX observation, CAPTCHA/MFA detection, verified form fill/select/scroll/click, SSRF/redirect `Fetch.enable` abort, safe non-executable downloads + EXE rejection, sensitive upload denial, crash recovery | **Passed (3/3)** |
| `crates/son-windows` (`windows_scenarios_1_to_10_notepad_discovery_uia_capture_and_failures` + lib tests) | Notepad & app capability probe, unapproved executable denial, isolated Notepad launch, UIA `SetFocus`, UIA tree inspection, `WM_CHAR`/`TextPattern` readback verification, `PrintWindow` capture, missing-element handling | **Passed (14/14)** |
| `crates/son-execution` (`computer_use::tests`) | Adapter selection priority (`BrowserCdp`, `WindowsUia`, `WindowsInputOcr`), fail-closed rejection on unverified routes | **Passed (3/3)** |
| `crates/son-ipc` (`workflow_ipc_tests` + `computer_use_ipc_auth_and_named_pipe_roundtrip`) | HTTP `401` token check, actor policy denial, Named Pipe handshake, `computer.get_capabilities`, `computer.get_status`, live Chrome session inspect/close | **Passed (3/3)** |
| `crates/son-ipc` (`computer_use_workflow_scenarios`: Demos A, B, C & security/recovery) | Demo A (Web research -> summary file), Demo B (Notepad launch -> UIA -> capture), Demo C (Chrome -> brief -> Notepad transfer & verify), High-risk submit/upload approval & rejection, prompt-injection sink denial (`FailureKind::SecurityDenied`), SQLite crash recovery (`RecoveryRequired`, zero duplicate submit), mid-run cancellation | **Passed (3/3 suites)** |
| `SON.Desktop.Tests` (`DesktopTests.cs`) | WPF MVVM ViewModel bindings, workflow actions, Computer Use panel (`BrowserSessions`, `VisibleWindows`, `PageObservation`, window capture, approval target summary) | **Passed (22/22)** |

**Full Regression Gate Totals:** `90/90` Rust tests passed (`0` failed, `0` ignored); `22/22` .NET tests passed (`0` failed, `0` skipped); `cargo fmt --all -- --check`, `cargo check --workspace`, and `cargo clippy --workspace --all-targets -- -D warnings` passed cleanly.

## 2. Live Hardware Benchmark (`bench_computer_use.exe --release`)

Measured on Windows 11 x64 (AMD Ryzen 7 7840HS, NVIDIA RTX 4060 Laptop GPU 8 GB VRAM, 16 GB RAM):

- **Browser Launch (Isolated Chrome CDP):** `539.75 ms`
- **Navigate (Local Portal):** `47.40 ms`
- **Inspect Page DOM + AX + Security Wrap:** `1.92 ms`
- **Browser Screenshot Capture:** `42.54 ms`
- **Browser Session Teardown:** `93.71 ms`
- **Windows Enumerate (`computer.list_windows`):** `0.02 ms`
- **Notepad Launch (Isolated File Tab):** `359.87 ms`
- **Windows UIA Tree Inspection (`inspect_window`):** `537.20 ms`
- **Windows Verified Text Entry (`enter_text` + UIA readback):** `259.72 ms`
- **Window JPEG Capture (`PrintWindow`):** `31.93 ms`
- **Full Multi-Step Browser Workflow (Launch -> Navigate -> Inspect -> Write -> Close):** `2,828.02 ms` (`Completed`, `0` leftover browser sessions)
- **System Footprint:** System RAM `12,221 MB` -> `12,411 MB` (`+190 MB` during Chrome + Notepad run); GPU VRAM `1,028 MB` -> `1,028 MB` (`0 MB` additional delta out of `8,188 MB`).
