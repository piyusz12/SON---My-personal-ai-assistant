//! Native Windows live capture, monitor enumeration, and privacy gating for SON V7.0.
//!
//! Reuses [`ScreenInputController`] for lock-screen / secure-desktop probing and in-memory
//! GDI capture (`BitBlt` + `PrintWindow` fallback) without writing screenshots to disk.

use crate::input::{CaptureEnvironmentReport, CaptureResult, InputError, ScreenInputController};
use crate::monitoring::SystemMonitor;
use crate::wgc_capture::{
    capture_wgc_monitor_jpeg, capture_wgc_window_jpeg, is_wgc_supported, CaptureBackendKind,
};
use crate::window::{WindowBounds, WindowInfo, WindowManager};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{load_from_memory, ColorType, ImageEncoder};
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::io::Cursor;
use windows::core::BOOL;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};

/// Opt the current process into Per-Monitor V2 DPI awareness so Win32 `GetWindowRect`,
/// `EnumDisplayMonitors`, `SendInput`, WGC capture, and WPF `LiveOverlayWindow` share exact
/// native physical pixel coordinates on 125% / 150% / 200% displays.
pub fn enable_per_monitor_dpi_awareness() -> bool {
    // SAFETY: Standard Win32 process initialization call; safe even if already configured.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_ok() }
}

/// Default case-insensitive substrings identifying protected credential or security interfaces.
pub const DEFAULT_PROTECTED_WINDOW_KEYWORDS: &[&str] = &[
    "windows security",
    "credential",
    "keepass",
    "1password",
    "bitwarden",
    "lastpass",
    "dashlane",
    "nordpass",
    "proton pass",
    "password manager",
    "user account control",
    "consent.exe",
    "logonui",
    "bitlocker",
    "keychain",
    "authy",
    "yubico",
];

/// Selection scope for live desktop screen capture.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum LiveCaptureTarget {
    #[default]
    PrimaryDesktop,
    VirtualDesktop,
    Monitor {
        device_name: String,
    },
    ActiveWindow,
    Window {
        hwnd: isize,
    },
    Region {
        left: i32,
        top: i32,
        width: i32,
        height: i32,
    },
}

/// Geometry and identity for an attached display monitor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MonitorDescriptor {
    pub index: usize,
    pub device_name: String,
    pub is_primary: bool,
    pub bounds: WindowBounds,
    pub work_area: WindowBounds,
    #[serde(default)]
    pub hmonitor: isize,
    #[serde(default = "default_scale_percent")]
    pub scale_percent: u32,
    #[serde(default)]
    pub is_wgc_supported: bool,
}

fn default_scale_percent() -> u32 {
    100
}

/// Result of checking desktop accessibility and protected/excluded window policies before capture.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapturePrivacyDecision {
    pub allowed: bool,
    pub pause_reason: Option<String>,
    pub desktop_env: CaptureEnvironmentReport,
    pub protected_match: Option<String>,
}

/// In-memory JPEG frame produced by live capture alongside resolved target window metadata.
#[derive(Debug, Clone)]
pub struct LiveCaptureFrame {
    pub width: u32,
    pub height: u32,
    pub captured_at: f64,
    pub jpeg_bytes: Vec<u8>,
    pub window: Option<WindowInfo>,
    pub backend: CaptureBackendKind,
}

// SAFETY: Synchronous `EnumDisplayMonitors` callback appending decoded `MONITORINFOEXW` entries.
unsafe extern "system" fn enum_monitor_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let out = &mut *(lparam.0 as *mut Vec<MonitorDescriptor>);
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmonitor, std::ptr::from_mut(&mut info).cast()).as_bool() {
        let len = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        let device_name = String::from_utf16_lossy(&info.szDevice[..len]);
        let r = info.monitorInfo.rcMonitor;
        let w = info.monitorInfo.rcWork;
        let is_primary = (info.monitorInfo.dwFlags & 1) != 0; // MONITORINFOF_PRIMARY
        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let dpi_ok = GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok();
        let scale_percent = if dpi_ok && dpi_x > 0 {
            ((dpi_x as f64 / 96.0) * 100.0).round() as u32
        } else {
            100
        };
        out.push(MonitorDescriptor {
            index: out.len(),
            device_name,
            is_primary,
            bounds: WindowBounds {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
            },
            work_area: WindowBounds {
                left: w.left,
                top: w.top,
                right: w.right,
                bottom: w.bottom,
            },
            hmonitor: hmonitor.0 as isize,
            scale_percent,
            is_wgc_supported: is_wgc_supported(),
        });
    }
    BOOL(1)
}

/// Enumerate all connected monitors with geometry and primary flags.
/// Falls back to `SystemMonitor::display_metrics()` if `EnumDisplayMonitors` returns empty.
pub fn enumerate_monitors() -> Vec<MonitorDescriptor> {
    let mut monitors: Vec<MonitorDescriptor> = Vec::new();
    // SAFETY: `monitors` lives for the entire synchronous `EnumDisplayMonitors` call.
    unsafe {
        let ptr = std::ptr::from_mut(&mut monitors) as isize;
        let _ = EnumDisplayMonitors(None, None, Some(enum_monitor_proc), LPARAM(ptr));
    }
    if monitors.is_empty() {
        let m = SystemMonitor::display_metrics();
        monitors.push(MonitorDescriptor {
            index: 0,
            device_name: "DISPLAY1".to_string(),
            is_primary: true,
            bounds: WindowBounds {
                left: 0,
                top: 0,
                right: m.primary_width.max(1),
                bottom: m.primary_height.max(1),
            },
            work_area: WindowBounds {
                left: 0,
                top: 0,
                right: m.primary_width.max(1),
                bottom: m.primary_height.max(1),
            },
            hmonitor: 0,
            scale_percent: 100,
            is_wgc_supported: is_wgc_supported(),
        });
    }
    monitors
}

/// Return the matching protection keyword if `window` looks like a password manager,
/// credential prompt, secure desktop, or user-excluded sensitive surface.
pub fn is_protected_window(window: &WindowInfo, extra_excluded: &[String]) -> Option<String> {
    let title_l = window.title.to_ascii_lowercase();
    let proc_l = window.process_name.to_ascii_lowercase();
    let class_l = window.class_name.to_ascii_lowercase();
    let exe_l = window.executable_path.to_ascii_lowercase();

    for kw in DEFAULT_PROTECTED_WINDOW_KEYWORDS {
        if title_l.contains(kw) || proc_l.contains(kw) || class_l.contains(kw) || exe_l.contains(kw)
        {
            return Some(format!("protected:{kw}"));
        }
    }

    for pattern in extra_excluded {
        let p = pattern.trim().to_ascii_lowercase();
        if !p.is_empty()
            && (title_l.contains(&p) || proc_l.contains(&p) || class_l.contains(&p) || exe_l.contains(&p))
        {
            return Some(format!("excluded:{p}"));
        }
    }

    None
}

/// Check desktop accessibility (interactive session, unlocked, non-secure desktop) and
/// protected/excluded window policies before capturing any pixels.
pub fn check_live_capture_allowed(
    extra_excluded: &[String],
    target_window: Option<&WindowInfo>,
) -> CapturePrivacyDecision {
    let desktop_env = ScreenInputController::check_capture_environment();
    if !desktop_env.interactive {
        return CapturePrivacyDecision {
            allowed: false,
            pause_reason: Some(format!(
                "Desktop unavailable ({:?}): {}",
                desktop_env.state, desktop_env.detail
            )),
            desktop_env,
            protected_match: None,
        };
    }

    if let Some(win) = target_window {
        if let Some(reason) = is_protected_window(win, extra_excluded) {
            return CapturePrivacyDecision {
                allowed: false,
                pause_reason: Some(format!(
                    "Paused for privacy on protected/excluded window '{}' ({reason})",
                    win.title
                )),
                desktop_env,
                protected_match: Some(reason),
            };
        }
    }

    CapturePrivacyDecision {
        allowed: true,
        pause_reason: None,
        desktop_env,
        protected_match: None,
    }
}

/// Downscale an in-memory JPEG frame proportionally if its width exceeds `max_width`.
pub fn resize_jpeg_if_needed(
    jpeg_bytes: Vec<u8>,
    orig_w: u32,
    orig_h: u32,
    max_width: u32,
    quality: u8,
) -> Result<(Vec<u8>, u32, u32), InputError> {
    if max_width == 0 || orig_w <= max_width {
        return Ok((jpeg_bytes, orig_w, orig_h));
    }
    let img =
        load_from_memory(&jpeg_bytes).map_err(|e| InputError::CaptureFailed(e.to_string()))?;
    let scale = max_width as f64 / orig_w.max(1) as f64;
    let new_h = ((orig_h as f64) * scale).round().max(1.0) as u32;
    let resized = img
        .resize_exact(max_width, new_h, FilterType::Triangle)
        .into_rgb8();

    let mut out = Vec::new();
    let encoder = JpegEncoder::new_with_quality(Cursor::new(&mut out), quality.clamp(30, 95));
    encoder
        .write_image(
            resized.as_raw(),
            max_width,
            new_h,
            ColorType::Rgb8.into(),
        )
        .map_err(|e| InputError::CaptureFailed(e.to_string()))?;
    Ok((out, max_width, new_h))
}

fn find_window_by_hwnd(hwnd: isize) -> Option<WindowInfo> {
    WindowManager::list_open_windows("")
        .into_iter()
        .find(|w| w.hwnd == hwnd)
}

/// Capture the requested live target using preferred Windows Graphics Capture when supported,
/// falling back cleanly to GDI `BitBlt` / `PrintWindow`.
pub fn capture_live_target(
    target: &LiveCaptureTarget,
    max_width: u32,
    quality: u8,
    extra_excluded: &[String],
) -> Result<LiveCaptureFrame, InputError> {
    capture_live_target_with_backend(target, max_width, quality, extra_excluded, None)
}

/// Capture the requested live target with an optional explicit backend preference
/// (`Some(CaptureBackendKind::GdiBitBlt)` or `Some(CaptureBackendKind::WindowsGraphicsCapture)`).
/// When `preferred_backend` is `None`, prefers WGC when supported and falls back to GDI.
pub fn capture_live_target_with_backend(
    target: &LiveCaptureTarget,
    max_width: u32,
    quality: u8,
    extra_excluded: &[String],
    preferred_backend: Option<CaptureBackendKind>,
) -> Result<LiveCaptureFrame, InputError> {
    let target_window = match target {
        LiveCaptureTarget::ActiveWindow => WindowManager::get_active_window(),
        LiveCaptureTarget::Window { hwnd } => find_window_by_hwnd(*hwnd),
        _ => WindowManager::get_active_window(),
    };

    let privacy = check_live_capture_allowed(extra_excluded, target_window.as_ref());
    if !privacy.allowed {
        return Err(InputError::CaptureFailed(
            privacy
                .pause_reason
                .unwrap_or_else(|| "Capture blocked by privacy policy".to_string()),
        ));
    }

    // Benchmark-informed default (V7.1): one-shot GDI BitBlt is 3.3x-12x faster than per-frame
    // WGC setup (18.2ms vs 218.5ms window; 93.1ms vs 310.9ms desktop). Use GDI first and fall back
    // to WGC automatically for DXGI/black-screen surfaces, or when WGC is explicitly requested.
    let force_wgc = preferred_backend == Some(CaptureBackendKind::WindowsGraphicsCapture);
    let allow_wgc_fallback =
        preferred_backend != Some(CaptureBackendKind::GdiBitBlt) && is_wgc_supported();
    let mut used_backend = CaptureBackendKind::GdiBitBlt;

    let raw: CaptureResult = match target {
        LiveCaptureTarget::PrimaryDesktop => {
            if force_wgc {
                let mon = enumerate_monitors()
                    .into_iter()
                    .find(|m| m.is_primary)
                    .filter(|m| m.hmonitor != 0)
                    .ok_or_else(|| InputError::CaptureFailed("No primary monitor handle for WGC".into()))?;
                used_backend = CaptureBackendKind::WindowsGraphicsCapture;
                capture_wgc_monitor_jpeg(mon.hmonitor, quality)?
            } else {
                match ScreenInputController::capture_primary_screen_jpeg(quality) {
                    Ok(res) => res,
                    Err(gdi_err) if allow_wgc_fallback => {
                        if let Some(m) = enumerate_monitors().into_iter().find(|m| m.is_primary && m.hmonitor != 0) {
                            used_backend = CaptureBackendKind::WindowsGraphicsCapture;
                            capture_wgc_monitor_jpeg(m.hmonitor, quality).map_err(|_| gdi_err)?
                        } else {
                            return Err(gdi_err);
                        }
                    }
                    Err(gdi_err) => return Err(gdi_err),
                }
            }
        }
        LiveCaptureTarget::VirtualDesktop => ScreenInputController::capture_virtual_desktop_jpeg(quality)?,
        LiveCaptureTarget::Monitor { device_name } => {
            let monitors = enumerate_monitors();
            let mon = monitors
                .iter()
                .find(|m| m.device_name.eq_ignore_ascii_case(device_name))
                .or_else(|| monitors.iter().find(|m| m.is_primary))
                .or_else(|| monitors.first())
                .ok_or_else(|| InputError::CaptureFailed("No monitors found".to_string()))?;
            if force_wgc {
                if mon.hmonitor == 0 {
                    return Err(InputError::CaptureFailed("Monitor handle unavailable for WGC".into()));
                }
                used_backend = CaptureBackendKind::WindowsGraphicsCapture;
                capture_wgc_monitor_jpeg(mon.hmonitor, quality)?
            } else {
                match ScreenInputController::capture_region_jpeg(
                    mon.bounds.left,
                    mon.bounds.top,
                    mon.bounds.width().max(1),
                    mon.bounds.height().max(1),
                    quality,
                ) {
                    Ok(res) => res,
                    Err(gdi_err) if allow_wgc_fallback && mon.hmonitor != 0 => {
                        used_backend = CaptureBackendKind::WindowsGraphicsCapture;
                        capture_wgc_monitor_jpeg(mon.hmonitor, quality).map_err(|_| gdi_err)?
                    }
                    Err(gdi_err) => return Err(gdi_err),
                }
            }
        }
        LiveCaptureTarget::ActiveWindow => {
            let win = target_window
                .as_ref()
                .ok_or_else(|| InputError::CaptureFailed("No active foreground window".to_string()))?;
            if force_wgc {
                used_backend = CaptureBackendKind::WindowsGraphicsCapture;
                capture_wgc_window_jpeg(win.hwnd, quality)?
            } else {
                match ScreenInputController::capture_window_jpeg(win.hwnd, quality) {
                    Ok(res) => res,
                    Err(gdi_err) if allow_wgc_fallback => {
                        used_backend = CaptureBackendKind::WindowsGraphicsCapture;
                        capture_wgc_window_jpeg(win.hwnd, quality).map_err(|_| gdi_err)?
                    }
                    Err(gdi_err) => return Err(gdi_err),
                }
            }
        }
        LiveCaptureTarget::Window { hwnd } => {
            let _ = *hwnd as *mut c_void;
            if force_wgc {
                used_backend = CaptureBackendKind::WindowsGraphicsCapture;
                capture_wgc_window_jpeg(*hwnd, quality)?
            } else {
                match ScreenInputController::capture_window_jpeg(*hwnd, quality) {
                    Ok(res) => res,
                    Err(gdi_err) if allow_wgc_fallback => {
                        used_backend = CaptureBackendKind::WindowsGraphicsCapture;
                        capture_wgc_window_jpeg(*hwnd, quality).map_err(|_| gdi_err)?
                    }
                    Err(gdi_err) => return Err(gdi_err),
                }
            }
        }
        LiveCaptureTarget::Region {
            left,
            top,
            width,
            height,
        } => ScreenInputController::capture_region_jpeg(*left, *top, *width, *height, quality)?,
    };

    let (jpeg_bytes, width, height) =
        resize_jpeg_if_needed(raw.jpeg_bytes, raw.width, raw.height, max_width, quality)?;

    Ok(LiveCaptureFrame {
        width,
        height,
        captured_at: raw.captured_at,
        jpeg_bytes,
        window: target_window,
        backend: used_backend,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_window(title: &str, process_name: &str) -> WindowInfo {
        WindowInfo {
            hwnd: 42,
            title: title.to_string(),
            class_name: "TestClass".to_string(),
            pid: 100,
            resolved_pid: 100,
            process_name: process_name.to_string(),
            executable_path: format!("C:\\Apps\\{process_name}"),
            is_uwp_frame: false,
            bounds: WindowBounds {
                left: 0,
                top: 0,
                right: 800,
                bottom: 600,
            },
        }
    }

    #[test]
    fn protected_window_denylist_matches_defaults_and_user_exclusions() {
        let kp = sample_window("MyVault - KeePassXC", "keepassxc.exe");
        assert!(is_protected_window(&kp, &[]).is_some());

        let sec = sample_window("Windows Security", "CredentialUIBroker.exe");
        assert!(is_protected_window(&sec, &[]).is_some());

        let custom = sample_window("Private Bank Statement", "chrome.exe");
        assert!(is_protected_window(&custom, &[]).is_none());
        assert!(is_protected_window(&custom, &["private bank".to_string()]).is_some());
    }

    #[test]
    fn enumerate_monitors_returns_at_least_one_valid_monitor() {
        let monitors = enumerate_monitors();
        assert!(!monitors.is_empty());
        assert!(monitors[0].bounds.width() > 0);
        assert!(monitors[0].bounds.height() > 0);
    }
}
