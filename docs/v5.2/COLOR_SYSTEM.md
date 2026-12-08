# SON V5.2 Color System (`COLOR_SYSTEM.md`)

**Milestone:** SON V5.2  
**Date:** 2026-12-08  

---

## 1. Dual Intentional Theme Palettes

### SON Obsidian (`Themes/Tokens.Dark.xaml` — Default Dark)
| Semantic Role | Token Key | Hex |
|---|---|---|
| App Canvas | `AppBackgroundColor` | `#0B1020` |
| Sidebar Rail | `SidebarBackgroundColor` | `#0E1424` |
| Main Surface | `SurfaceColor` | `#141D2E` |
| Elevated Surface | `ElevatedSurfaceColor` | `#1B2638` |
| Primary Text | `TextPrimaryColor` | `#F5F7FC` |
| Secondary Text | `TextSecondaryColor` | `#A4B0C2` |
| Muted Text | `TextMutedColor` | `#748198` |
| Primary Accent (Default) | `AccentColor` | `#35D6C4` (SON Teal) |
| Secondary Accent | `SecondaryAccentColor` | `#8B7CFF` |
| Border | `BorderColor` | `#293449` |
| Success | `SuccessColor` | `#35C98A` |
| Warning | `WarningColor` | `#F2B85A` |
| Error | `ErrorColor` | `#F07178` |
| Information | `InfoColor` | `#69A9FF` |

### SON Porcelain (`Themes/Tokens.Light.xaml` — Intentional Light)
| Semantic Role | Token Key | Hex |
|---|---|---|
| App Canvas | `AppBackgroundColor` | `#F5F7FB` |
| Sidebar Rail | `SidebarBackgroundColor` | `#EDF1F7` |
| Main Surface | `SurfaceColor` | `#FFFFFF` |
| Elevated Surface | `ElevatedSurfaceColor` | `#FFFFFF` |
| Primary Text | `TextPrimaryColor` | `#182238` |
| Secondary Text | `TextSecondaryColor` | `#66748A` |
| Muted Text | `TextMutedColor` | `#8C98AA` |
| Primary Accent (Default) | `AccentColor` | `#2867E8` |
| Secondary Accent | `SecondaryAccentColor` | `#7868DD` |
| Border | `BorderColor` | `#DDE3ED` |
| Success | `SuccessColor` | `#168B61` |
| Warning | `WarningColor` | `#A86A0A` |
| Error | `ErrorColor` | `#D74350` |
| Information | `InfoColor` | `#2867E8` |

---

## 2. Dynamic Accent Palette & Contrast Guard (`Services/ThemeService.cs`)
- **Curated Swatches:** `SON Teal` (`#35D6C4`), `Electric Blue` (`#2867E8`), `Violet` (`#8B7CFF`), `Indigo` (`#5B6DF5`), `Emerald` (`#22C58B`), `Amber` (`#E59B2E`), `Rose` (`#E85D75`), and validated `Custom` hex input.
- **WCAG Contrast Verification (`ComputeAccessibleAccentPalette`):** Dynamically selects dark/light `TextOnAccentColor` ink on primary buttons and scales `AccentTextBrush` lightness until WCAG AA text readability (`>= 4.5:1`) against `SurfaceColor` holds in both Obsidian and Porcelain modes without recoloring structural canvases.
