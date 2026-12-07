# SON V4.6 — Responsive Windows Layout Specification

## Supported Display Targets & Snap Geometry

| Target Size | Sidebar State | Right Context Panel | Grid & Shell Behavior |
|---|---|---|---|
| **1280 × 720** | Expanded (`236 px`) or Collapsed (`64 px`) | Collapsible (`292 px`) | Scrollable cards, wrapped action toolbars, zero clipped headers or modal overlays |
| **1366 × 768** | Expanded or Collapsed | Collapsible (`292 px`) | Fits laptop work area dynamically via `SystemParameters.WorkArea` in `OnSourceInitialized` |
| **1600 × 900** | Expanded (`236 px`) | Optional (`292 px`) | Comfortable multi-column workflows and spacious chat width (`MaxWidth=780`) |
| **1920 × 1080** | Expanded (`236 px`) | Optional (`292 px`) | Centered `MaxWidth` containers prevent ultra-wide text stretching |
| **Half-Screen Snap (`>= 650 × 480`)** | Auto-usable Collapsed (`64 px`) | Auto-collapsed below `1040 px` width | Preserves Windows 11 half-screen split (`683 px` on 1366p, `960 px` on 1920p) |

## Implementation Safeguards
- Fixed progress-bar clipping geometry widths (`Rect="0,0,250,5"`) were removed in favor of auto-stretching `ControlTemplate` track borders in `Themes/Controls.xaml`.
- Toolbars and status strips use `WrapPanel` + `TextTrimming="CharacterEllipsis"` instead of rigid horizontal clipping.
- `MainWindow.Window_SizeChanged` automatically hides `IsContextPanelOpen` below `1040 px` width so primary workspace content retains usable horizontal space without shrinking fonts.
- All scroll containers set `HorizontalScrollBarVisibility="Disabled"` with text wrapping to eliminate unwanted horizontal overflow.
