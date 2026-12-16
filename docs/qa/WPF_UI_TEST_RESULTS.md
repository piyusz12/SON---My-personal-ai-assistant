# WPF Frontend & Visual QA Test Results (Phase 7)

- **Framework:** .NET 8 (`net8.0-windows`) WPF + `CommunityToolkit.Mvvm` 8.4.2 + `SON.Desktop.Tests` (xUnit 2.5.3)
- **Status:** **PASS**

## 1. Automated Desktop Build & Unit/UI Tests

- `dotnet restore SON.sln`: **Exit 0** (`5f2e572` baseline restore)
- `dotnet build SON.sln -c Release --no-restore -m:1 /nodeReuse:false`: **Exit 0**, **0 Warnings**, **0 Errors**
- `dotnet test SON.Desktop.Tests\SON.Desktop.Tests.csproj -c Release --no-build`: **85 passed, 0 failed, 0 skipped (Total: 85)** (`2s`)
  - Covers `MainWindowViewModel`, `HomeViewModel`, `ChatViewModel` streaming/cancellation/markdown segments, `VoiceViewModel`, `MemoryViewModel`, `WorkflowViewModel`, `AutomationViewModel`, `BrowserSessionsViewModel`, `ComputerUseViewModel`, `ProvidersViewModel`, `ConnectorsViewModel` (3-tier permissions + `IsSafeAuthorizeUri` browser OAuth validation via `Test62`), `ModelsViewModel` doc launch validation, `NamedPipeIpcClient`/`BackendProcessManager` hardening, Apple Liquid Glass token translucency & live swap (`Test63`), `MiniCompanionWindow` transparent glass + compact Dynamic-Island pill layout (`Test64`), `MyWorkViewModel`, `GoalsProjectsViewModel`, `SystemHealthViewModel`, `SettingsViewModel` (theme/accent persistence + dynamic telemetry), WPF `WindowAutomationPeer` attachment, and `Test61` layout measurement across `960x700`, `1280x720`, `1366x768`, `1600x900`, `1920x1080`, and `2560x1440` in both Obsidian Dark and Porcelain Light with zero horizontal overflow.

## 2. Live Desktop Application Visual QA (`SON.Desktop.exe --visual-qa-dir`, Latest Liquid Glass Build)

Launched the compiled Release executable (`SON.Desktop\bin\Release\net8.0-windows\SON.Desktop.exe`) inside an isolated `SON_ROOT_DIR`, auto-spawning `target\release\son-backend.exe` over authenticated Named Pipe (`\\.\pipe\son_desktop_ipc`):

- **Runtime Result:** `ExitCode=0`, elapsed `18s`, **36 live PNG captures** (`15` Obsidian Dark `1366x840`, `15` Porcelain Light `1366x840`, `3` Compact `1280x720`, `3` `MiniCompanionWindow` — Expanded Dark, Compact Glass Pill Dark, Expanded Light).
- **Crash / Dispatcher / Visual QA Errors:** None (`crash.log`, `crash_dispatcher.log`, `visual_qa_error.log` absent; `app_lifecycle.log` recorded `OnStartup started -> MainWindow.Loaded -> MainWindow shown successfully`).
- **Visual Defects Caught & Re-Verified Live on Screen:**
  - `dark_Home.png`: Verified isolated `Owner` identity with zero developer DB leak (`BUG-QA-001`).
  - `dark_Chat.png`: Verified clean centered `SON` Starter Deck without double greeting (`BUG-QA-004`).
  - `dark_SystemHealth.png`: Verified `SYSTEM HEALTH` card label and concise `healthy (3 ready)` without truncation (`BUG-QA-003`).
  - `light_Settings.png`: Verified `SON Desktop V6.0` header and `Porcelain Light` theme dropdown sync (`BUG-QA-002`).
  - `dark_GoalsProjects.png` & `dark_MyWork.png`: Verified structured empty-state guidance (`BUG-QA-005`).
- **Note on High-DPI:** `App.xaml.cs` capture helper multiplies bounds by `VisualTreeHelper.GetDpi(mainWindow)` (`DpiScaleX`/`DpiScaleY`); display-independent WPF XAML layouts scale cleanly without fixed pixel clipping, while manual multi-monitor per-DPI scale switching (e.g. 125%/150% Windows session change) was not interactively dragged across physical monitors in headless CLI runs.
