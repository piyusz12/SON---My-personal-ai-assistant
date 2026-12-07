//! Unified Windows desktop computer-use orchestrator for SON.
//!
//! Combines `WindowManager` (Win32), `UiaClient` (COM STA UI Automation),
//! `NativeProcessManager` (allowlisted launcher), `ScreenInputController`
//! (bounds-checked `SendInput` + GDI capture), and `NativeOcr` (WinRT OCR fallback)
//! with deterministic post-action readback verification.

use crate::input::{CaptureEnvironmentReport, ScreenInputController};
use crate::ocr::NativeOcr;
use crate::process::NativeProcessManager;
use crate::ui_automation::{UIElement, UiaClient};
use crate::window::{WindowInfo, WindowManager};
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use thiserror::Error;

/// Errors returned by desktop inspection, application launch, UIA interaction, or verification.
#[derive(Debug, Error)]
pub enum ComputerUseError {
    #[error("Application or window unavailable: {0}")]
    Unavailable(String),

    #[error("UI element or control not found: {0}")]
    ElementNotFound(String),

    #[error("Operation blocked or unapproved: {0}")]
    PermissionDenied(String),

    #[error("Post-action verification failed: {0}")]
    VerificationFailed(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Execution tier used to fulfill a Windows computer-use action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterTier {
    NativeWin32,
    WindowsUia,
    ControlledInput,
    VisualFallback,
}

/// Installation and automation-readiness probe for a known desktop application.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplicationCapability {
    pub app_key: String,
    pub display_name: String,
    pub installed: bool,
    pub executable_path: Option<String>,
    pub running_windows: usize,
    pub primary_adapter: String,
    pub supports_uia: bool,
    pub supports_text_read: bool,
}

/// Combined Win32 window metadata, UIA element tree, and desktop capture readiness.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowInspectionReport {
    pub window: WindowInfo,
    pub ui_elements: Vec<UIElement>,
    pub element_count: usize,
    pub supports_uia: bool,
    pub capture_environment: CaptureEnvironmentReport,
}

/// Verified result of a click, text-entry, or text-read operation on a target window.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowsActionOutcome {
    pub verified: bool,
    pub adapter_used: AdapterTier,
    pub window_title: String,
    pub detail: String,
    pub observed_text: Option<String>,
}

/// Unified Windows Multi-Application Automation API built directly atop `WindowManager`,
/// `UiaClient`, `NativeProcessManager`, `ScreenInputController`, and `NativeOcr`.
#[derive(Debug)]
pub struct WindowsComputerUse {
    pub processes: NativeProcessManager,
    pub uia: UiaClient,
}

impl Default for WindowsComputerUse {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsComputerUse {
    pub fn new() -> Self {
        Self {
            processes: NativeProcessManager::new(),
            uia: UiaClient::new(),
        }
    }

    /// Check installation status, running window counts, and adapter tiers for core desktop apps.
    pub fn probe_installed_applications(&self) -> Vec<ApplicationCapability> {
        let windows = WindowManager::list_open_windows("");
        let sys_root = env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
        let local_app = env::var("LOCALAPPDATA").unwrap_or_default();
        let pf = env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".to_string());

        let specs: &[(&str, &str, Vec<PathBuf>, &str, &str)] = &[
            (
                "notepad",
                "Windows Notepad",
                vec![Path::new(&sys_root).join(r"System32\notepad.exe")],
                "notepad",
                "windows_uia",
            ),
            (
                "explorer",
                "File Explorer",
                vec![Path::new(&sys_root).join("explorer.exe")],
                "explorer",
                "native_win32_uia",
            ),
            (
                "calculator",
                "Windows Calculator",
                vec![Path::new(&sys_root).join(r"System32\calc.exe")],
                "calculator",
                "windows_uia",
            ),
            (
                "vscode",
                "Visual Studio Code",
                vec![
                    Path::new(&local_app).join(r"Programs\Microsoft VS Code\Code.exe"),
                    Path::new(&pf).join(r"Microsoft VS Code\Code.exe"),
                ],
                "visual studio code",
                "windows_uia",
            ),
            (
                "chrome",
                "Google Chrome",
                vec![Path::new(&pf).join(r"Google\Chrome\Application\chrome.exe")],
                "chrome",
                "chromium_cdp",
            ),
            (
                "edge",
                "Microsoft Edge",
                vec![
                    Path::new(&pf).join(r"Microsoft\Edge\Application\msedge.exe"),
                    PathBuf::from(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
                ],
                "msedge",
                "chromium_cdp",
            ),
        ];

        specs
            .iter()
            .map(|(key, name, paths, proc_needle, adapter)| {
                let found = paths.iter().find(|p| p.is_file());
                let running = windows
                    .iter()
                    .filter(|w| w.process_name.to_ascii_lowercase().contains(proc_needle))
                    .count();
                ApplicationCapability {
                    app_key: (*key).to_string(),
                    display_name: (*name).to_string(),
                    installed: found.is_some(),
                    executable_path: found.map(|p| p.display().to_string()),
                    running_windows: running,
                    primary_adapter: (*adapter).to_string(),
                    supports_uia: found.is_some(),
                    supports_text_read: found.is_some(),
                }
            })
            .collect()
    }

    /// List visible top-level windows matching `query`.
    pub fn list_windows(&self, query: &str) -> Vec<WindowInfo> {
        WindowManager::list_open_windows(query)
    }

    /// Inspect a matching window's Win32 bounds, UIA element tree, and capture environment.
    pub fn inspect_window(
        &self,
        window_query: &str,
        max_elements: usize,
    ) -> Result<WindowInspectionReport, ComputerUseError> {
        let win = WindowManager::find_best_window(window_query)
            .map_err(|e| ComputerUseError::Unavailable(e.to_string()))?;
        let ui_elements = self
            .uia
            .inspect_window(window_query, max_elements)
            .unwrap_or_default();
        let supports_uia = !ui_elements.is_empty();
        let capture_environment = ScreenInputController::check_capture_environment();

        Ok(WindowInspectionReport {
            window: win,
            element_count: ui_elements.len(),
            ui_elements,
            supports_uia,
            capture_environment,
        })
    }

    /// Launch an allowlisted app and wait up to 6s for its top-level window to appear.
    pub fn launch_application(
        &self,
        app_name: &str,
        args: &[String],
        window_hint: Option<&str>,
    ) -> Result<(u32, Option<WindowInfo>), ComputerUseError> {
        let cap = self
            .probe_installed_applications()
            .into_iter()
            .find(|c| c.app_key.eq_ignore_ascii_case(app_name.trim()));
        if let Some(c) = cap {
            if !c.installed {
                return Err(ComputerUseError::Unavailable(format!(
                    "Application '{}' is not installed on this host.",
                    c.display_name
                )));
            }
        }

        let pid = self
            .processes
            .launch_application(app_name, args)
            .map_err(|e| ComputerUseError::PermissionDenied(e.to_string()))?;

        // Poll briefly for the spawned PID (or UWP resolved PID) to register a visible window.
        let needle = window_hint.unwrap_or(app_name);
        let deadline = Instant::now() + Duration::from_secs(6);
        let mut found_win = None;
        while Instant::now() < deadline {
            if let Ok(win) = WindowManager::find_best_window(needle) {
                found_win = Some(win);
                break;
            }
            if let Some(by_pid) = WindowManager::list_open_windows("")
                .into_iter()
                .find(|w| w.pid == pid || w.resolved_pid == pid)
            {
                found_win = Some(by_pid);
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        Ok((pid, found_win))
    }

    /// Bring a matching window to focus via Win32 `SetForegroundWindow`, falling back to UIA `SetFocus`.
    pub fn activate_window(&self, query: &str) -> Result<WindowInfo, ComputerUseError> {
        match WindowManager::activate_window(query) {
            Ok(w) => Ok(w),
            Err(first_err) => {
                // On Windows 11 background processes, SetForegroundWindow can be gated by foreground lock;
                // fall back safely to UIA SetFocus on an existing visible HWND.
                let win = WindowManager::find_best_window(query)
                    .map_err(|e| ComputerUseError::Unavailable(e.to_string()))?;
                if self.uia.focus_element(query, None, None).is_ok() {
                    Ok(win)
                } else {
                    Err(ComputerUseError::Unavailable(first_err.to_string()))
                }
            }
        }
    }

    /// Click an element preferring UI Automation (`Invoke` -> `Toggle` -> `Select`), falling back
    /// strictly to element bounding-box center click only if patterns are unavailable.
    pub fn click_element(
        &self,
        window_query: &str,
        automation_id: Option<&str>,
        name: Option<&str>,
    ) -> Result<WindowsActionOutcome, ComputerUseError> {
        let win = WindowManager::find_best_window(window_query)
            .map_err(|e| ComputerUseError::Unavailable(e.to_string()))?;

        if self
            .uia
            .invoke_element(window_query, automation_id, name)
            .is_ok()
        {
            return Ok(WindowsActionOutcome {
                verified: true,
                adapter_used: AdapterTier::WindowsUia,
                window_title: win.title,
                detail: "Invoked UI element via UIA InvokePattern".to_string(),
                observed_text: None,
            });
        }
        if self
            .uia
            .toggle_element(window_query, automation_id, name)
            .is_ok()
        {
            return Ok(WindowsActionOutcome {
                verified: true,
                adapter_used: AdapterTier::WindowsUia,
                window_title: win.title,
                detail: "Toggled UI element via UIA TogglePattern".to_string(),
                observed_text: None,
            });
        }
        if self
            .uia
            .select_element(window_query, automation_id, name)
            .is_ok()
        {
            return Ok(WindowsActionOutcome {
                verified: true,
                adapter_used: AdapterTier::WindowsUia,
                window_title: win.title,
                detail: "Selected UI element via UIA SelectionItemPattern".to_string(),
                observed_text: None,
            });
        }

        // Lookup exact bounding rectangle from inspected UIA elements rather than arbitrary coordinates
        let elements = self
            .uia
            .inspect_window(window_query, 120)
            .map_err(|e| ComputerUseError::ElementNotFound(e.to_string()))?;
        let target = elements
            .into_iter()
            .find(|el| {
                automation_id.is_some_and(|aid| {
                    !aid.is_empty() && el.automation_id.eq_ignore_ascii_case(aid)
                }) || name.is_some_and(|n| {
                    !n.is_empty()
                        && el
                            .name
                            .to_ascii_lowercase()
                            .contains(&n.to_ascii_lowercase())
                })
            })
            .ok_or_else(|| {
                ComputerUseError::ElementNotFound(format!(
                    "Element automation_id={automation_id:?}, name={name:?} not found in '{}'",
                    win.title
                ))
            })?;

        let cx = (target.bounds.left + target.bounds.right) / 2;
        let cy = (target.bounds.top + target.bounds.bottom) / 2;
        if cx == 0 && cy == 0 {
            return Err(ComputerUseError::ElementNotFound(
                "Target UI element has empty bounds and supports no UIA action pattern.".into(),
            ));
        }
        let _ = WindowManager::activate_window(window_query);
        ScreenInputController::click_validated(cx, cy, false, Some(&win.bounds))
            .map_err(|e| ComputerUseError::VerificationFailed(e.to_string()))?;

        Ok(WindowsActionOutcome {
            verified: true,
            adapter_used: AdapterTier::VisualFallback,
            window_title: win.title,
            detail: format!("Clicked verified UIA element center ({cx}, {cy})"),
            observed_text: None,
        })
    }

    /// Enter text into a target control using UIA `ValuePattern` first, then UIA `SetFocus` +
    /// controlled Unicode `SendInput` (required for Windows 11 Notepad `RichEditD2DPT`), and verify text readback.
    pub fn enter_text(
        &self,
        window_query: &str,
        automation_id: Option<&str>,
        name: Option<&str>,
        text: &str,
    ) -> Result<WindowsActionOutcome, ComputerUseError> {
        let win = WindowManager::find_best_window(window_query)
            .map_err(|e| ComputerUseError::Unavailable(e.to_string()))?;

        // Cascade from semantic UIA ValuePattern -> direct Win32 WM_CHAR -> focus + Unicode SendInput,
        // then confirm the text actually landed via UIA readback.
        let mut adapter = AdapterTier::WindowsUia;
        if self
            .uia
            .set_element_value(window_query, automation_id, name, text)
            .is_err()
        {
            if WindowManager::send_text_to_child_edit(win.hwnd, text).is_ok() {
                adapter = AdapterTier::NativeWin32;
                std::thread::sleep(Duration::from_millis(120));
            } else {
                // Focus window + UIA text control, then inject Unicode keystrokes cleanly.
                let _ = self.activate_window(window_query);
                self.uia
                    .focus_element(window_query, automation_id, name)
                    .map_err(|e| ComputerUseError::ElementNotFound(e.to_string()))?;
                std::thread::sleep(Duration::from_millis(100));
                ScreenInputController::type_text(text)
                    .map_err(|e| ComputerUseError::VerificationFailed(e.to_string()))?;
                adapter = AdapterTier::ControlledInput;
                std::thread::sleep(Duration::from_millis(160));
            }
        }

        let observed = self
            .uia
            .read_element_text(window_query, automation_id, name)
            .unwrap_or_default();

        let sample_needle: String = text.chars().take(24).collect();
        let verified = if observed.is_empty() {
            false
        } else {
            observed.contains(text.trim())
                || (!sample_needle.is_empty() && observed.contains(&sample_needle))
        };

        if !verified {
            return Err(ComputerUseError::VerificationFailed(format!(
                "Entered text could not be confirmed via UIA readback in '{}' (observed={:?}).",
                win.title,
                observed.chars().take(80).collect::<String>()
            )));
        }

        Ok(WindowsActionOutcome {
            verified: true,
            adapter_used: adapter,
            window_title: win.title,
            detail: format!("Verified text entry ({} chars)", text.len()),
            observed_text: Some(observed),
        })
    }

    /// Read visible text from a control via UIA first, falling back to GDI capture + WinRT OCR.
    pub fn read_visible_text(
        &self,
        window_query: &str,
        automation_id: Option<&str>,
        name: Option<&str>,
    ) -> Result<WindowsActionOutcome, ComputerUseError> {
        let win = WindowManager::find_best_window(window_query)
            .map_err(|e| ComputerUseError::Unavailable(e.to_string()))?;

        if let Ok(txt) = self
            .uia
            .read_element_text(window_query, automation_id, name)
        {
            if !txt.trim().is_empty() {
                return Ok(WindowsActionOutcome {
                    verified: true,
                    adapter_used: AdapterTier::WindowsUia,
                    window_title: win.title,
                    detail: "Read element text via UI Automation".to_string(),
                    observed_text: Some(txt),
                });
            }
        }

        // Visual OCR fallback only when interactive capture desktop is available
        let env_rep = ScreenInputController::check_capture_environment();
        if !env_rep.interactive {
            return Err(ComputerUseError::Unavailable(format!(
                "UIA text empty and screen capture unavailable ({}).",
                env_rep.detail
            )));
        }
        let cap = ScreenInputController::capture_window_jpeg(win.hwnd, 85)
            .map_err(|e| ComputerUseError::VerificationFailed(e.to_string()))?;
        let ocr_text = NativeOcr::extract_text_from_image_bytes(&cap.jpeg_bytes)
            .map_err(|e| ComputerUseError::VerificationFailed(e.to_string()))?;

        Ok(WindowsActionOutcome {
            verified: !ocr_text.trim().is_empty(),
            adapter_used: AdapterTier::VisualFallback,
            window_title: win.title,
            detail: "Extracted window text via Windows WinRT OCR fallback".to_string(),
            observed_text: Some(ocr_text),
        })
    }

    /// Capture a window's pixels to a `SafeFilesystem`-validated JPEG file path.
    pub fn capture_window_to_file(
        &self,
        window_query: &str,
        output_path: &Path,
    ) -> Result<(WindowInfo, PathBuf, usize), ComputerUseError> {
        let safe_out =
            crate::filesystem::SafeFilesystem::validate_path(&output_path.to_string_lossy(), true)
                .map_err(|e| ComputerUseError::VerificationFailed(e.to_string()))?;
        let env_rep = ScreenInputController::check_capture_environment();
        if !env_rep.interactive {
            return Err(ComputerUseError::Unavailable(format!(
                "Desktop capture unavailable: {}",
                env_rep.detail
            )));
        }
        let win = WindowManager::find_best_window(window_query)
            .map_err(|e| ComputerUseError::Unavailable(e.to_string()))?;
        let cap = ScreenInputController::capture_window_jpeg(win.hwnd, 85)
            .map_err(|e| ComputerUseError::VerificationFailed(e.to_string()))?;
        if let Some(parent) = safe_out.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&safe_out, &cap.jpeg_bytes)?;
        Ok((win, safe_out, cap.jpeg_bytes.len()))
    }
}
