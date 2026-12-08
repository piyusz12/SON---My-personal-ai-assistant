# SON V5.2 Frontend Architecture (`FRONTEND_ARCHITECTURE.md`)

**Milestone:** SON V5.2  
**Date:** 2026-12-08  

---

## 1. WPF `.NET 8` MVVM Preservation & Backend Freeze
- **Framework:** Strict `.NET 8` WPF (`SON.Desktop`); no web wrappers or alternative UI frameworks introduced.
- **Backend Freeze:** Zero modifications to Rust workspace crates (`crates/*`, `apps/son-backend`), Python workers (`python/*`), IPC contracts (`IIpcClient.cs`, `NamedPipeIpcClient.cs`), or schemas.
- **Presentation Separation:**
  - `Themes/` centralizes color tokens (`Tokens.Dark.xaml`, `Tokens.Light.xaml`), spacing (`Spacing.xaml`), typography (`Typography.xaml`), vector geometry (`Geometries.xaml`), and shared control templates (`Controls.xaml`).
  - `Controls/` provides composable `UserControl`s (`WorkspaceHeader`, `StatusBadge`, `MetricCard`, `EmptyState`, `AssistantAvatar`, `SkeletonLoader`).
  - `ViewModels/` binds strongly typed state, async IPC commands, and `ObservableCollection` data to Views via `DataTemplate`s in `App.xaml`.
  - Virtualizing containers (`VirtualizingStackPanel`, `VirtualizationMode="Recycling"`) power conversation lists, transcripts, workflow logs, and activity feeds without UI thread blocking.
