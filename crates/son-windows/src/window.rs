//! Win32 top-level window discovery, UWP child PID resolution, and window manipulation.
//!
//! Bridges SON to `EnumWindows`, `GetForegroundWindow`, `ShowWindow`, `SetWindowPos`,
//! `SystemParametersInfoW` (work-area snapping), and direct child-edit `WM_CHAR` delivery.

use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::path::Path;
use thiserror::Error;
use windows::core::{BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, SendMessageW,
    SetForegroundWindow, SetWindowPos, ShowWindow, SystemParametersInfoW, HWND_TOP,
    SPI_GETWORKAREA, SWP_NOZORDER, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_CHAR,
};

/// Errors from missing window handles, invalid snap targets, or Win32 API calls.
#[derive(Debug, Error)]
pub enum WindowError {
    #[error("No visible window found matching '{0}'.")]
    NotFound(String),

    #[error("Invalid snap position '{0}'. Expected one of: left, right, top, bottom, full.")]
    InvalidSnapPosition(String),

    #[error("Win32 window operation failed: {0}")]
    Win32(String),
}

/// Win32 screen-space rectangle (`left`, `top`, `right`, `bottom`) for a window or control.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WindowBounds {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl WindowBounds {
    pub fn width(&self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub fn contains_point(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

/// Metadata for a visible top-level Win32 or UWP window.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub title: String,
    pub class_name: String,
    pub pid: u32,
    pub resolved_pid: u32,
    pub process_name: String,
    pub executable_path: String,
    pub is_uwp_frame: bool,
    pub bounds: WindowBounds,
}

/// Stateless Win32 window enumeration, focus, snapping, and edit-control helper.
#[derive(Debug, Default)]
pub struct WindowManager;

// RAII wrapper guaranteeing `CloseHandle` runs on every `OpenProcess` handle.
struct HandleGuard(HANDLE);
impl Drop for HandleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: Releases process handle opened with `OpenProcess`.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

struct ChildPidProbe {
    frame_pid: u32,
    child_pid: Option<u32>,
}

// SAFETY: Synchronous child enumeration callback reading child window owning PIDs.
unsafe extern "system" fn enum_uwp_child_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let probe = &mut *(lparam.0 as *mut ChildPidProbe);
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid != 0 && pid != probe.frame_pid {
        probe.child_pid = Some(pid);
        return BOOL(0);
    }
    BOOL(1)
}

unsafe fn query_process_image(pid: u32) -> (String, String) {
    if pid == 0 {
        return (String::new(), String::new());
    }
    let Ok(proc_handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return (String::new(), String::new());
    };
    let _guard = HandleGuard(proc_handle);
    let mut buf = [0u16; 512];
    let mut size = buf.len() as u32;
    if QueryFullProcessImageNameW(
        proc_handle,
        PROCESS_NAME_WIN32,
        PWSTR(buf.as_mut_ptr()),
        &mut size,
    )
    .is_ok()
    {
        let exe = String::from_utf16_lossy(&buf[..size as usize]);
        let name = Path::new(&exe)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        (name, exe)
    } else {
        (String::new(), String::new())
    }
}

unsafe fn build_window_info(hwnd: HWND, title: String) -> WindowInfo {
    let mut cls_buf = [0u16; 128];
    let cls_len = GetClassNameW(hwnd, &mut cls_buf);
    let class_name = if cls_len > 0 {
        String::from_utf16_lossy(&cls_buf[..cls_len as usize])
    } else {
        String::new()
    };

    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));

    let mut resolved_pid = pid;
    // Windows 11 UWP apps run inside an `ApplicationFrameWindow` owned by `ApplicationFrameHost.exe`;
    // scan child windows for the first distinct PID to resolve the actual hosted app process.
    let mut is_uwp_frame = class_name.eq_ignore_ascii_case("ApplicationFrameWindow");
    if is_uwp_frame {
        let mut probe = ChildPidProbe {
            frame_pid: pid,
            child_pid: None,
        };
        let ptr = (&raw mut probe) as isize;
        let _ = EnumChildWindows(Some(hwnd), Some(enum_uwp_child_proc), LPARAM(ptr));
        if let Some(cpid) = probe.child_pid {
            resolved_pid = cpid;
        }
    }

    let (process_name, executable_path) = query_process_image(resolved_pid);
    if executable_path.to_ascii_lowercase().contains("windowsapps") {
        is_uwp_frame = true;
    }

    let mut rect = RECT::default();
    let _ = GetWindowRect(hwnd, &mut rect);

    WindowInfo {
        hwnd: hwnd.0 as isize,
        title,
        class_name,
        pid,
        resolved_pid,
        process_name,
        executable_path,
        is_uwp_frame,
        bounds: WindowBounds {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        },
    }
}

struct EnumState {
    query_lower: String,
    items: Vec<WindowInfo>,
}

// SAFETY: Win32 callback invoked synchronously by `EnumWindows` with valid `LPARAM` pointer to `EnumState`.
unsafe extern "system" fn enum_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return BOOL(1);
    }

    let mut buf = vec![0u16; (len as usize) + 1];
    let copied = GetWindowTextW(hwnd, &mut buf);
    if copied <= 0 {
        return BOOL(1);
    }
    let title = String::from_utf16_lossy(&buf[..copied as usize])
        .trim()
        .to_string();
    if title.is_empty() {
        return BOOL(1);
    }

    let info = build_window_info(hwnd, title);
    let state = &mut *(lparam.0 as *mut EnumState);
    if !state.query_lower.is_empty() {
        let q = &state.query_lower;
        let matched = info.title.to_ascii_lowercase().contains(q)
            || info.process_name.to_ascii_lowercase().contains(q)
            || info.class_name.to_ascii_lowercase().contains(q)
            || info.executable_path.to_ascii_lowercase().contains(q)
            || info.pid.to_string() == *q
            || info.resolved_pid.to_string() == *q;
        if !matched {
            return BOOL(1);
        }
    }

    state.items.push(info);
    BOOL(1)
}

impl WindowManager {
    /// Enumerate all visible titled top-level windows, optionally filtered by `query`.
    pub fn list_open_windows(query: &str) -> Vec<WindowInfo> {
        let mut state = EnumState {
            query_lower: query.trim().to_ascii_lowercase(),
            items: Vec::new(),
        };
        let ptr = (&raw mut state) as isize;
        // SAFETY: `EnumWindows` finishes synchronously before `state` drops.
        unsafe {
            let _ = EnumWindows(Some(enum_windows_proc), LPARAM(ptr));
        }
        state.items
    }

    /// Resolve top-level HWND matching title, process name (`notepad.exe`, `Code.exe`),
    /// UWP inner app, class name, or PID with exact matches ranked first.
    pub fn find_best_window(query: &str) -> Result<WindowInfo, WindowError> {
        let mut candidates = Self::list_open_windows(query);
        if candidates.is_empty() {
            return Err(WindowError::NotFound(query.to_string()));
        }
        let q = query.trim().to_ascii_lowercase();
        candidates.sort_by(|a, b| {
            // Prefer exact title/process matches and windows with a non-zero visible rectangle.
            let score = |w: &WindowInfo| -> (u8, i32) {
                let proc_stem = w.process_name.trim_end_matches(".exe").to_ascii_lowercase();
                let exact = u8::from(
                    w.title.eq_ignore_ascii_case(&q)
                        || w.process_name.eq_ignore_ascii_case(&q)
                        || proc_stem == q,
                );
                let visible_area = (w.bounds.width() > 0 && w.bounds.height() > 0) as i32;
                (exact, visible_area)
            };
            score(b).cmp(&score(a))
        });
        Ok(candidates.remove(0))
    }

    /// Return metadata for the current foreground Win32 window, if any.
    pub fn get_active_window() -> Option<WindowInfo> {
        // SAFETY: `GetForegroundWindow` returns nullable HWND.
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() {
                return None;
            }
            let len = GetWindowTextLengthW(hwnd);
            let mut title = String::new();
            if len > 0 {
                let mut buf = vec![0u16; (len as usize) + 1];
                let copied = GetWindowTextW(hwnd, &mut buf);
                if copied > 0 {
                    title = String::from_utf16_lossy(&buf[..copied as usize])
                        .trim()
                        .to_string();
                }
            }
            Some(build_window_info(hwnd, title))
        }
    }

    fn find_hwnd(title_query: &str) -> Result<WindowInfo, WindowError> {
        Self::find_best_window(title_query)
    }

    /// Restore and bring the best matching window for `title_query` to the foreground.
    pub fn activate_window(title_query: &str) -> Result<WindowInfo, WindowError> {
        let info = Self::find_hwnd(title_query)?;
        let hwnd = HWND(info.hwnd as *mut c_void);
        // SAFETY: Valid top-level window handle retrieved from `EnumWindows`.
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            if !SetForegroundWindow(hwnd).as_bool() {
                return Err(WindowError::Win32(
                    "SetForegroundWindow returned false".to_string(),
                ));
            }
        }
        Ok(info)
    }

    /// Locate a visible active child edit control (`RichEditD2DPT`, `Edit`, `RICHEDIT50W`) and deliver
    /// UTF-16 `WM_CHAR` messages directly without stealing global desktop foreground focus.
    /// Checking `IsWindowVisible` ensures Windows 11 tabbed Notepad targets the active tab rather than
    /// a hidden background tab control.
    pub fn send_text_to_child_edit(parent_hwnd: isize, text: &str) -> Result<String, WindowError> {
        struct EditProbe {
            visible: Option<(HWND, String)>,
            fallback: Option<(HWND, String)>,
        }
        // SAFETY: Child enumeration callback matching standard Win32 edit classes.
        unsafe extern "system" fn enum_edit_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let probe = &mut *(lparam.0 as *mut EditProbe);
            let mut cls_buf = [0u16; 128];
            let cls_len = GetClassNameW(hwnd, &mut cls_buf);
            let cls = if cls_len > 0 {
                String::from_utf16_lossy(&cls_buf[..cls_len as usize])
            } else {
                String::new()
            };
            let lower = cls.to_ascii_lowercase();
            if lower == "richeditd2dpt" || lower == "edit" || lower.starts_with("richedit") {
                if IsWindowVisible(hwnd).as_bool() {
                    probe.visible = Some((hwnd, cls));
                    return BOOL(0);
                } else if probe.fallback.is_none() {
                    probe.fallback = Some((hwnd, cls));
                }
            }
            BOOL(1)
        }

        let mut probe = EditProbe {
            visible: None,
            fallback: None,
        };
        // SAFETY: Valid parent HWND queried from `EnumWindows`.
        unsafe {
            let _ = EnumChildWindows(
                Some(HWND(parent_hwnd as *mut c_void)),
                Some(enum_edit_proc),
                LPARAM(&mut probe as *mut EditProbe as isize),
            );
        }

        let (edit_hwnd, class_name) = probe.visible.or(probe.fallback).ok_or_else(|| {
            WindowError::NotFound("No native Edit/RichEdit child control found".to_string())
        })?;

        for unit in text.encode_utf16() {
            // SAFETY: Sends UTF-16 character message synchronously to valid child edit HWND.
            unsafe {
                let _ = SendMessageW(
                    edit_hwnd,
                    WM_CHAR,
                    Some(WPARAM(usize::from(unit))),
                    Some(LPARAM(0)),
                );
            }
        }
        Ok(class_name)
    }

    /// Minimize the best matching window for `title_query`.
    pub fn minimize_window(title_query: &str) -> Result<WindowInfo, WindowError> {
        let info = Self::find_hwnd(title_query)?;
        let hwnd = HWND(info.hwnd as *mut core::ffi::c_void);
        // SAFETY: Valid top-level window handle retrieved from `EnumWindows`.
        unsafe {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
        }
        Ok(info)
    }

    /// Maximize the best matching window for `title_query`.
    pub fn maximize_window(title_query: &str) -> Result<WindowInfo, WindowError> {
        let info = Self::find_hwnd(title_query)?;
        let hwnd = HWND(info.hwnd as *mut core::ffi::c_void);
        // SAFETY: Valid top-level window handle retrieved from `EnumWindows`.
        unsafe {
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
        }
        Ok(info)
    }

    /// Restore the best matching window for `title_query` from minimized/maximized state.
    pub fn restore_window(title_query: &str) -> Result<WindowInfo, WindowError> {
        let info = Self::find_hwnd(title_query)?;
        let hwnd = HWND(info.hwnd as *mut core::ffi::c_void);
        // SAFETY: Valid top-level window handle retrieved from `EnumWindows`.
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        Ok(info)
    }

    /// Snap a window to `left`, `right`, `top`, `bottom`, or `full` of the desktop work area.
    pub fn snap_window(title_query: &str, position: &str) -> Result<WindowInfo, WindowError> {
        let pos = position.trim().to_ascii_lowercase();
        if !matches!(pos.as_str(), "left" | "right" | "top" | "bottom" | "full") {
            return Err(WindowError::InvalidSnapPosition(position.to_string()));
        }
        let info = Self::find_hwnd(title_query)?;
        let hwnd = HWND(info.hwnd as *mut core::ffi::c_void);

        // Query `SPI_GETWORKAREA` instead of raw screen size so snapped windows do not overlap the taskbar.
        let mut work_area = RECT::default();
        // SAFETY: `work_area` points to valid `RECT` on stack.
        unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&raw mut work_area).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
            .map_err(|e| WindowError::Win32(e.to_string()))?;
        }

        let wa_w = work_area.right - work_area.left;
        let wa_h = work_area.bottom - work_area.top;
        let (x, y, w, h) = match pos.as_str() {
            "left" => (work_area.left, work_area.top, wa_w / 2, wa_h),
            "right" => (work_area.left + wa_w / 2, work_area.top, wa_w / 2, wa_h),
            "top" => (work_area.left, work_area.top, wa_w, wa_h / 2),
            "bottom" => (work_area.left, work_area.top + wa_h / 2, wa_w, wa_h / 2),
            _ => (work_area.left, work_area.top, wa_w, wa_h),
        };

        // SAFETY: Valid HWND and computed work-area bounds.
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            SetWindowPos(hwnd, Some(HWND_TOP), x, y, w, h, SWP_NOZORDER)
                .map_err(|e| WindowError::Win32(e.to_string()))?;
        }
        Ok(info)
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn validates_snap_positions_and_enumerates_windows() {
        assert!(matches!(
            WindowManager::snap_window("anything", "diagonal"),
            Err(WindowError::InvalidSnapPosition(_))
        ));
        let _windows = WindowManager::list_open_windows("");
        assert!(matches!(
            WindowManager::find_hwnd("__son_nonexistent_window_999__"),
            Err(WindowError::NotFound(_))
        ));
    }
}
