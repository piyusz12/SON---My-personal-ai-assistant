# SON V5.2 Design System (`DESIGN_SYSTEM.md`)

**Milestone:** SON V5.2  
**Date:** 2026-12-08  

---

## 1. Visual Philosophy: Simple on the Surface, Powerful Underneath
- Designed with Fluent 2 calm surface layering, Linear clarity, Raycast interaction speed (`Ctrl+K`, `Ctrl+N`, `Ctrl+B`), and Notion readability.
- Neutral canvas surfaces establish depth without heavy blur, continuous idle gradients, or neon glow.
- Interactive accents highlight active selection, focus rings, toggles, progress states, and assistant identity without recoloring structural backgrounds.

---

## 2. Color Themes (`Themes/Tokens.Dark.xaml` & `Themes/Tokens.Light.xaml`)
- **SON Obsidian (Default Dark):** Canvas `#0B1020`, Sidebar `#0E1424`, Surface `#141D2E`, Elevated `#1B2638`, Primary Text `#F5F7FC`, Secondary `#A4B0C2`, Muted `#748198`, Border `#293449`, Accent `#35D6C4` (SON Teal), Secondary Accent `#8B7CFF`.
- **SON Porcelain (Light):** Canvas `#F5F7FB`, Sidebar `#EDF1F7`, Surface `#FFFFFF`, Elevated `#FFFFFF`, Primary Text `#182238`, Secondary `#66748A`, Muted `#8C98AA`, Border `#DDE3ED`, Accent `#2867E8` (or active preset), Secondary Accent `#7868DD`.
- **System Default:** Reads Windows `AppsUseLightTheme` dynamically to select Obsidian or Porcelain on launch and preference sync.

---

## 3. Dynamic Accent System (`ThemeService.cs`)
- Presets: **SON Teal**, **Electric Blue**, **Violet**, **Indigo**, **Emerald**, **Amber**, **Rose**, plus validated **Custom Hex (`#RRGGBB`)**.
- Automatically computes theme-aware `AccentBrush`, `AccentHoverBrush`, `AccentPressedBrush`, `AccentSubtleBrush`, `AccentTextBrush` (luminance-guarded for AA text legibility), `TextOnAccentBrush`, and `UserBubbleBgBrush` live via `Application.Current.Resources` without restart.

---

## 4. Typography & Motion
- **Font Family:** `Segoe UI Variable Display, Segoe UI Variable Text, Segoe UI, sans-serif`; monospace `Cascadia Mono, Cascadia Code, Consolas`.
- **Hierarchy (`Typography.xaml`):** Workspace Title `26 px`, Section Title `18 px`, Body `14 px`, Secondary `12.5 px`, Label `11.5 px`, Meta `11 px` (scaled smoothly by `Compact` / `Standard` / `Comfortable`).
- **Restrained Motion:** Hover `120–150 ms`, Workspace transition `160–190 ms`, full **Reduced Motion** compliance bypassing storyboards when enabled.
