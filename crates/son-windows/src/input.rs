//! Session-aware Win32 GDI screen capture and bounds-checked `SendInput` controller.
//!
//! Bridges SON to Windows desktop session/WindowStation validation (`WinSta0`),
//! in-memory GDI `BitBlt`/`PrintWindow` JPEG capture with RAII handle cleanup,
//! multi-monitor virtual-desktop coordinate validation, Unicode `SendInput` typing,
//! and an explicit hotkey allowlist.

use crate::monitoring::{DisplayMetrics, SystemMonitor};
use crate::window::WindowBounds;
use image::{codecs::jpeg::JpegEncoder, ColorType, ImageEncoder};
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::io::Cursor;
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;
use windows::Win32::Foundation::{GetLastError, HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    GetWindowDC, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    HBITMAP, HDC, HGDIOBJ, SRCCOPY,
};
use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use windows::Win32::System::RemoteDesktop::{ProcessIdToSessionId, WTSGetActiveConsoleSessionId};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetProcessWindowStation, GetUserObjectInformationW, OpenInputDesktop,
    DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, HDESK, UOI_NAME,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, VIRTUAL_KEY,
    VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F11, VK_F5, VK_HOME,
    VK_LEFT, VK_LWIN, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
    VK_MEDIA_STOP, VK_MENU, VK_NEXT, VK_OEM_MINUS, VK_OEM_PLUS, VK_PRIOR, VK_RETURN, VK_RIGHT,
    VK_SHIFT, VK_SPACE, VK_TAB, VK_UP, VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

/// Interactive availability classification of the current Windows desktop session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopCaptureState {
    InteractiveDesktopAvailable,
    SessionDisconnected,
    HeadlessSession,
    SecureDesktopOrLockScreen,
    AccessDenied,
    CaptureUnavailable,
}

/// Diagnostic snapshot of session ID, WindowStation, and input desktop readiness.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureEnvironmentReport {
    pub state: DesktopCaptureState,
    pub interactive: bool,
    pub process_session_id: u32,
    pub active_console_session_id: u32,
    pub window_station: String,
    pub desktop_name: String,
    pub os_error_code: Option<u32>,
    pub detail: String,
}

// RAII guards below ensure Win32 GDI/Desktop handles are released on every return path.
struct DesktopGuard(HDESK);
impl Drop for DesktopGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: Closes desktop handle acquired via `OpenInputDesktop`.
            unsafe {
                let _ = CloseDesktop(self.0);
            }
        }
    }
}

struct ScreenDcGuard(Option<HWND>, HDC);
impl Drop for ScreenDcGuard {
    fn drop(&mut self) {
        if !self.1.is_invalid() {
            // SAFETY: Releases DC acquired via `GetDC`.
            unsafe {
                let _ = ReleaseDC(self.0, self.1);
            }
        }
    }
}

struct MemDcGuard(HDC);
impl Drop for MemDcGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: Deletes memory DC created via `CreateCompatibleDC`.
            unsafe {
                let _ = DeleteDC(self.0);
            }
        }
    }
}

struct BitmapGuard(HDC, HBITMAP, HGDIOBJ);
impl Drop for BitmapGuard {
    fn drop(&mut self) {
        // SAFETY: Restores prior GDI object then deletes bitmap handle.
        unsafe {
            if !self.2.is_invalid() {
                let _ = SelectObject(self.0, self.2);
            }
            if !self.1.is_invalid() {
                let _ = DeleteObject(self.1.into());
            }
        }
    }
}

/// Errors from bounds violations, unapproved hotkeys, GDI capture failures, or `SendInput`.
#[derive(Debug, Error)]
pub enum InputError {
    #[error("Security Error: Coordinates ({x}, {y}) lie outside virtual desktop bounds.")]
    OutOfVirtualBounds { x: i32, y: i32 },

    #[error("Security Error: Coordinates ({x}, {y}) escape target window bounds.")]
    EscapesWindowBounds { x: i32, y: i32 },

    #[error("Security Error: Disallowed hotkey combination '{0}'.")]
    DisallowedHotkey(String),

    #[error("GDI capture failure: {0}")]
    CaptureFailed(String),

    #[error("Win32 SendInput failed: {0}")]
    SendInputFailed(String),
}

/// In-memory JPEG screenshot along with dimensions and UNIX capture timestamp.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureResult {
    pub width: u32,
    pub height: u32,
    pub captured_at: f64,
    pub jpeg_bytes: Vec<u8>,
}

impl CaptureResult {
    /// Return `true` if more than `max_age_secs` have elapsed since capture.
    pub fn is_stale(&self, max_age_secs: f64) -> bool {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        (now - self.captured_at) > max_age_secs
    }
}

/// Key sequence specification for `ScreenInputController::send_approved_hotkey`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeySpec {
    pub keys: Vec<String>,
}

const APPROVED_HOTKEYS: &[&[&str]] = &[
    // Editing & clipboard
    &["ctrl", "c"],
    &["ctrl", "v"],
    &["ctrl", "x"],
    &["ctrl", "s"],
    &["ctrl", "z"],
    &["ctrl", "y"],
    &["ctrl", "a"],
    &["ctrl", "f"],
    // Browser / tab management
    &["ctrl", "t"],
    &["ctrl", "w"],
    &["ctrl", "l"],
    &["ctrl", "r"],
    &["ctrl", "tab"],
    &["ctrl", "shift", "tab"],
    &["ctrl", "plus"],
    &["ctrl", "minus"],
    // Window switching & desktop snap
    &["alt", "tab"],
    &["win", "d"],
    &["win", "e"],
    &["win", "left"],
    &["win", "right"],
    &["win", "up"],
    &["win", "down"],
    // Single navigation & confirm keys
    &["enter"],
    &["tab"],
    &["esc"],
    &["escape"],
    &["space"],
    &["backspace"],
    &["delete"],
    &["up"],
    &["down"],
    &["left"],
    &["right"],
    &["home"],
    &["end"],
    &["page_up"],
    &["page_down"],
    &["f5"],
    &["f11"],
    // Media & volume transport keys
    &["media_play_pause"],
    &["media_next"],
    &["media_prev"],
    &["media_stop"],
    &["volume_mute"],
    &["volume_up"],
    &["volume_down"],
];

/// In-memory GDI screen capture and strictly bounds-checked Win32 `SendInput` controller.
#[derive(Debug, Default)]
pub struct ScreenInputController;

impl ScreenInputController {
    /// Inspect Win32 session, WindowStation, and input Desktop state before attempting GDI capture.
    pub fn check_capture_environment() -> CaptureEnvironmentReport {
        // SAFETY: Win32 read-only queries on current process session, WindowStation, and input desktop.
        unsafe {
            let mut proc_session = 0u32;
            let _ = ProcessIdToSessionId(GetCurrentProcessId(), &mut proc_session);
            let active_console = WTSGetActiveConsoleSessionId();

            let mut winsta_buf = [0u16; 128];
            let mut needed = 0u32;
            let window_station = if let Ok(winsta_handle) = GetProcessWindowStation() {
                if !winsta_handle.is_invalid()
                    && GetUserObjectInformationW(
                        windows::Win32::Foundation::HANDLE(winsta_handle.0),
                        UOI_NAME,
                        Some(winsta_buf.as_mut_ptr().cast::<c_void>()),
                        (winsta_buf.len() * 2) as u32,
                        Some(&mut needed),
                    )
                    .is_ok()
                {
                    let end = winsta_buf
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(winsta_buf.len());
                    String::from_utf16_lossy(&winsta_buf[..end])
                } else {
                    String::new()
                }
            } else {
                String::new()
            };

            // Reject Session 0 / non-WinSta0 service contexts where GDI cannot see user desktops.
            if proc_session == 0
                || (!window_station.is_empty() && !window_station.eq_ignore_ascii_case("WinSta0"))
            {
                return CaptureEnvironmentReport {
                    state: DesktopCaptureState::HeadlessSession,
                    interactive: false,
                    process_session_id: proc_session,
                    active_console_session_id: active_console,
                    window_station,
                    desktop_name: String::new(),
                    os_error_code: None,
                    detail: "Process runs outside interactive WinSta0 user session.".to_string(),
                };
            }

            // Reject disconnected/RDP-detached sessions not bound to the active console session.
            if active_console == u32::MAX || (active_console != 0 && proc_session != active_console)
            {
                return CaptureEnvironmentReport {
                    state: DesktopCaptureState::SessionDisconnected,
                    interactive: false,
                    process_session_id: proc_session,
                    active_console_session_id: active_console,
                    window_station,
                    desktop_name: String::new(),
                    os_error_code: None,
                    detail: format!(
                        "Session {} is detached from active console session {}.",
                        proc_session, active_console
                    ),
                };
            }

            match OpenInputDesktop(
                DESKTOP_CONTROL_FLAGS(0),
                false,
                DESKTOP_ACCESS_FLAGS(0x0001),
            ) {
                Ok(hdesk) => {
                    let _guard = DesktopGuard(hdesk);
                    let mut desk_buf = [0u16; 128];
                    let mut desk_needed = 0u32;
                    let desktop_name = if GetUserObjectInformationW(
                        windows::Win32::Foundation::HANDLE(hdesk.0),
                        UOI_NAME,
                        Some(desk_buf.as_mut_ptr().cast::<c_void>()),
                        (desk_buf.len() * 2) as u32,
                        Some(&mut desk_needed),
                    )
                    .is_ok()
                    {
                        let end = desk_buf
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(desk_buf.len());
                        String::from_utf16_lossy(&desk_buf[..end])
                    } else {
                        String::new()
                    };

                    // `Winlogon` / `Screen-saver` desktops isolate secure input and render black to GDI.
                    if desktop_name.eq_ignore_ascii_case("Winlogon")
                        || desktop_name.eq_ignore_ascii_case("Screen-saver")
                    {
                        return CaptureEnvironmentReport {
                            state: DesktopCaptureState::SecureDesktopOrLockScreen,
                            interactive: false,
                            process_session_id: proc_session,
                            active_console_session_id: active_console,
                            window_station,
                            desktop_name,
                            os_error_code: None,
                            detail: "Interactive input desktop is currently Winlogon/lock screen."
                                .to_string(),
                        };
                    }

                    CaptureEnvironmentReport {
                        state: DesktopCaptureState::InteractiveDesktopAvailable,
                        interactive: true,
                        process_session_id: proc_session,
                        active_console_session_id: active_console,
                        window_station,
                        desktop_name,
                        os_error_code: None,
                        detail: "Interactive WinSta0 desktop ready for GDI capture.".to_string(),
                    }
                }
                Err(err) => {
                    let code = err.code().0 as u32;
                    let state = if code == 0x80070005 || GetLastError().0 == 5 {
                        DesktopCaptureState::AccessDenied
                    } else {
                        DesktopCaptureState::CaptureUnavailable
                    };
                    CaptureEnvironmentReport {
                        state,
                        interactive: false,
                        process_session_id: proc_session,
                        active_console_session_id: active_console,
                        window_station,
                        desktop_name: String::new(),
                        os_error_code: Some(code),
                        detail: format!("OpenInputDesktop unavailable: {err}"),
                    }
                }
            }
        }
    }

    /// Validate that `(x, y)` lies inside virtual desktop metrics and (if provided) window bounds.
    pub fn validate_screen_point(
        x: i32,
        y: i32,
        metrics: &DisplayMetrics,
        target_window: Option<&WindowBounds>,
    ) -> Result<(), InputError> {
        let right = metrics.virtual_left + metrics.virtual_width;
        let bottom = metrics.virtual_top + metrics.virtual_height;
        if x < metrics.virtual_left || x >= right || y < metrics.virtual_top || y >= bottom {
            return Err(InputError::OutOfVirtualBounds { x, y });
        }
        if let Some(win) = target_window {
            if !win.contains_point(x, y) {
                return Err(InputError::EscapesWindowBounds { x, y });
            }
        }
        Ok(())
    }

    /// Calculate a safe center point inset from bounding-box edges by `inset_ratio` (default 0.2).
    pub fn calculate_safe_click_point(
        bounds: &WindowBounds,
        inset_ratio: f64,
    ) -> Result<(i32, i32), InputError> {
        let w = bounds.width();
        let h = bounds.height();
        if w <= 2 || h <= 2 {
            return Err(InputError::EscapesWindowBounds {
                x: bounds.left,
                y: bounds.top,
            });
        }
        let ratio = inset_ratio.clamp(0.05, 0.45);
        let inset_x = ((w as f64) * ratio) as i32;
        let inset_y = ((h as f64) * ratio) as i32;
        let min_x = bounds.left + inset_x;
        let max_x = bounds.right - inset_x;
        let min_y = bounds.top + inset_y;
        let max_y = bounds.bottom - inset_y;
        Ok(((min_x + max_x) / 2, (min_y + max_y) / 2))
    }

    /// Capture primary/virtual region directly in-memory to JPEG bytes (zero temporary disk files).
    pub fn capture_region_jpeg(
        left: i32,
        top: i32,
        width: i32,
        height: i32,
        quality: u8,
    ) -> Result<CaptureResult, InputError> {
        if width <= 0 || height <= 0 {
            return Err(InputError::CaptureFailed(
                "Invalid capture dimensions".to_string(),
            ));
        }

        let env = Self::check_capture_environment();
        if !env.interactive {
            return Err(InputError::CaptureFailed(format!(
                "{:?}: {}",
                env.state, env.detail
            )));
        }

        // SAFETY: All GDI handles (`HDC`, `HBITMAP`) use RAII Drop guards and are freed on every exit path.
        let rgb_bytes = unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.is_invalid() {
                let err = GetLastError().0;
                return Err(InputError::CaptureFailed(format!(
                    "GetDC(NULL) failed (Win32 error {err})"
                )));
            }
            let _screen_guard = ScreenDcGuard(None, screen_dc);

            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            if mem_dc.is_invalid() {
                let err = GetLastError().0;
                return Err(InputError::CaptureFailed(format!(
                    "CreateCompatibleDC failed (Win32 error {err})"
                )));
            }
            let _mem_guard = MemDcGuard(mem_dc);

            let bmp = CreateCompatibleBitmap(screen_dc, width, height);
            if bmp.is_invalid() {
                let err = GetLastError().0;
                return Err(InputError::CaptureFailed(format!(
                    "CreateCompatibleBitmap failed (Win32 error {err})"
                )));
            }
            let old = SelectObject(mem_dc, bmp.into());
            let _bmp_guard = BitmapGuard(mem_dc, bmp, old);

            let blit_res = BitBlt(
                mem_dc,
                0,
                0,
                width,
                height,
                Some(screen_dc),
                left,
                top,
                SRCCOPY,
            );
            if let Err(err) = blit_res {
                return Err(InputError::CaptureFailed(format!(
                    "BitBlt failed in session {} ({:?}): {err}",
                    env.process_session_id, env.state
                )));
            }

            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height, // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
            let lines = GetDIBits(
                mem_dc,
                bmp,
                0,
                height as u32,
                Some(bgra.as_mut_ptr().cast()),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            if lines == 0 {
                let err = GetLastError().0;
                return Err(InputError::CaptureFailed(format!(
                    "GetDIBits failed (Win32 error {err})"
                )));
            }

            // Convert 32-bit BGRA top-down DIB pixels to RGB8 while rejecting all-black frames
            // using branchless bitwise OR over fixed 3-byte output slices.
            let pixel_count = (width as usize).saturating_mul(height as usize);
            let mut rgb = vec![0u8; pixel_count * 3];
            let mut non_zero_bits = 0u8;
            for (src, dst) in bgra
                .as_chunks::<4>()
                .0
                .iter()
                .zip(rgb.as_chunks_mut::<3>().0.iter_mut())
            {
                non_zero_bits |= src[0] | src[1] | src[2];
                *dst = [src[2], src[1], src[0]];
            }
            if non_zero_bits == 0 {
                return Err(InputError::CaptureFailed(
                    "Capture returned an all-black invalid frame (desktop may be locked or offscreen)"
                        .to_string(),
                ));
            }
            rgb
        };

        let mut jpeg = Vec::new();
        let encoder = JpegEncoder::new_with_quality(Cursor::new(&mut jpeg), quality.clamp(30, 95));
        encoder
            .write_image(
                &rgb_bytes,
                width as u32,
                height as u32,
                ColorType::Rgb8.into(),
            )
            .map_err(|e| InputError::CaptureFailed(e.to_string()))?;

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);

        Ok(CaptureResult {
            width: width as u32,
            height: height as u32,
            captured_at: now,
            jpeg_bytes: jpeg,
        })
    }

    /// Capture the primary monitor in-memory as a JPEG.
    pub fn capture_primary_screen_jpeg(quality: u8) -> Result<CaptureResult, InputError> {
        let m = SystemMonitor::display_metrics();
        Self::capture_region_jpeg(0, 0, m.primary_width, m.primary_height, quality)
    }

    /// Capture the entire multi-monitor Win32 virtual desktop in-memory as a JPEG.
    pub fn capture_virtual_desktop_jpeg(quality: u8) -> Result<CaptureResult, InputError> {
        let m = SystemMonitor::display_metrics();
        Self::capture_region_jpeg(
            m.virtual_left,
            m.virtual_top,
            m.virtual_width,
            m.virtual_height,
            quality,
        )
    }

    /// Capture a specific window's rectangle via desktop `BitBlt`, falling back to `PrintWindow`.
    pub fn capture_window_jpeg(hwnd: isize, quality: u8) -> Result<CaptureResult, InputError> {
        let mut rect = RECT::default();
        let target_hwnd = HWND(hwnd as *mut c_void);
        // SAFETY: Queries rectangle bounds of a valid window handle.
        let ok = unsafe { GetWindowRect(target_hwnd, &mut rect).is_ok() };
        if !ok {
            return Err(InputError::CaptureFailed(format!(
                "GetWindowRect failed for HWND {hwnd}"
            )));
        }
        let w = (rect.right - rect.left).max(1);
        let h = (rect.bottom - rect.top).max(1);

        if let Ok(res) = Self::capture_region_jpeg(rect.left, rect.top, w, h, quality) {
            return Ok(res);
        }

        // Fallback: use `PrintWindow(..., PW_RENDERFULLCONTENT = 2)` on the window HWND directly,
        // which works even when Session DWM desktop BitBlt rejects cross-session screen DC handles.
        let env = Self::check_capture_environment();
        if !env.interactive {
            return Err(InputError::CaptureFailed(format!(
                "Capture blocked ({:?}): {}",
                env.state, env.detail
            )));
        }

        // SAFETY: Window DC, compatible memory DC, and DIB section are wrapped in RAII Drop guards.
        unsafe {
            let win_dc = GetWindowDC(Some(target_hwnd));
            if win_dc.is_invalid() {
                return Err(InputError::CaptureFailed(
                    "GetWindowDC failed for target window".to_string(),
                ));
            }
            let _dc_guard = ScreenDcGuard(Some(target_hwnd), win_dc);
            let mem_dc = CreateCompatibleDC(Some(win_dc));
            if mem_dc.is_invalid() {
                return Err(InputError::CaptureFailed(
                    "CreateCompatibleDC failed".into(),
                ));
            }
            let _mem_guard = MemDcGuard(mem_dc);
            let bmp = CreateCompatibleBitmap(win_dc, w, h);
            if bmp.is_invalid() {
                return Err(InputError::CaptureFailed(
                    "CreateCompatibleBitmap failed".into(),
                ));
            }
            let old = SelectObject(mem_dc, bmp.into());
            let _bmp_guard = BitmapGuard(mem_dc, bmp, old);

            let printed = PrintWindow(target_hwnd, mem_dc, PRINT_WINDOW_FLAGS(2)).as_bool()
                || PrintWindow(target_hwnd, mem_dc, PRINT_WINDOW_FLAGS(0)).as_bool();
            if !printed {
                return Err(InputError::CaptureFailed(
                    "Both desktop BitBlt and PrintWindow failed for window handle".into(),
                ));
            }

            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
            if GetDIBits(
                mem_dc,
                bmp,
                0,
                h as u32,
                Some(bgra.as_mut_ptr().cast()),
                &mut bmi,
                DIB_RGB_COLORS,
            ) == 0
            {
                return Err(InputError::CaptureFailed(
                    "PrintWindow GetDIBits failed".into(),
                ));
            }
            let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
            let mut non_zero = false;
            for px in bgra.as_chunks::<4>().0 {
                if px[0] != 0 || px[1] != 0 || px[2] != 0 {
                    non_zero = true;
                }
                rgb.push(px[2]);
                rgb.push(px[1]);
                rgb.push(px[0]);
            }
            if !non_zero {
                return Err(InputError::CaptureFailed(
                    "PrintWindow captured all-black frame; rejecting invalid surface".into(),
                ));
            }
            let mut jpeg = Vec::new();
            let mut cursor = Cursor::new(&mut jpeg);
            JpegEncoder::new_with_quality(&mut cursor, quality.clamp(30, 95))
                .write_image(&rgb, w as u32, h as u32, ColorType::Rgb8.into())
                .map_err(|e| InputError::CaptureFailed(e.to_string()))?;
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0);
            Ok(CaptureResult {
                width: w as u32,
                height: h as u32,
                captured_at: now,
                jpeg_bytes: jpeg,
            })
        }
    }

    /// Return `true` if `keys` matches an entry in `APPROVED_HOTKEYS`.
    pub fn is_hotkey_approved(keys: &[String]) -> bool {
        let normalized: Vec<String> = keys
            .iter()
            .map(|k| k.trim().to_ascii_lowercase())
            .filter(|k| !k.is_empty())
            .collect();
        APPROVED_HOTKEYS.iter().any(|allowed| {
            allowed.len() == normalized.len()
                && allowed.iter().zip(normalized.iter()).all(|(a, b)| a == b)
        })
    }

    /// Move and left-click strictly inside validated coordinates.
    pub fn click_validated(
        x: i32,
        y: i32,
        double_click: bool,
        target_window: Option<&WindowBounds>,
    ) -> Result<(), InputError> {
        let metrics = SystemMonitor::display_metrics();
        Self::validate_screen_point(x, y, &metrics, target_window)?;

        // Scale physical virtual-desktop coordinates into Win32's `[0, 65535]` absolute space
        // required when `MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK` is set.
        let norm_x = ((x - metrics.virtual_left) as f64 * 65535.0
            / (metrics.virtual_width.max(1) as f64))
            .round() as i32;
        let norm_y = ((y - metrics.virtual_top) as f64 * 65535.0
            / (metrics.virtual_height.max(1) as f64))
            .round() as i32;

        let make_mouse = |flags| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: norm_x,
                    dy: norm_y,
                    mouseData: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };

        let mut inputs = vec![
            make_mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK),
            make_mouse(MOUSEEVENTF_LEFTDOWN),
            make_mouse(MOUSEEVENTF_LEFTUP),
        ];
        if double_click {
            inputs.push(make_mouse(MOUSEEVENTF_LEFTDOWN));
            inputs.push(make_mouse(MOUSEEVENTF_LEFTUP));
        }

        // SAFETY: `inputs` slice holds valid `INPUT` structs passed by pointer and count.
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize != inputs.len() {
            return Err(InputError::SendInputFailed(format!(
                "Sent {sent}/{} mouse events",
                inputs.len()
            )));
        }
        Ok(())
    }

    /// Inject a vertical mouse-wheel scroll event (`delta` in wheel notches; positive = up).
    pub fn scroll(delta: i32) -> Result<(), InputError> {
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: (delta * 120) as u32,
                    dwFlags: MOUSEEVENTF_WHEEL,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        // SAFETY: Single valid `INPUT` struct.
        let sent = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
        if sent != 1 {
            return Err(InputError::SendInputFailed(
                "Scroll SendInput failed".to_string(),
            ));
        }
        Ok(())
    }

    /// Type arbitrary Unicode text via paired `KEYEVENTF_UNICODE` keydown/keyup `SendInput` events.
    pub fn type_text(text: &str) -> Result<(), InputError> {
        let mut inputs = Vec::new();
        for unit in text.encode_utf16() {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        if inputs.is_empty() {
            return Ok(());
        }
        // SAFETY: `inputs` slice contains valid UTF-16 `KEYBDINPUT` events.
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize != inputs.len() {
            return Err(InputError::SendInputFailed(
                "type_text SendInput mismatch".to_string(),
            ));
        }
        Ok(())
    }

    /// Inject an allowlisted keyboard shortcut (`APPROVED_HOTKEYS`), releasing keys in reverse order.
    pub fn send_approved_hotkey(keys: &[String]) -> Result<(), InputError> {
        if !Self::is_hotkey_approved(keys) {
            return Err(InputError::DisallowedHotkey(keys.join("+")));
        }

        let map_vk = |k: &str| -> Option<VIRTUAL_KEY> {
            match k.trim().to_ascii_lowercase().as_str() {
                "ctrl" => Some(VK_CONTROL),
                "alt" => Some(VK_MENU),
                "shift" => Some(VK_SHIFT),
                "win" => Some(VK_LWIN),
                "enter" => Some(VK_RETURN),
                "tab" => Some(VK_TAB),
                "esc" | "escape" => Some(VK_ESCAPE),
                "space" => Some(VK_SPACE),
                "backspace" => Some(VK_BACK),
                "delete" => Some(VK_DELETE),
                "up" => Some(VK_UP),
                "down" => Some(VK_DOWN),
                "left" => Some(VK_LEFT),
                "right" => Some(VK_RIGHT),
                "home" => Some(VK_HOME),
                "end" => Some(VK_END),
                "page_up" => Some(VK_PRIOR),
                "page_down" => Some(VK_NEXT),
                "f5" => Some(VK_F5),
                "f11" => Some(VK_F11),
                "plus" => Some(VK_OEM_PLUS),
                "minus" => Some(VK_OEM_MINUS),
                "media_play_pause" => Some(VK_MEDIA_PLAY_PAUSE),
                "media_next" => Some(VK_MEDIA_NEXT_TRACK),
                "media_prev" => Some(VK_MEDIA_PREV_TRACK),
                "media_stop" => Some(VK_MEDIA_STOP),
                "volume_mute" => Some(VK_VOLUME_MUTE),
                "volume_up" => Some(VK_VOLUME_UP),
                "volume_down" => Some(VK_VOLUME_DOWN),
                s if s.len() == 1 => {
                    let b = s.as_bytes()[0].to_ascii_uppercase();
                    Some(VIRTUAL_KEY(u16::from(b)))
                }
                _ => None,
            }
        };

        let vks: Vec<VIRTUAL_KEY> = keys.iter().filter_map(|k| map_vk(k)).collect();
        if vks.len() != keys.len() {
            return Err(InputError::DisallowedHotkey(keys.join("+")));
        }

        let mut inputs = Vec::new();
        for &vk in &vks {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        ..Default::default()
                    },
                },
            });
        }
        for &vk in vks.iter().rev() {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        dwFlags: KEYEVENTF_KEYUP,
                        ..Default::default()
                    },
                },
            });
        }
        // SAFETY: `inputs` holds valid press/release hotkey events.
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize != inputs.len() {
            return Err(InputError::SendInputFailed(
                "Hotkey SendInput mismatch".to_string(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn validates_bounds_safe_point_and_hotkey_whitelist() {
        let metrics = DisplayMetrics {
            primary_width: 1920,
            primary_height: 1080,
            virtual_left: -1920,
            virtual_top: 0,
            virtual_width: 3840,
            virtual_height: 1080,
        };
        assert!(ScreenInputController::validate_screen_point(-500, 300, &metrics, None).is_ok());
        assert!(matches!(
            ScreenInputController::validate_screen_point(-2000, 300, &metrics, None),
            Err(InputError::OutOfVirtualBounds { .. })
        ));

        let win = WindowBounds {
            left: 100,
            top: 100,
            right: 500,
            bottom: 400,
        };
        assert!(matches!(
            ScreenInputController::validate_screen_point(600, 200, &metrics, Some(&win)),
            Err(InputError::EscapesWindowBounds { .. })
        ));
        assert_eq!(
            ScreenInputController::calculate_safe_click_point(&win, 0.2).expect("safe"),
            (300, 250)
        );
        assert!(ScreenInputController::is_hotkey_approved(&[
            "ctrl".into(),
            "s".into()
        ]));
        assert!(!ScreenInputController::is_hotkey_approved(&[
            "alt".into(),
            "f4".into()
        ]));
    }
}
