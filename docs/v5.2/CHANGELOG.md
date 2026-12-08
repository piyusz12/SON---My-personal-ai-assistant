# SON V5.2 Changelog (`CHANGELOG.md`)

## V5.2.0 — 2026-12-08
### Highlights
- **Visual Identity & Themes:** Introduced **SON Obsidian** (`#0B1020`, SON Teal `#35D6C4`, Violet `#8B7CFF`) and **SON Porcelain** (`#F5F7FB`, `#2867E8`) themes plus **System Default** detection.
- **Dynamic Accent Palette:** Added live switching across 7 curated swatches + validated custom hex with automated WCAG AA text/button contrast enforcement (`ThemeService.cs`).
- **Component Library:** Added reusable UserControls under `SON.Desktop/Controls/` (`WorkspaceHeader`, `StatusBadge`, `MetricCard`, `EmptyState`, `AssistantAvatar`, `SkeletonLoader`).
- **Shell & Workspaces Redesigned:** Transformed `MainWindow` navigation, Home, Chat, Voice, Memory, Assistant Identity (Live Preview + Avatar/Preset cards), Workflows, Automation, Browser, Computer Use, Models & Providers (with `LocalOnly`/`Hybrid`/`CloudPowered` mode cards), Connectors, Skills, System Health, Activity & Audit, Security, Privacy, and 12-section Settings.
- **Visual QA & Testing:** Added 7 V5.2 tests (`Test43`–`Test49`, total **75/75 passing** in Release `.NET 8`) and captured/inspected 29 live screenshots across Dark, Light, and `1280×720` layouts.
