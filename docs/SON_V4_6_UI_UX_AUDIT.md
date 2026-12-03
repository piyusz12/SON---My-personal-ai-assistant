# SON V4.6 — Frontend UI/UX Audit (Phase 0)

**Date:** 2026-12-03  
**Scope:** `SON.Desktop` (`.NET 8` WPF) and `SON.Desktop.Tests`  
**Target Hardware:** Windows 11 x64 · AMD Ryzen 7 7840HS · NVIDIA RTX 4060 Laptop GPU (8 GB VRAM) · 16 GB RAM

---

## 1. Existing Navigation Architecture

- **Mechanism:** `INavigationService` / `NavigationService` maps `NavigationPage` enum values to singleton ViewModels resolved via `Microsoft.Extensions.DependencyInjection` in `App.xaml.cs`, rendered through `DataTemplate` mappings in `App.xaml`.
- **Previous `NavigationPage` Destinations (13):** `Home`, `Chat`, `Voice`, `Memory`, `Vision`, `Automation`, `Files`, `Code`, `Tasks`, `Workflows`, `Security`, `SystemHealth`, `Settings`.
- **Previous Gaps:**
  - Sidebar links were a flat, ungrouped scrollable list inside `MainWindow.xaml` (lines 326–848) with ~500 lines of copy-pasted `<Button.Template>` XAML instead of reusable styles.
  - `Computer Use` and `Browser Sessions` had no dedicated workspace or navigation items; they were compressed into the bottom-right sub-panel of `WorkflowsView.xaml`.
  - `Models` had no dedicated preference workspace despite the Rust backend exposing `model_list`, `model_set`, and `ModelResourceManager`.
  - `Activity and Audit` (unified notifications, approvals, diagnostics, and security events) was fragmented across `SecurityView`, `AutomationView`, `WorkflowsView`, and `SystemHealthView`.
  - `TasksView` (`TasksViewModel.cs`) executed a hardcoded `git status --short` step sequence and persisted only local mock steps to `agent_tasks.json`, duplicating real `WorkflowViewModel` functionality.

---

## 2. Current Screens & Functional Inventory

| Screen | Backend Wiring | Visual / Functional Findings |
|---|---|---|
| `MainWindow.xaml` | `MainWindowViewModel`, `TrayService`, `WindowBackdropHelper` | Mixed macOS-style traffic light dots (sidebar top-left) with Windows titlebar controls (top-right). Continuous 30fps forever `LivingAuroraStoryboard` drifting 3 radial orbs + cyber grid `DrawingBrush` caused unnecessary GPU/composition work when idle. No right contextual panel or centralized notification drawer. |
| `HomeView.xaml` | `HomeViewModel` (`hardware_telemetry`) | Displayed 4 hardware cards (`CPU`, `RAM`, `GPU`, `Active Model`) + hero prompt + 8 workspace shortcut buttons. Missing pending approval badge, active workflows/routines count, runtime mode indicator, system health state, and recent activity feed. Progress bar clip used fixed `Rect="0,0,250,5"` causing clipping mismatches on resize. |
| `ChatView.xaml` | `ChatViewModel` (`chat_send`) | Supported single linear session (`conv_desktop`), Stop/Cancel token, Copy message, and Tool result badges. Missing conversation switcher/history/search/rename/delete, Markdown/fenced-code block rendering with per-block copy, clear assistant activity phase indicator, and quick model selector. |
| `VoiceView.xaml` | `VoiceViewModel` (`voice_listen`, `voice_stop`) | **Critical binding bug:** `VoiceView.xaml` bound `InputDevices`, `SelectedInputDevice`, `OutputDevices`, `SelectedOutputDevice` which did **not** exist on `VoiceViewModel`. Unused forever rotating reticle + dancing equalizer bars ran continuously even when idle (`IsRecording == false`). |
| `WorkflowsView.xaml` | `WorkflowViewModel` (`workflow.*`, `browser.*`, `computer.*`) | Strong V4/V4.1 backend integration, but dense 3-column fixed ratio (`0.95* / 1.45* / 0.95*`) cramped narrow windows (`1280×720`) and overloaded the right column with events + computer use + browser sandbox + checkpoints simultaneously. |
| `AutomationView.xaml` | `AutomationViewModel` (`routine.*`, `automation.*`) | Strong V4.2 scheduler/trigger coverage, but `Grid.Row="2"` collision between content Grid and status footer TextBlock (`AutomationView.xaml:283`). Routine delete had no confirmation dialog. |
| `SystemHealthView.xaml` | `SystemHealthViewModel` (`system.health`, `system.diagnostics`, `system.recovery_action`, `diagnostics.*`) | Complete V4.5 subsystem telemetry, circuit breakers, and SHA-256 support bundle export, but mixed hardcoded dark hex colors (`#162238`, `#1E293B`, `#0F2D3A`) with `GlassCardBrush` and lacked virtualization on diagnostic records. |
| `SettingsView.xaml` | `SettingsViewModel` | Theme dropdown listed `"Midnight Dark (Default)"`, `"Slate Dark"`, `"OLED Black"` with **no Light theme**, **never applied theme changes to `Application.Current.Resources`**, and never restored saved `Theme` on startup. Hardcoded 7-model list instead of querying live `model_list`. Stated `"Python PydanticAI Backend"`. |
| `MemoryView.xaml` | `MemoryViewModel` (`memory_*`) | Clean search + add + delete, lacked confirmation dialog on delete and had legacy `#AARRGGBB` surface colors. |
| `VisionView.xaml` | `VisionViewModel` (`vision_analyze`, `camera_*`) | Clean privacy lock + GDI screen capture preview; preview `BitmapSource` retained full frame in memory and UI mixed `#0A0E17CC` literals. |
| `SecurityView.xaml` | `SecurityViewModel` (`security_status`, `approvals_list`, `approval_resolve`) | Functional inbox + audit trail; `Approve`/`Deny` executed directly without optional operator context or unified link to workflow/routine approvals. |
| `MiniCompanionWindow.xaml` | `MiniCompanionViewModel` | Useful quick overlay (`Ctrl+M`), ran continuous 30fps `MiniCompanionStoryboard` idle rotation. |

---

## 3. UI & Design-System Inconsistencies

1. **WPF `#AARRGGBB` Alpha-Order Defect in `App.xaml`:**  
   `App.xaml` lines 104–113 and multiple views used `#080C16F2`, `#121826B3`, `#162238DD` assuming RGBA order, whereas WPF parses `#AARRGGBB`. `#080C16F2` rendered as 3% alpha dark navy instead of 95% opaque surface.
2. **Hardcoded Inline Brushes & Copy-Pasted Templates:**  
   Sidebar navigation buttons repeated identical 38-line `<ControlTemplate>` blocks 11 times in `MainWindow.xaml`. Views bypassed semantic resources with hardcoded `#121826CC`, `#090E18CC`, `#020813`.
3. **Static vs. Dynamic Resource Bindings:**  
   Views referenced `{StaticResource ...}` instead of `{DynamicResource ...}`, blocking live Dark/Light theme switching without app restart.
4. **Excessive DropShadowEffect Usage & Continuous Storyboards:**  
   Nearly every `GlassCard`, `TextBox`, `Button`, `ComboBox`, and chat bubble carried a GPU `DropShadowEffect`, alongside two idle `Forever` Storyboards (`MainWindow` & `VoiceView`).
5. **Stale Python & V3 Copy:**  
   Multiple UI strings still claimed `"CYBER CORE • V3.0"`, `"NEURAL CORE V3"`, `"Python PydanticAI Backend"`, `"Python orchestrator"`, and `"SON V4.2"` (`TrayService.cs`).

---

## 4. Responsiveness & Layout Gaps

- Fixed horizontal grids (`4 columns` in `HomeView`, `3 columns` in `WorkflowsView` and `AutomationView`, fixed `340px` left column in `SystemHealthView`) lacked adaptive wrapping at `1280×720` or `1366×768` and during narrow snap states.
- `ProgressBar.Clip` in `HomeView.xaml` and `ChatView.xaml` used static geometry widths (`250px` / `400px`) instead of control template corner rounding.
- Right contextual details could not be collapsed independently from main page workflows.

---

## 5. Accessibility Gaps

- Missing `AutomationProperties.Name`, `AutomationProperties.HelpText`, and `AutomationProperties.LiveSetting` across custom `Button`/`Border`/`ListBox` controls and status pills.
- Custom button/card templates frequently lacked visible keyboard `FocusVisualStyle` indicators (`ListBoxItem` explicitly set `FocusVisualStyle="{x:Null}"`).
- Several status indicators relied on colored dots (`Ellipse`) or text color alone rather than combining explicit text labels, icons, and color.
- No **Reduced Motion** or **Font Scaling** user preference; destructive actions (deleting background routines, deleting memory facts, stopping active runs, clearing caches) lacked standardized confirmation dialogs.

---

## 6. Design-System & Component Opportunities (Reuse Plan)

**Worth Preserving:**
- Clean DI & MVVM separation (`CommunityToolkit.Mvvm`, `NavigationService`, `IIpcClient`, `IBackendProcessManager`, `IScreenCaptureService`, `TrayService`, `StartupManager`).
- High-performance binary-framed `NamedPipeIpcClient` (`ArrayPool<byte>` + `BinaryPrimitives` + direct UTF-8 `JsonSerializer.Deserialize`).
- Bounded UI polling with fingerprint diffing (`AutomationViewModel`, `HomeViewModel`) and incremental workflow event sequence polling (`WorkflowViewModel`).
- `SonPaths` per-user `%LOCALAPPDATA%\SON` isolation and zero-bypass `PolicyEngine` / `ApprovalManager` integration.
- All vector `<Geometry>` paths in `App.xaml`, refactored into `Themes/Geometries.xaml` plus missing V4.6 icons (browser, computer, models, bell, panel, chevron, sun/moon, info, warning).

**Target Refactor (SON V4.6):**
- Replace ad-hoc cyber-glass XAML with a structured multi-dictionary design system (`Tokens.Dark.xaml`, `Tokens.Light.xaml`, `Typography.xaml`, `Geometries.xaml`, `Controls.xaml`) powered by `ThemeService` using `DynamicResource`.
- Consolidate the shell into a Windows-native 3-zone workspace: Grouped Collapsible Left Sidebar · Adaptive Main Content Stage · Optional Collapsible Right Contextual Panel, plus centralized Notification & Approval Drawer and Confirmation Dialog.
