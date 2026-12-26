# SON V7.1 — Real Desktop Overlay Validation Report

**Date:** 2026-12-23  
**Component:** `SON.Desktop/Views/LiveOverlayWindow.xaml(.cs)` executed via `SON.Desktop.exe --verify-overlay-dir=C:\AI\SON\docs\evidence`

## 1. Visual Defects Found & Fixed During Physical Desktop Testing

1. **Defect #1 — `HudPill` Overlapped Title Bar Search & Stretched as Oval:** First screenshot revealed `CornerRadius="999"` at `Canvas.Top="14"` covering the top global search bar.  
   **Fix:** Changed to `CornerRadius="12"`, `Padding="12,5"`, `#EB0B1020` background, dynamically measured width, and positioned cleanly centered at **`Canvas.Top = Height - 92`** right above the taskbar.
2. **Defect #2 — `TargetBadge` Clipped Off Top Screen Edge:** Because `MainWindow` starts at `Top = 0`, `Margin="6,-24,0,0"` pushed the label off-screen.  
   **Fix:** Auto-flips `TargetBadge.Margin` inside the frame (`(8,8,0,0)`) whenever `y < 28`.
3. **Defect #3 — Backend DPI-Awareness Mismatch:** Caught by `bench_capture.exe` (`768×816` virtualized DIPs vs `960×1020` physical pixels).  
   **Fix:** Added `son_windows::enable_per_monitor_dpi_awareness()` (`DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`) in `apps/son-backend/src/main.rs`. Confirmed post-fix: `monitor[0] bounds=1920×1080`, `scale=125%`, `active_window=960×1020` matching `LiveOverlayWindow`.

## 2. Empirical Runtime Validation (`v71_overlay_report.json`)

| Check | Measured Value | Status |
|---|---|---|
| Display & DPI | `1536×864` DIPs / `1920×1080` px (`dpi_scale=1.25`, `window_dpi=120`) | **PASS** |
| Target Window (`MainWindow`) | `HWND 198872`, `1708×1020` px (`1366.4×816` DIPs) — exact `1.25×` | **PASS** |
| Resize Alignment (`1100×720` DIPs) | `1375×900` px — exact `1.25×` | **PASS** |
| Overlay Win32 Extended Style | **`0x80800A8`** | **PASS** |
| `WS_EX_TRANSPARENT` | `true` | **PASS** |
| `WS_EX_LAYERED` | `true` | **PASS** |
| `WS_EX_NOACTIVATE` | `true` | **PASS** |
| `WS_EX_TOOLWINDOW` | `true` | **PASS** |
| Zero Focus Stealing (`focus_preserved`) | `true` | **PASS** |
| Click-Through (`WindowFromPoint` at center) | `hit_hwnd=198872 == main_hwnd != overlay_hwnd(395468)` | **PASS** |
| Instant Hide (`visible_after_hide`) | `false` | **PASS** |

## 3. Runtime Screenshots Captured & Visually Inspected

- **`C:\AI\SON\docs\evidence\v71_overlay_visible.png`** — Verified visually: crisp teal border wraps `SON.Desktop.exe` pixel-for-pixel, top-left badge fully visible, coral click ring centered, bottom-center status pill cleanly above taskbar with zero title-bar overlap.
- **`C:\AI\SON\docs\evidence\v71_overlay_hidden.png`** — Captured immediately after `ApplyHint(false, ...)` confirming instant overlay dismissal.

## 4. Multi-DPI & Multi-Monitor Transform Matrix

- **Unit-tested in `SON.Desktop.Tests` (`93/93 PASS`):** `LiveOverlayWindow.ComputeOverlayRect` verified across **`100%`, `125%`, `150%`, `200%` DPI** and negative virtual-desktop offsets (`-1536, 0`, `0, -1080`).
- **Physical Hardware Limit (Honest):** Only **`1` physical monitor** (`\\.\DISPLAY1`, `125%`) is connected to this host; live multi-monitor switching and physical `100%`/`150%`/`200%` monitor scaling changes were **not** exercised on hardware (only mathematically unit-tested).
