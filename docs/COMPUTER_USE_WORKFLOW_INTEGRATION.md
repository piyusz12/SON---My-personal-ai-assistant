# SON V4.1 — Workflow Engine, IPC & Desktop Integration

## 1. Unified Execution & Tool Registry Integration

- All 20 browser (`browser.*`) and Windows desktop (`computer.*`) operations are registered inside [`crates/son-core/src/computer_use_tools.rs`](file:///C:/AI/SON/crates/son-core/src/computer_use_tools.rs) under `DefensiveToolRegistry` (`ToolCategory::Browser`, `ToolCategory::Windows`, `ToolCategory::Vision`).
- Non-idempotent browser and Windows mutating steps are registered in [`is_known_non_idempotent_tool`](file:///C:/AI/SON/crates/son-workflow/src/validator.rs) so startup crash recovery in `WorkflowEngine` transitions interrupted steps into `RecoveryRequired` instead of silently re-submitting external forms or uploads.
- `WorkflowEngine::run_single_step` resolves validated `{{step_id.field}}` dependency templates prior to ticket verification and passes the resolved arguments to `WorkflowSecurityCoordinator::mint_execution_ticket` only after verifying the persisted HMAC binding over the planned arguments.

## 2. Authenticated IPC Contract (`crates/son-ipc`)

[`crates/son-ipc/src/computer_use_handlers.rs`](file:///C:/AI/SON/crates/son-ipc/src/computer_use_handlers.rs) exposes schema-versioned (`"1.0"`), actor-authorized (`SecurityPolicyEngine::is_user_authorized`), `SON_IPC_TOKEN`-gated actions across Named Pipe, WebSocket, and HTTP:

| Action | Responsibility |
|---|---|
| `browser.create_session` / `browser.close_session` | Provision and tear down isolated CDP Chromium sessions |
| `browser.list_sessions` / `browser.list_tabs` / `browser.get_status` | Query active isolated sessions, open tabs, and installed browsers |
| `browser.inspect_tab` | Extract redacted DOM metadata, wrapped text, and safety flags |
| `computer.list_windows` / `computer.inspect_window` | Enumerate visible windows and UIA controls (secrets redacted) |
| `computer.capture` | Save verified HWND JPEG frame into `<data_dir>/captures/` |
| `computer.get_capabilities` / `computer.get_status` | Consolidated status snapshot for the WPF Computer Use panel |

## 3. WPF Desktop Computer Use Panel (`SON.Desktop`)

- [`ComputerUseModels.cs`](file:///C:/AI/SON/SON.Desktop/Models/ComputerUseModels.cs), [`IIpcClient.cs`](file:///C:/AI/SON/SON.Desktop/Services/IIpcClient.cs), [`NamedPipeIpcClient.cs`](file:///C:/AI/SON/SON.Desktop/Services/NamedPipeIpcClient.cs), [`WorkflowViewModel.cs`](file:///C:/AI/SON/SON.Desktop/ViewModels/WorkflowViewModel.cs), and [`WorkflowsView.xaml`](file:///C:/AI/SON/SON.Desktop/Views/WorkflowsView.xaml) display active isolated browser sessions/tabs, active windows, safety/injection badges (`SafetySummary`), captured screenshot paths, and enriched `ActionTargetSummary` context on pending High-risk approvals.
