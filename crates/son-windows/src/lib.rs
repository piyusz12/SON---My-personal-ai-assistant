//! Native Windows 11 OS Integration Spine for SON V3.
//!
//! Replaces legacy Python Win32/psutil/subprocess/UIA/capture code (`tools/windows_control.py`,
//! `core/execution/tier1_native`, `tier2_shell`, `tier3_uia`, `native_windows/`) with
//! type-safe Rust wrappers around Windows APIs (`windows-rs`), `sysinfo`, and bounded executors.

pub mod audio_ctl;
pub mod clipboard;
pub mod computer_use;
pub mod filesystem;
pub mod input;
pub mod monitoring;
pub mod ocr;
pub mod process;
pub mod shell;
pub mod ui_automation;
pub mod window;

pub use audio_ctl::{AudioControlError, AudioVolumeController};
pub use clipboard::{ClipboardController, ClipboardError};
pub use computer_use::{
    AdapterTier, ApplicationCapability, ComputerUseError, WindowInspectionReport,
    WindowsActionOutcome, WindowsComputerUse,
};
pub use filesystem::{FileEntry, FsError, OfficeDocFormat, SafeFilesystem};
pub use input::{
    CaptureEnvironmentReport, CaptureResult, DesktopCaptureState, HotkeySpec, ScreenInputController,
};
pub use monitoring::{BatteryInfo, DisplayMetrics, SystemMonitor, SystemSnapshot};
pub use ocr::{NativeOcr, OcrError};
pub use process::{ExecutableEntry, NativeProcessManager, ProcessInfo};
pub use shell::{ControlledShellRunner, ShellOutput};
pub use ui_automation::{BoundingBox, UIElement, UiaClient, UiaError, UiaHealthReport};
pub use window::{WindowInfo, WindowManager};
