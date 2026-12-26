# SON V7.1 — Windows Graphics Capture vs GDI Screen Capture Benchmark

**Date:** 2026-12-23  
**Hardware:** AMD Ryzen 7 7840HS (`8C/16T`), NVIDIA RTX 4060 Laptop GPU (`8,188 MiB` VRAM, Driver `621.47`), `16 GB` RAM, Windows 11 Build `26300`  
**Display:** `\\.\DISPLAY1` (`Primary = True`), **`1920×1080` physical pixels** at **`125%` DPI** (`AppliedDPI = 120`, `1536×864` DIPs)

## 1. Implementation Summary

- Added `windows-0.101` features in `C:\AI\SON\Cargo.toml`: `Graphics_Capture`, `Graphics_DirectX`, `Graphics_DirectX_Direct3D11`, `Win32_Graphics_Direct3D`, `Win32_Graphics_Direct3D11`, `Win32_Graphics_Dxgi`, `Win32_Graphics_Dxgi_Common`, `Win32_System_WinRT`, `Win32_System_WinRT_Direct3D11`, `Win32_System_WinRT_Graphics_Capture`, and `Win32_UI_HiDpi`.
- Created `crates/son-windows/src/wgc_capture.rs`:
  - `CaptureBackendKind::{WindowsGraphicsCapture, GdiBitBlt}`
  - `is_wgc_supported()` (`GraphicsCaptureSession::IsSupported()`)
  - `capture_wgc_monitor_jpeg(hmonitor, quality)` and `capture_wgc_window_jpeg(hwnd, quality)` using `D3D11CreateDevice` (`BGRA` support + WARP fallback) → `CreateDirect3D11DeviceFromDXGIDevice` → `IGraphicsCaptureItemInterop` → `Direct3D11CaptureFramePool::CreateFreeThreaded` → `D3D11_USAGE_STAGING` readback → in-memory JPEG, with strict RAII `SessionCloseGuard` (`session.Close()` / `pool.Close()` / `ctx.Unmap()`).
- Updated `crates/son-windows/src/live_capture.rs`:
  - Added `enable_per_monitor_dpi_awareness()` (`DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`), called at startup of `apps/son-backend/src/main.rs` and `examples/bench_capture.rs`.
  - Added `scale_percent` (`GetDpiForMonitor`) and `is_wgc_supported` to `MonitorDescriptor`.
  - Added `capture_live_target_with_backend(..., preferred_backend)`.

## 2. Measured Results — Before & After Per-Monitor V2 DPI Fix

### Run A: Pre-DPI Fix (virtualized `1536×864` GDI vs physical `960×1020` WGC)

| Target | Backend | OK/Total | Output Res | Min | Median | p95 | Max | Avg JPEG |
|---|---|---:|---|---:|---:|---:|---:|---:|
| `primary_desktop` | `gdi_bitblt` | 15/15 | `1280×720` | `86.81 ms` | **`93.05 ms`** | `106.48 ms` | `136.56 ms` | `108.1 KB` |
| `primary_desktop` | `windows_graphics_capture` | 15/15 | `1280×720` | `295.25 ms` | `310.94 ms` | `326.46 ms` | `393.07 ms` | `132.4 KB` |
| `active_window` | `gdi_bitblt` | 10/10 | `768×816` *(DIPs!)* | `16.63 ms` | **`18.24 ms`** | `22.69 ms` | `22.69 ms` | `101.2 KB` |
| `active_window` | `windows_graphics_capture` | 10/10 | `960×1020` *(px)* | `211.85 ms` | `218.52 ms` | `240.74 ms` | `240.74 ms` | `188.7 KB` |

*This test caught a real `1.25×` DPI-awareness mismatch between `son-backend.exe` and `SON.Desktop.exe`.*

### Run B: Post-DPI Fix (`dpi_aware_v2=true`, `bounds=1920×1080`, `scale=125%`, `wgc=true`)

| Target | Backend | OK/Total | Output Res | Min | Median | p95 | Max | Avg JPEG |
|---|---|---:|---|---:|---:|---:|---:|---:|
| `primary_desktop` | `gdi_bitblt` | 15/15 | `1280×720` | `92.78 ms` | **`96.87 ms`** | `100.81 ms` | `102.47 ms` | `124.2 KB` |
| `primary_desktop` | `windows_graphics_capture` | 15/15 | `1280×720` | `301.65 ms` | `312.40 ms` | `344.96 ms` | `413.25 ms` | `130.2 KB` |
| `active_window` | `gdi_bitblt` | 10/10 | **`960×1020`** | `23.96 ms` | **`24.31 ms`** | `30.45 ms` | `30.45 ms` | `173.9 KB` |
| `active_window` | `windows_graphics_capture` | 10/10 | **`960×1020`** | `210.67 ms` | `217.97 ms` | `237.74 ms` | `237.74 ms` | `173.1 KB` |

## 3. Engineering Decision (Evidence-Driven)

Per-frame WGC session creation/teardown is **`3.2×` slower** on primary desktop (`312.40 ms` vs `96.87 ms`) and **`9.0×` slower** on active windows (`217.97 ms` vs `24.31 ms`) than GDI `BitBlt` (at identical `960×1020` physical pixels!). Therefore, `capture_live_target` intentionally selects:
- **GDI `BitBlt` / `PrintWindow` as the default fast path** for one-shot / `0.2–2 FPS` adaptive capture.
- **Automatic WGC fallback** whenever GDI fails (e.g., all-black DXGI/GPU surfaces), plus explicit `CaptureBackendKind::WindowsGraphicsCapture` selection.

## 4. Honest Remaining Scope

- **Persistent WGC session pooling** (reusing one `D3D11Device` + `Direct3D11CaptureFramePool` across consecutive frames for 15–60 FPS streaming) was **not** implemented in V7.1 because SON's adaptive live loop caps at `0.2–4 FPS` and `24.31 ms` GDI window capture already leaves `>97%` headroom at `1 FPS`.
- CPU/GPU percentage deltas per single frame capture were not isolated from background IDE load.
