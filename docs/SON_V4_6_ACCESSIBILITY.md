# SON V4.6 — Accessibility Standards & Implementation

## Keyboard Navigation & Focus
- Custom `SonFocusVisualStyle` applied across buttons, checkboxes, toggle switches, combo boxes, and `ListBoxItem` controls (`FocusVisualStyle="{x:Null}"` removed).
- Global shortcuts (`Ctrl+K`, `Ctrl+B`, `Ctrl+J`, `Ctrl+M`, `Ctrl+1..9`, `Ctrl+0`, `Ctrl+,`, `F5`, `Escape`) predictably navigate workspaces and close topmost overlays.
- Logical visual tab progression inside headers, forms, composers, and modal dialogs.

## Screen Reader & Semantic Labeling
- Explicit `AutomationProperties.Name` set on icon-only buttons, sidebar destinations, search inputs, chat composer, and window caption controls.
- Clear text contrast across both themes (`>= 4.5:1` for muted captions, `>= 9:1` for primary/secondary prose).

## Non-Color Status Redundancy
- Connection status pills combine status dot + explicit text (`Online` / `Offline`).
- Tool and approval badges combine severity border, label (`Tool`, `Risk`, `Succeeded`/`Failed`, `Not Installed`/`Ready`), and contrast.
- Notifications include category pill, title, severity icon key, timestamp, and explicit text message.

## User Preferences & Confirmation Safety
- **Typography Scaling:** `Compact (0.92×)`, `Standard (1.0×)`, `Comfortable (1.12×)` in Settings via `ThemeService`.
- **Reduced Motion:** Continuous idle animations (`LivingAuroraStoryboard`, perpetual rotating voice reticles, idle `MiniCompanionStoryboard` loops) were eliminated; active audio/loading bars render strictly when work is active.
- **Destructive Action Confirmation:** Deleting conversations, deleting memory facts, deleting background routines, and clearing screenshot caches route through `ConfirmationService`.
