# SON V5.2 Reusable Component Library (`COMPONENT_LIBRARY.md`)

**Milestone:** SON V5.2  
**Date:** 2026-12-08  

---

## 1. Composite WPF UserControls (`SON.Desktop/Controls/`)

| Component | File(s) | Purpose & Token Bindings |
|---|---|---|
| `WorkspaceHeader` | [`WorkspaceHeader.xaml`](file:///C:/AI/SON/SON.Desktop/Controls/WorkspaceHeader.xaml) | Consistent header surface across workspaces (`Title`, `Subtitle`, optional `StatusText` badge, `ActionContent` presenter) |
| `StatusBadge` | [`StatusBadge.xaml`](file:///C:/AI/SON/SON.Desktop/Controls/StatusBadge.xaml) | Semantic dot + label pill (`Neutral`, `Accent`, `Success`, `Warning`, `Error`, `Info`) mapped dynamically to active theme tokens |
| `MetricCard` | [`MetricCard.xaml`](file:///C:/AI/SON/SON.Desktop/Controls/MetricCard.xaml) | Standardized summary statistic card (`Caption`, `Value`, `Subtitle`) |
| `EmptyState` | [`EmptyState.xaml`](file:///C:/AI/SON/SON.Desktop/Controls/EmptyState.xaml) | Centered icon box, clear headline, concise explanation, and optional primary CTA command |
| `AssistantAvatar` | [`AssistantAvatar.xaml`](file:///C:/AI/SON/SON.Desktop/Controls/AssistantAvatar.xaml) | Dynamic monogram or curated symbol emblem (`monogram`, `orb`, `prism`, `spark`, `compass`, `shield`) framed by subtle Accent -> SecondaryAccent gradient ring |
| `SkeletonLoader` | [`SkeletonLoader.xaml`](file:///C:/AI/SON/SON.Desktop/Controls/SkeletonLoader.xaml) | Lightweight static surface loading placeholder |

---

## 2. Shared Control Styles (`Themes/Controls.xaml`)
- **Surfaces:** `SectionCard`, `ElevatedCard`, `RecessedSurface`, `InteractiveCard`, `StatusPill`, `ApprovalCardContainer`, `ErrorBannerContainer`.
- **Buttons:** `PrimaryButton`, `SecondaryButton`, `InteractiveQuickTileButton`, `GhostButton`, `DangerButton`, `IconButton` with accessible `SonFocusVisualStyle` keyboard ring.
- **Inputs & Progressive Disclosure:** `TextBox`, `CheckBox`, `SonToggleSwitchStyle`, `ComboBox`, `ListBoxItem`, `ProgressBar`, `Slider`, and `Expander`.
