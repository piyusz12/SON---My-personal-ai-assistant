# SON V7.2 — Repository Preservation & Change Inventory

**Date:** 2026-12-26  
**Repository:** `C:\AI\SON`  
**Branch:** `rustification`  
**HEAD Commit:** `5a32aad`  
**Staged / Deleted:** `0` staged, `0` deleted  
**Working Tree Totals (Pre-V7.2 edits):** `84` entries (`42` modified tracked files, `42` untracked files/directories)  
**Diff Stats:** `42 files changed, 2029 insertions(+), 240 deletions(-)`  
**`git diff --check`:** **PASS** (exit `0`, zero whitespace errors; LF→CRLF notices only)

## 1. Tracked Modified Files (`42`, Grouped by Milestone)

- **Workspace & Packaging Config (`2`):** `Cargo.toml`, `Cargo.lock` *(V6 `rayon` + V7.1 `windows-0.101` WGC/D3D11/HiDpi)*
- **Hardware Acceleration / V6 Optimization (`6`):** `crates/son-memory/Cargo.toml`, `structured.rs`, `vector.rs`, `crates/son-models/src/ollama.rs`, `resource_manager.rs`, `crates/son-vision/src/verifier.rs`, `crates/son-windows/src/input.rs`, `python/workers/ai_ml_worker/operations/ml_ops.py` *(8 files total counting `input.rs` + `ml_ops.py`)*
- **Rust/WPF Integration Fixes (`10`):** `crates/son-ipc/src/named_pipe.rs`, `SON.Desktop/SON.Desktop.csproj`, `Models/V6CoworkerModels.cs`, `ViewModels/ChatViewModel.cs`, `HomeViewModel.cs`, `ProvidersViewModel.cs`, `TasksViewModel.cs`, `Views/ChatView.xaml`, `Views/ChatView.xaml.cs` *(+ shared `IIpcClient.cs`, `NamedPipeIpcClient.cs`, `MainWindowViewModel.cs`, `App.xaml.cs`, `IpcMessages.cs`)*
- **V7.0 / V7.1 Live Computer Intelligence (`16+`):** `apps/son-backend/Cargo.toml`, `apps/son-backend/src/main.rs`, `crates/son-core/Cargo.toml`, `lib.rs`, `orchestrator.rs`, `crates/son-ipc/src/dispatcher.rs`, `lib.rs`, `crates/son-vision/src/lib.rs`, `manager.rs`, `crates/son-voice/src/lib.rs`, `manager.rs`, `stt.rs`, `crates/son-windows/src/lib.rs`, `SON.Desktop/App.xaml`, `App.xaml.cs`, `Models/IpcMessages.cs`, `Services/IIpcClient.cs`, `INavigationService.cs`, `NamedPipeIpcClient.cs`, `ViewModels/MainWindowViewModel.cs`, `VoiceViewModel.cs`, `Views/MainWindow.xaml`, `SON.Desktop.Tests/DesktopTests.cs`

## 2. Untracked Source & Test Files (Safe for Future Commit Review)

- `SON.Desktop/Models/LiveComputerModels.cs`
- `SON.Desktop/ViewModels/LiveComputerViewModel.cs`
- `SON.Desktop/Views/LiveComputerView.xaml` & `.xaml.cs`
- `SON.Desktop/Views/LiveOverlayWindow.xaml` & `.xaml.cs`
- `crates/son-core/src/live_computer.rs`
- `crates/son-ipc/src/live_handlers.rs`
- `crates/son-ipc/tests/v71_hardware_e2e.rs`
- `crates/son-vision/src/perception.rs`
- `crates/son-voice/src/live_voice.rs`
- `crates/son-windows/src/live_capture.rs`
- `crates/son-windows/src/wgc_capture.rs`
- `crates/son-windows/examples/bench_capture.rs`
- *(Added in V7.2)* `crates/son-windows/tests/v72_notepad_reliability.rs`

## 3. Untracked Documentation & Screenshots

- `docs/HARDWARE_{AUDIT,BENCHMARK_BEFORE,ACCELERATION_ARCHITECTURE,BENCHMARK_AFTER,OPTIMIZATION_REPORT}.md`
- `docs/RELEASE_{BUILD_REPORT,INTEGRATION_TEST_REPORT,BLOCKERS}.md`
- `docs/V7_{LIVE_COMPUTER_BASELINE,ARCHITECTURE,REALTIME_PERCEPTION,LIVE_AGENT_RUNTIME,SECURITY_MODEL,PERFORMANCE_REPORT,TEST_REPORT,RELEASE_READINESS}.md`
- `docs/V7_1_{COMPLETION_PLAN,SCREEN_CAPTURE_BENCHMARK,VOICE_INTEGRATION_REPORT,OVERLAY_VALIDATION,KILL_SWITCH_VALIDATION,COMPUTER_USE_E2E,PERFORMANCE_RESULTS,RELEASE_READINESS}.md`
- `docs/evidence/` *(contains `v71_overlay_visible.png`, `v71_overlay_hidden.png`, `v71_overlay_report.json`)*

## 4. Runtime / Local State Files (MUST NOT Enter Any Release Package)

- `data/son_runtime_leases.db`, `data/son_runtime_leases.db-shm`, `data/son_runtime_leases.db-wal`
- `data/app_settings.json`, `data/automations.json`, `data/browser_profiles/`, `data/downloads/`
- `memory/` (`chroma.sqlite3` `4.38 MB`, `son_structured.db`, `son_vectors.db`, `son_automations.db*`, `son_workflows.db*`, `history.jsonl`, profile UUID subdirectories, `backups/`)
- Zero `*.env`, `*.pfx`, `*.key`, `*.pem`, or `*.token` files were found inside `C:\AI\SON` (depth 2 scan).

## 5. Preserved Release Artifacts (`dist\`, Untouched)

- `SON-V3-Release` / `SON-V3-Setup-x64.exe` / `SON-V3-Portable-x64.zip`
- `SON-V5-Release` / `SON-V5-Setup-x64.exe` / `SON-V5-Portable-x64.zip`
- `SON-V5.1-Release` / `SON-V5.1-Setup-x64.exe` / `SON-V5.1-Portable-x64.zip`
- `SON-V6.0-Release` / `SON-V6.0-Setup-x64.exe` / `SON-V6.0-Portable-x64.zip`
- **V7.2 Release Candidate** will be staged exclusively in `C:\AI\SON\rc-staging\SON-V7.2-RC1\`.
