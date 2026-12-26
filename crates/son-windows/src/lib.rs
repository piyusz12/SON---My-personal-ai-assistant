//! Native Windows 11 OS Integration Spine for SON V3.
//!
//! Replaces legacy Python Win32/psutil/subprocess/UIA/capture code (`tools/windows_control.py`,
//! `core/execution/tier1_native`, `tier2_shell`, `tier3_uia`, `native_windows/`) with
//! type-safe Rust wrappers around Windows APIs (`windows-rs`), `sysinfo`, and bounded executors.
//!
//! Covers CoreAudio volume (`audio_ctl`), Win32 clipboard (`clipboard`), WinRT OCR (`ocr`),
//! GDI capture and `SendInput` (`input`), COM STA UI Automation (`ui_automation`), window
//! lifecycle (`window`), high-level app automation (`computer_use`), jailed filesystem & OpenXML
//! (`filesystem`), allowlisted processes/shell (`process`, `shell`), and telemetry (`monitoring`).

pub mod app_discovery;
pub mod audio_ctl;
pub mod clipboard;
pub mod computer_use;
pub mod dpapi;
pub mod filesystem;
pub mod input;
pub mod isolation;
pub mod job_object;
pub mod live_capture;
pub mod monitoring;
pub mod ocr;
pub mod power;
pub mod process;
pub mod shell;
pub mod ui_automation;
pub mod wgc_capture;
pub mod window;

pub use app_discovery::{discover_start_menu_apps, normalize_app_key};
pub use audio_ctl::{AudioControlError, AudioVolumeController};
pub use clipboard::{ClipboardController, ClipboardError};
pub use computer_use::{
    AdapterTier, ApplicationCapability, ComputerUseError, WindowInspectionReport,
    WindowsActionOutcome, WindowsComputerUse,
};
pub use dpapi::{dpapi_protect, dpapi_unprotect, DpapiError, DpapiSecretVault};
pub use filesystem::{FileEntry, FsError, OfficeDocFormat, SafeFilesystem};
pub use input::{
    CaptureEnvironmentReport, CaptureResult, DesktopCaptureState, HotkeySpec, ScreenInputController,
};
pub use isolation::{describe_isolation_posture, IsolationLevel, IsolationPostureReport};
pub use job_object::{JobObjectError, JobObjectLimits, JobObjectStatus, WinJobObject};
pub use live_capture::{
    capture_live_target, capture_live_target_with_backend, check_live_capture_allowed,
    enable_per_monitor_dpi_awareness, enumerate_monitors, is_protected_window,
    resize_jpeg_if_needed, CapturePrivacyDecision, LiveCaptureFrame, LiveCaptureTarget,
    MonitorDescriptor, DEFAULT_PROTECTED_WINDOW_KEYWORDS,
};
pub use wgc_capture::{
    capture_wgc_monitor_jpeg, capture_wgc_window_jpeg, is_wgc_supported, CaptureBackendKind,
};
pub use monitoring::{BatteryInfo, DisplayMetrics, SystemMonitor, SystemSnapshot};
pub use ocr::{NativeOcr, OcrError};
pub use power::{PowerAction, PowerController, PowerError};
pub use process::{ExecutableEntry, NativeProcessManager, ProcessInfo};
pub use shell::{ControlledShellRunner, ShellOutput};
pub use ui_automation::{BoundingBox, UIElement, UiaClient, UiaError, UiaHealthReport};
pub use window::{WindowInfo, WindowManager};
