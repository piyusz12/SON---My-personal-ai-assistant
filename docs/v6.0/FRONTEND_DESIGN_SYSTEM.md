# SON V6.0 Frontend Design System (`SON.Desktop`)

## Architecture & Themes

`SON.Desktop` targets **.NET 8.0 Windows WPF** with MVVM (`CommunityToolkit.Mvvm`) and dual dynamic theme tokens:
- **Obsidian Dark** ([Tokens.Dark.xaml](file:///C:/AI/SON/SON.Desktop/Themes/Tokens.Dark.xaml))
- **Porcelain Light** ([Tokens.Light.xaml](file:///C:/AI/SON/SON.Desktop/Themes/Tokens.Light.xaml))

All new V6 Coworker workspaces (`MyWorkView`, `GoalsProjectsView`), upgraded permission controls (`ConnectorsView`), and memory lifecycle buttons (`MemoryView`) consume shared `SectionCard`, `RecessedSurface`, `PrimaryButton`, `SecondaryButton`, `DangerButton`, `MetricCard`, and `WorkspaceHeader` tokens directly without hardcoded palette colors, verified by STA rendering tests in `V52DesignSystemTests` and `V6CoworkerUiTests`.
