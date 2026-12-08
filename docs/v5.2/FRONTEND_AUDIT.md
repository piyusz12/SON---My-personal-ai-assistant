# SON V5.2 Frontend Audit (`FRONTEND_AUDIT.md`)

**Date:** 2026-12-08  
**Branch:** `rustification`  
**Scope:** Strictly frontend (`SON.Desktop`, `SON.Desktop.Tests`); Rust crates, Python workers, and IPC contracts are **frozen**.

---

## 1. Audited Codebase Inventory

- **Shell & Entry Point:** [`App.xaml`](file:///C:/AI/SON/SON.Desktop/App.xaml), [`App.xaml.cs`](file:///C:/AI/SON/SON.Desktop/App.xaml.cs), [`MainWindow.xaml`](file:///C:/AI/SON/SON.Desktop/Views/MainWindow.xaml) (`68.9 KB`), [`MainWindow.xaml.cs`](file:///C:/AI/SON/SON.Desktop/Views/MainWindow.xaml.cs), [`MainWindowViewModel.cs`](file:///C:/AI/SON/SON.Desktop/ViewModels/MainWindowViewModel.cs).
- **Theme & Style Dictionaries (`SON.Desktop/Themes/`):** `Tokens.Dark.xaml`, `Tokens.Light.xaml`, `Geometries.xaml`, `Typography.xaml`, `Controls.xaml`.
- **Services (`SON.Desktop/Services/`):** `ThemeService.cs`, `NavigationService.cs`, `NamedPipeIpcClient.cs`, `BackendProcessManager.cs`, `NotificationCenterService.cs`, `ConfirmationService.cs`, `WindowBackdropHelper.cs`, `TrayService.cs`, `StartupManager.cs`, `ScreenCaptureService.cs`.
- **Views & ViewModels:** `Home`, `Chat`, `Voice`, `Memory`, `AssistantIdentity`, `Onboarding`, `Providers`, `Models`, `Connectors`, `Skills`, `PrivacyPermissions`, `Workflows`, `Automation`, `BrowserSessions`, `ComputerUse`, `Vision`, `SystemHealth`, `ActivityAndAudit`, `Settings`, `Security`, `Files`, `Code`, `Tasks`, plus `MiniCompanionWindow`.
- **Tests (`SON.Desktop.Tests/`):** `DesktopTests.cs`, `V46UiTests.cs`, `V5PlatformUiTests.cs`, `DesktopBenchmarks.cs`.

---

## 2. Identified UI / UX & Architecture Defects (Baseline V5.1 -> V5.2)

1. **Outdated V4.6 Design Tokens & Missing Dynamic Accent Engine:**
   - `Tokens.Dark.xaml` & `Tokens.Light.xaml` used older V4.6 cobalt colors (`#0B0F17`, `#2563EB`) rather than V5.2 **SON Obsidian** (`#0B1020`, `#0E1424`, `#141D2E`, `#1B2638`, teal `#35D6C4`, violet `#8B7CFF`) and **SON Porcelain** (`#F5F7FB`, `#EDF1F7`, `#FFFFFF`, `#182238`, `#2867E8`).
   - `ThemeService` lacked **System Default** OS light/dark tracking and customizable **Accent Color** live updates.
2. **Telemetry-Heavy Home Screen (`HomeView.xaml`):**
   - Placed CPU/RAM/GPU/VRAM progress cards and workflow/approval counters directly on the landing dashboard, pushing recent activity down and making Home feel like an infrastructure monitor rather than a calm personal AI workspace.
3. **Oversized Shell File (`MainWindow.xaml` — `68.9 KB`):**
   - Sidebar lacks a quick Assistant Profile selector, direct `+ New Chat` action, Help/About entry, and clean grouping aligned to V5.2 (`Main`, `Productivity`, `System`, bottom utilities).
4. **Lack of Shared Composite UserControls:**
   - Repeated header cards, metric boxes, status badges, empty states, and confirmation/toast chrome were authored inline in individual `.xaml` views instead of reusable `SON.Desktop/Controls/*` UserControls.
5. **Progressive Disclosure Gaps:**
   - Settings categories grouped several domains (`DomainLinks`, missing dedicated `Appearance` accent picker, `Chat`, `Notifications`, `Keyboard Shortcuts`, `Advanced`).
   - `ProvidersView` displayed advanced routing and base URLs/fallback IDs at the same flat visual weight as primary provider connection controls.
   - `AssistantIdentityView` lacked avatar gallery selection, clickable personality preset cards, and a real-time Live Preview card.
   - `ChatView` message hierarchy used boxed cards on every assistant reply instead of clean reading flow, lacked rich Markdown list/heading/table clarity and collapsible conversation rail control.

---

## 3. V5.2 Implementation Plan (Backend Unchanged)

1. Implement **Obsidian Dark**, **Porcelain Light**, **System Default**, and dynamic **8-option Accent System** in `ThemeService.cs` + `Tokens.*.xaml` + `Typography.xaml`.
2. Build shared reusable component library under `SON.Desktop/Controls/` (`WorkspaceHeader`, `StatusBadge`, `MetricCard`, `EmptyState`, `AssistantAvatar`, `SkeletonLoader`).
3. Redesign `MainWindow` shell (profile selector in sidebar, `+ New Conversation`, Help/About modal, toast host, top bar hierarchy, keyboard shortcuts `Ctrl+N`, `Ctrl+B`, `Ctrl+K`, `Ctrl+J`, `Ctrl+,`).
4. Redesign Core views (`Home`, `Chat`, `Voice`, `Memory`, `AssistantIdentity`), Productivity views (`Workflows`, `Automation`, `BrowserSessions`, `ComputerUse`), Platform views (`Providers`, `Models`, `Connectors`, `Skills`, `SystemHealth`, `ActivityAndAudit`, `Security`), and **12-section Settings**.
5. Expand `SON.Desktop.Tests`, execute full `.NET 8 Release` build/tests, launch `SON.Desktop.exe` across resolutions and dark/light modes for real screenshot Visual QA, fix visual issues, and deliver all 12 `docs/v5.2/*.md` reports.
