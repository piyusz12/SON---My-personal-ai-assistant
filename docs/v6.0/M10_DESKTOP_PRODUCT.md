# Milestone 10 — WPF Coworker Desktop Product (`M10_DESKTOP_PRODUCT`)

**Status:** Complete & Verified  
**Primary Projects:** `SON.Desktop` (.NET 8 WPF), `SON.Desktop.Tests`

## Delivered Capabilities

1. **Coworker Workspaces (`MyWorkView`, `GoalsProjectsView`)**
   - `MyWorkView` ([MyWorkView.xaml](file:///C:/AI/SON/SON.Desktop/Views/MyWorkView.xaml), [MyWorkViewModel.cs](file:///C:/AI/SON/SON.Desktop/ViewModels/MyWorkViewModel.cs)): surfaces pending HITL approvals (approve/deny), overdue goals, unavailable services, background posture, and a live disk-backed **Artifact Structural Verifier** (`research.verify_artifact`).
   - `GoalsProjectsView` ([GoalsProjectsView.xaml](file:///C:/AI/SON/SON.Desktop/Views/GoalsProjectsView.xaml), [GoalsProjectsViewModel.cs](file:///C:/AI/SON/SON.Desktop/ViewModels/GoalsProjectsViewModel.cs)): manages profile-scoped Projects, Goals, Milestones with auto progress rollup, and `Goal -> Execution Plan` conversion.

2. **Scoped Connector Permissions & Memory Governance**
   - `ConnectorsView` / `ConnectorsViewModel`: exposes 3-tier scoped trust (`read_only`, `ask_every_time`, `allow_specific_actions`) and operation allowlists backed by `connector.set_permission_policy`.
   - `MemoryView` / `MemoryViewModel`: adds `Pin Memory` (`memory.pin`) and `Exclude from Recall` (`memory.exclude`) buttons alongside edit and category wipe controls.

3. **Explicit UI Close vs. Tray Residency (`MainWindow.xaml.cs`)**
   - Minimizing/hiding MainWindow to the system tray transitions backend runtime posture to `ui_closed_tray_resident_background_active` via `runtime.set_posture`.

## Verification

- Verified across **80/80 unit & STA UI tests** (`SON.Desktop.Tests`, including `V6CoworkerUiTests` rendering in both Obsidian Dark and Porcelain Light themes).
