# SON V4.6 — Design System Specification

**Identity:** *SON Obsidian (Dark)* & *SON Porcelain (Light)*  
**Platform:** Windows 11 x64 WPF (`.NET 8`), Fluent-aligned, calm high-density AI workspace.

---

## 1. Design Principles

1. **Calm Precision:** Layered matte surfaces and crisp `1px` hairline borders replace heavy neon glows, floating background orbs, and gratuitous drop shadows.
2. **Honest State Communication:** Every status indicator pairs **Icon + Explicit Text Label + Semantic Color** (never color alone). Unavailable metrics or models explicitly read `"Unavailable"` or `"Not Installed"`.
3. **Native Windows Ergonomics:** Single Windows caption bar, standard resize/snap behavior down to `650×480` (compatible with 1366px half-screen split), clean tray & notification integration, keyboard-first navigation (`Ctrl+K`, `Ctrl+B`, `Ctrl+M`, `Ctrl+J`, `Ctrl+1..9`, `Tab` focus rings).
4. **Motion With Purpose:** Zero continuous idle animations. Subtle short feedback only when not in Reduced Motion mode; audio/progress indicators animate strictly during active recording/streaming.

---

## 2. Semantic Color Tokens (`DynamicResource`)

### Dark Theme (`Themes/Tokens.Dark.xaml` — SON Obsidian)

| Semantic Token | Hex (`#AARRGGBB`) | Role |
|---|---|---|
| `AppBackgroundBrush` | `#FF0B0F17` | Main window canvas |
| `SidebarBackgroundBrush` | `#FF0E131D` | Left navigation rail |
| `SurfaceBrush` | `#FF131926` | Primary cards & panels |
| `ElevatedSurfaceBrush` | `#FF1A2233` | Elevated drawers, inputs, modals |
| `SubtleSurfaceBrush` | `#FF0F1520` | Recessed code/preview boxes |
| `TextPrimaryBrush` | `#FFF1F5F9` | Primary headings & body copy (~15.5:1 contrast) |
| `TextSecondaryBrush` | `#FFB8C4D4` | Descriptions, subtitles (~9.2:1 contrast) |
| `TextMutedBrush` | `#FF7D8DA3` | Metadata, timestamps, section headers (~4.7:1 contrast) |
| `TextOnAccentBrush` | `#FFFFFFFF` | Foreground on accent-filled buttons |
| `BorderBrush` | `#FF232E42` | Standard `1px` divider / card stroke |
| `BorderStrongBrush` | `#FF33435E` | Focused / hovered container stroke |
| `AccentBrush` | `#FF2563EB` | Primary interactive accent (Restrained Cobalt) |
| `AccentHoverBrush` | `#FF3B82F6` | Primary button hover |
| `AccentPressedBrush` | `#FF1D4ED8` | Primary button pressed |
| `AccentSubtleBrush` | `#242563EB` | Selected nav pill & focus tint |
| `AccentTextBrush` | `#FF60A5FA` | Accent text/icons on dark surface |
| `HoverBrush` | `#FF1B2436` | Row / tile / nav item hover |
| `SelectedBrush` | `#FF1E2B42` | Selected list / nav row |
| `SuccessBrush` / `SuccessSubtleBrush` | `#FF10B981` / `#1E10B981` | Healthy, Verified, Approved |
| `WarningBrush` / `WarningSubtleBrush` | `#FFF59E0B` / `#22F59E0B` | Awaiting Approval, Degraded, Caution |
| `ErrorBrush` / `ErrorSubtleBrush` | `#FFEF4444` / `#22EF4444` | Failed, Blocked, Denied, Destructive |
| `InfoBrush` / `InfoSubtleBrush` | `#FF38BDF8` / `#1E38BDF8` | Running, Active Telemetry, Info |
| `DisabledBrush` / `DisabledTextBrush` | `#FF161D2B` / `#FF536175` | Disabled controls |

### Light Theme (`Themes/Tokens.Light.xaml` — SON Porcelain)

| Semantic Token | Hex (`#AARRGGBB`) | Role |
|---|---|---|
| `AppBackgroundBrush` | `#FFF5F7FA` | Main light workspace background |
| `SidebarBackgroundBrush` | `#FFEDF1F7` | Left navigation rail |
| `SurfaceBrush` | `#FFFFFFFF` | Cards & workspace containers |
| `ElevatedSurfaceBrush` | `#FFFFFFFF` | Modals, drawers, dropdown popups |
| `SubtleSurfaceBrush` | `#FFF1F5F9` | Code blocks & input wells |
| `TextPrimaryBrush` | `#FF0F172A` | Primary ink (~16.5:1 contrast) |
| `TextSecondaryBrush` | `#FF334155` | Supporting prose (~9.7:1 contrast) |
| `TextMutedBrush` | `#FF64748B` | Section captions & timestamps (~4.8:1 contrast) |
| `TextOnAccentBrush` | `#FFFFFFFF` | Text inside Accent buttons |
| `BorderBrush` | `#FFD8E0EC` | Crisp `1px` light divider |
| `BorderStrongBrush` | `#FFB8C5D6` | Hover / focus border |
| `AccentBrush` | `#FF1D4ED8` | Accessible deep cobalt on light surfaces |
| `AccentHoverBrush` | `#FF2563EB` | Hover state |
| `AccentPressedBrush` | `#FF1E40AF` | Pressed state |
| `AccentSubtleBrush` | `#161D4ED8` | Active nav highlight |
| `AccentTextBrush` | `#FF1D4ED8` | Accent text/icons on white cards |
| `HoverBrush` | `#FFE6ECF5` | Subtle hover fill |
| `SelectedBrush` | `#FFDCE6F7` | Active row fill |
| `SuccessBrush` / `SuccessSubtleBrush` | `#FF059669` / `#16059669` | Verified / Approved |
| `WarningBrush` / `WarningSubtleBrush` | `#FFD97706` / `#18D97706` | Pending Approval / Degraded |
| `ErrorBrush` / `ErrorSubtleBrush` | `#FFDC2626` / `#16DC2626` | Error / Rejected / Danger |
| `InfoBrush` / `InfoSubtleBrush` | `#FF0284C7` / `#160284C7` | Running / Info |
| `DisabledBrush` / `DisabledTextBrush` | `#FFE2E8F0` / `#FF94A3B8` | Disabled controls |

---

## 3. Typography Scale (`Themes/Typography.xaml`)

- **Primary Sans:** `Segoe UI Variable Display, Segoe UI Variable Text, Segoe UI, sans-serif`
- **Monospace Code / Logs / Telemetry IDs:** `Cascadia Mono, Cascadia Code, Consolas, monospace`
- **Dynamic Font Scaling:** Exposed via numeric `FontScaleMultiplier` (`0.9` Compact, `1.0` Standard, `1.12` Comfortable) stored in `SettingsViewModel` and applied cleanly without distorting layout geometry.

| Style Key | Size | Weight | Usage |
|---|---|---|---|
| `PageTitleTextStyle` | `22` | `SemiBold` | Top screen title |
| `SectionTitleTextStyle` | `15` | `SemiBold` | Card / column headers |
| `SubSectionHeaderTextStyle` | `11` | `Bold` | Uppercase sidebar/section micro-headers |
| `BodyTextStyle` | `13.5` | `Normal` | Standard readable prose |
| `SecondaryTextStyle` | `12.5` | `Normal` | Descriptions & subtitles |
| `LabelTextStyle` | `12` | `Medium` | Form labels & control captions |
| `MetadataTextStyle` | `11` | `Normal` | Timestamps, counts, helper hints |
| `MetricValueTextStyle` | `22` | `Bold` | KPI figures (`CPU`, `RAM`, counts) |
| `CodeTextStyle` | `12` | `Normal` | Monospace snippets, args, audit rows |

---

## 4. Spacing, Radii & Responsive Breakpoints

- **Spacing Scale (`4px` grid):** `4`, `8`, `12`, `16`, `20`, `24`, `32`.
- **Corner-Radius Scale:**
  - `6` (badges, compact chips, scrollbars)
  - `8` (buttons, inputs, dropdowns, sidebar nav rows)
  - `12` (cards, approval cards, chat bubbles, side inspector)
  - `16` (modal overlays, floating companion shell)
- **Layout Dimensions:**
  - Sidebar Expanded: `236 px` · Collapsed: `64 px`
  - Right Contextual Inspector: `300 px` (collapsible `0 px`)
  - Window Default: `1366 × 820` · Minimum: `650 × 480` (supports half-screen Windows Snap on 1366px and 1920px displays).
- **Responsive Breakpoints:**
  - `< 1040 px` (Compact / half-screen): Auto-hides/overlaps optional right context panel or stacks multi-column grids (`UniformGrid` / `WrapPanel` cards) gracefully; horizontal overflow disabled.
  - `1280 × 720` & `1366 × 768`: Clean expanded/compact sidebar + main workspace with zero clipped headers or dialogs.
  - `1600 × 900` & `1920 × 1080`: Full 3-zone shell (`Sidebar + Main Stage + Optional Context Panel`) comfortably balanced.

---

## 5. Reusable WPF Component Library (`Themes/Controls.xaml` & `Views/Controls/`)

1. **Buttons:** `PrimaryButtonStyle`, `SecondaryButtonStyle`, `GhostButtonStyle`, `DangerButtonStyle`, `IconButtonStyle` (consistent focus visual ring).
2. **Navigation Items:** `SidebarNavRadioStyle` & `SidebarGroupHeaderStyle` (icon + label + active vertical bar + collapsed tooltip).
3. **Containers:** `SectionCardStyle`, `ElevatedCardStyle`, `RecessedSurfaceStyle`.
4. **Inputs & Selection:** `SonTextBoxStyle`, `SonSearchBoxStyle`, `SonComboBoxStyle`, `SonToggleSwitchStyle` (accessible CheckBox toggle switch), `SonFilterChipStyle`.
5. **Status & Badges:** `StatusPillStyle`, `SeverityBadgeControl` (Semantic icon + label), `MetricTileStyle`, `LinearProgressStyle` (rounded without static pixel clipping).
6. **States & Overlays:** `EmptyStateCard`, `LoadingStateBar`, `ErrorBanner`, `ApprovalActionCard`, `ConfirmationDialogOverlay`, `NotificationDrawer`, `DataRowBorderStyle`, `TimelineItemStyle`.
