# SON V4.2 — Background Runtime, System Tray & Opt-In Startup

## 1. Rust Backend Runtime (`apps/son-backend/src/main.rs`)

- On startup, [`son-backend`](file:///C:/AI/SON/apps/son-backend/src/main.rs) executes `orchestrator.automation.recover_on_startup().await` before opening IPC servers.
- A managed task `"automation-scheduler"` runs inside [`RuntimeSupervisor`](file:///C:/AI/SON/crates/son-runtime/src/supervisor.rs), owning `notify::RecommendedWatcher` OS directory handles, internal `EventBus` subscriptions, condition evaluations, and periodic schedule ticks under a single `CancellationToken`.
- Conservative default resource limits (`AutomationEngineConfig`): max `32` active routines, max `2` concurrent routine runs, `128` max global queued events, `16 KiB` trigger payload limit, and max `30` model invocations per hour globally. Deterministic Rust code performs all schedule, filter, dedup, and policy checks without background polling of local LLMs.

## 2. WPF Tray Host & Startup Policy (`SON.Desktop`)

- **Tray Host ([`TrayService.cs`](file:///C:/AI/SON/SON.Desktop/Services/TrayService.cs))**: Exposes a Windows tray icon (`NotifyIcon`) with `Open SON Desktop`, `Pause All Automation`, `Resume Automation`, `Stop Active Runs Safely`, and `Exit SON Completely`. When **Continue running in system tray on close** is enabled, closing `MainWindow` hides the window cleanly while background routines remain active; clicking **Exit SON Completely** stops the child Rust backend (`BackendProcessManager`) cleanly.
- **Explicit Per-User Opt-In Startup ([`StartupManager.cs`](file:///C:/AI/SON/SON.Desktop/Services/StartupManager.cs))**: Disabled by default. When explicitly checked by the user in the Automation Center, adds `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\SON_Desktop` (`--tray`) without administrator privileges or hidden Windows services. Unchecking removes the key cleanly.
- **Honest Runtime Status**: When `IIpcClient.IsConnected` is false, [`AutomationViewModel`](file:///C:/AI/SON/SON.Desktop/ViewModels/AutomationViewModel.cs) displays `Backend Unavailable` rather than falsely claiming routines are actively running.
