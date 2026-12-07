# SON V4.6 — Product & UX Architecture

**Desktop Shell:** `.NET 8` WPF (`SON.Desktop`)  
**Backend:** Native Rust (`apps/son-backend`, 18 workspace crates) over Authenticated Windows Named Pipe IPC (`\\.\pipe\son_desktop_ipc`).

---

## 1. Architectural Strategy

SON V4.6 unifies previously fragmented V3–V4.5 subsystems into a single cohesive personal AI workspace without altering or duplicating backend services, IPC schemas, `PolicyEngine` rules, or approval tokens.

### Three-Zone Desktop Shell (`MainWindow.xaml` + `MainWindowViewModel.cs`)
1. **Left Navigation Sidebar (`236 px` expanded / `64 px` collapsed):**
   - Persistently remembers collapse state via `ThemeService`.
   - Organized into 4 functional domains: **Primary**, **Automation**, **System**, **Preferences**.
   - Single reusable `SidebarNavButtonStyle` driven by `SonProps.Icon` & `SonProps.IsNavSelected`.
2. **Main Workspace Stage:**
   - Single native Windows caption bar (replaced conflicting macOS traffic lights).
   - Breadcrumb title + active runtime mode badge + `Ctrl+K` Command Palette + Backend connectivity status pill + Notification bell badge + Right Context Panel toggle (`Ctrl+J`).
   - Workspace views rendered via `DataTemplate` binding against singleton ViewModels.
3. **Optional Right Contextual Inspector (`292 px` collapsible):**
   - Surfaces live workspace description, pending approval & unread alert counts, real CPU/RAM/VRAM/Model snapshot, and quick jumps; auto-collapses when window width falls below `1040 px`.

---

## 2. Shared Frontend Coordination Services

- **`ThemeService` (`IThemeService`):** Runtime switching between `Obsidian Dark` (`Tokens.Dark.xaml`) and `Porcelain Light` (`Tokens.Light.xaml`), dynamic font scaling (`Compact` / `Standard` / `Comfortable`), `ReducedMotion`, and sidebar persistence in `%LOCALAPPDATA%\SON\data\app_settings.json`.
- **`NotificationCenterService`:** Bounded (`150` entries) notification store aggregating workflow, routine, resource pressure, backend recovery, and approval events. Enforces strict non-dismissible approval gates (`ClearNotification` marks read only and never resolves/hides pending approvals).
- **`ConfirmationService` (`IConfirmationService`):** Modal confirmation overlay (`ESC` cancels cleanly) guarding destructive actions (routine delete, fact delete, conversation delete, screenshot cache clear).
- **Direct Rust IPC Bindings Added (`IIpcClient` / `NamedPipeIpcClient`):**
  - `ListModelsAsync()` -> `"model_list"`
  - `GetVoiceDevicesAsync()` -> `"voice_devices"`
  - `GetSttCapabilitiesAsync()` -> `"stt_capabilities"`
  - `VoiceSpeakAsync()` -> `"voice_speak"`
  - `CreateBrowserSessionAsync()` -> `"browser.create_session"`
