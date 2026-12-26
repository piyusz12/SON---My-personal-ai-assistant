# SON V8.4 — Unified Multi-Application Computer-Use Architecture

**Product:** SON (Rust backend + WPF .NET 8 desktop + Named Pipe IPC)  
**Scope:** Explicitly bounded to four supported Windows applications. No claim of universal Windows application support or OpenAI Skydive parity.

## 1. Supported Application Matrix

| `SupportedApp` | Detection Rule | Primary Adapter | Status |
|---|---|---|---|
| `chromium_browser` | `chrome.exe`, `msedge.exe`, `brave.exe`, `opera.exe` | `chromium_cdp_then_uia` | Supported (CDP read/navigate + UIA fallback) |
| `file_explorer` | `explorer.exe` or title `file explorer` | `windows_uia_win32` | Supported (window inspect, UIA read, validated filesystem ops) |
| `notepad` | `notepad.exe` or title ending ` - notepad` | `windows_uia_readback` | Supported (launch, UIA text entry + normalized readback verify) |
| `son_desktop` | `son.desktop` | `internal_ipc_commands` | Supported (internal IPC only) |
| `unsupported` | Everything else | `read_only_observe` | Explicitly rejected for autonomous mutation |

## 2. Architecture Flow

```mermaid
flowchart LR
    UI["WPF Live Session<br/>(Multi-App Computer Use Card)"] --> IPC["Named Pipe IPC<br/>(computer.* via multi_app_handlers.rs)"]
    IPC --> Core["son-core::multi_app_v84<br/>(SupportedApp, DialogAlert, Checkpoints)"]
    Core --> DB["Existing live_sessions.db<br/>(table: multi_app_tasks)"]
    Core --> Mem["In-Memory pending_payload<br/>(never persisted to SQLite)"]
    IPC --> WF["Existing WorkflowEngine &<br/>ApprovalManager (HMAC Arg Hash)"]
    IPC --> Router["Existing ExecutionRouter<br/>(read_file / create_file)"]
    IPC --> Browser["son-browser CDP<br/>(fenced DOM inspect)"]
    IPC --> Win["son-windows<br/>(WindowsComputerUse / UIA / Win32)"]
    IPC --> Kill["Existing Kill Switch<br/>(cancel_active_multi_app_on_kill)"]
```

## 3. New & Extended Files

- **Rust core:** [multi_app_v84.rs](file:///C:/AI/SON/crates/son-core/src/multi_app_v84.rs) — `SupportedApp`, `detect_supported_app`, `PerceptionSource`, `ComputerUseCapability`, `MultiAppStepStatus`, `DialogAlert`, `detect_unexpected_dialog`, `check_target_app_alive`, `should_retry_step`, `AppTransitionContext`, `MultiAppStepRecord`, `MultiAppTaskRecord`, `MultiAppCheckpointStore`, `build_multi_app_plan_steps`.
- **Rust core exports & live wiring:** [lib.rs](file:///C:/AI/SON/crates/son-core/src/lib.rs), [live_computer.rs](file:///C:/AI/SON/crates/son-core/src/live_computer.rs) (`LiveSessionManager.multi_app_store`).
- **Rust Windows readback fix:** [computer_use.rs](file:///C:/AI/SON/crates/son-windows/src/computer_use.rs) (whitespace-normalized strict UIA readback check for Windows 11 Notepad).
- **Rust IPC:** [multi_app_handlers.rs](file:///C:/AI/SON/crates/son-ipc/src/multi_app_handlers.rs), routed from [computer_use_handlers.rs](file:///C:/AI/SON/crates/son-ipc/src/computer_use_handlers.rs) and hooked into `trigger_atomic_kill_switch` inside [live_handlers.rs](file:///C:/AI/SON/crates/son-ipc/src/live_handlers.rs).
- **WPF Desktop:** [LiveComputerModels.cs](file:///C:/AI/SON/SON.Desktop/Models/LiveComputerModels.cs), [IIpcClient.cs](file:///C:/AI/SON/SON.Desktop/Services/IIpcClient.cs), [NamedPipeIpcClient.cs](file:///C:/AI/SON/SON.Desktop/Services/NamedPipeIpcClient.cs), [LiveComputerViewModel.cs](file:///C:/AI/SON/SON.Desktop/ViewModels/LiveComputerViewModel.cs), [LiveComputerView.xaml](file:///C:/AI/SON/SON.Desktop/Views/LiveComputerView.xaml).
- **Fixture test suite:** [v84_multi_app_computer_use.rs](file:///C:/AI/SON/crates/son-core/tests/v84_multi_app_computer_use.rs).

## 4. IPC Operations Added (`computer.*`)

| Action | Purpose | Approval / Safety Gate |
|---|---|---|
| `computer.activate_window` | Activate allowed window | Protected-window policy + Kill Switch |
| `computer.read_text` | UIA-first visible text read (OCR fallback) | Untrusted-content fencing & secret redaction |
| `computer.click_element` | Semantic UIA click | Unexpected-dialog halt + explicit `approval_id` + Kill Switch |
| `computer.enter_text` | UIA→WM_CHAR→SendInput + readback verify | Unexpected-dialog halt + explicit `approval_id` + Kill Switch |
| `computer.detect_dialogs` | Scan open windows for modal/error dialogs | Read-only; reports `requires_user_decision` |
| `computer.multi_app_status` | Live active app, foreground window, dialog, checkpoint | Read-only |
| `computer.plan_multi_app` | Observe source, summarize via local Ollama, checkpoint | Never writes files or types before approval |
| `computer.resolve_multi_app_approval` | Approve/reject & execute with independent verification | Pinned-HWND check + dialog check + HMAC arg binding |
| `computer.cancel_multi_app` | Cancel active task & revoke approval ticket | Terminal state clears in-memory payload |
| `computer.recover_multi_app` | Acknowledge interrupted `recovery_required` checkpoints | Clears payload & transitions to `cancelled` (no auto-replay) |

## 5. Perception & Step-Status Discipline

- Every observation tags its `PerceptionSource` (`browser_dom`, `windows_uia`, `accessibility_tree`, `win32_metadata`, `screen_capture_ocr`, `vision_model`, `internal_command`, `filesystem_read`), keeping direct observations distinct from model interpretations.
- Every step tracks an explicit `MultiAppStepStatus` (`pending`, `waiting_for_approval`, `running`, `completed`, `failed`, `unverified`, `needs_user_intervention`, `cancelled`).
- Retry policy (`should_retry_step`): ONLY read-only observation steps may retry once; consequential mutations (`ClickControl`, `EnterText`, `MouseClickCoordinate`, `KeyboardInput`, `FileOperation`) NEVER auto-retry.
