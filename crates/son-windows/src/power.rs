//! Safe Windows 11 Power, Lock, Sleep & Display Brightness Controls.
//!
//! Provides strictly typed, non-interpolated Win32 & WMI power/brightness operations:
//! - `LockWorkStation` (`Win32_System_Shutdown`) for instant workstation lock.
//! - `SetSuspendState` (`Win32_System_Power`) for sleep transition.
//! - Hardcoded `shutdown.exe` flags (`/s /t 5`, `/r /t 5`, `/a`) ONLY after `RiskTier::High` HITL confirmation.
//! - Hidden CIM query/setter for laptop eDP panel `WmiMonitorBrightness`.

use serde::{Deserialize, Serialize};
use std::os::windows::process::CommandExt;
use std::process::Command;
use thiserror::Error;
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::LockWorkStation;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Error)]
pub enum PowerError {
    #[error("Power action failed: {0}")]
    ActionFailed(String),

    #[error("Brightness percent must be 0..=100, got {0}")]
    InvalidBrightness(i32),

    #[error("Display brightness control is not supported on this monitor: {0}")]
    BrightnessUnavailable(String),

    #[error("Unknown power action '{0}'. Expected: lock, sleep, restart, shutdown, abort.")]
    InvalidAction(String),
}

/// Supported Windows power/session state transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerAction {
    Lock,
    Sleep,
    Restart,
    Shutdown,
    AbortShutdown,
}

impl PowerAction {
    pub fn parse(raw: &str) -> Result<Self, PowerError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "lock" | "lock_pc" | "lock_screen" => Ok(Self::Lock),
            "sleep" | "suspend" => Ok(Self::Sleep),
            "restart" | "reboot" => Ok(Self::Restart),
            "shutdown" | "poweroff" | "power_off" => Ok(Self::Shutdown),
            "abort" | "cancel_shutdown" | "abort_shutdown" => Ok(Self::AbortShutdown),
            other => Err(PowerError::InvalidAction(other.to_string())),
        }
    }

    pub fn is_destructive(self) -> bool {
        matches!(self, Self::Sleep | Self::Restart | Self::Shutdown)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lock => "lock",
            Self::Sleep => "sleep",
            Self::Restart => "restart",
            Self::Shutdown => "shutdown",
            Self::AbortShutdown => "abort_shutdown",
        }
    }
}

/// Stateless controller for Windows lock, sleep, brightness, and gated shutdown actions.
#[derive(Debug, Default)]
pub struct PowerController;

impl PowerController {
    /// Lock the active Windows workstation immediately (non-destructive).
    pub fn lock_workstation() -> Result<(), PowerError> {
        // SAFETY: `LockWorkStation` locks the interactive Windows desktop session cleanly.
        unsafe { LockWorkStation() }.map_err(|e| PowerError::ActionFailed(e.to_string()))
    }

    /// Execute a strictly typed `PowerAction`. Callers must gate `Sleep`/`Restart`/`Shutdown`
    /// behind explicit `RiskTier::High` human approval before calling.
    pub fn execute(action: PowerAction) -> Result<String, PowerError> {
        match action {
            PowerAction::Lock => {
                Self::lock_workstation()?;
                Ok("Workstation locked.".to_string())
            }
            PowerAction::Sleep => {
                // SAFETY: Suspends system cleanly (`bHibernate = 0, bForce = 0, bDisableWake = 0`).
                let ok = unsafe { SetSuspendState(0, 0, 0) };
                if ok == 0 {
                    return Err(PowerError::ActionFailed(
                        "SetSuspendState returned 0 (sleep rejected or disabled).".to_string(),
                    ));
                }
                Ok("System entering sleep state.".to_string())
            }
            PowerAction::Restart => {
                let status = Command::new("shutdown.exe")
                    .args(["/r", "/t", "5"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .status()
                    .map_err(|e| PowerError::ActionFailed(e.to_string()))?;
                if !status.success() {
                    return Err(PowerError::ActionFailed(
                        "shutdown.exe /r exited non-zero".to_string(),
                    ));
                }
                Ok("Windows restart scheduled in 5 seconds (run abort_shutdown to cancel)."
                    .to_string())
            }
            PowerAction::Shutdown => {
                let status = Command::new("shutdown.exe")
                    .args(["/s", "/t", "5"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .status()
                    .map_err(|e| PowerError::ActionFailed(e.to_string()))?;
                if !status.success() {
                    return Err(PowerError::ActionFailed(
                        "shutdown.exe /s exited non-zero".to_string(),
                    ));
                }
                Ok("Windows shutdown scheduled in 5 seconds (run abort_shutdown to cancel)."
                    .to_string())
            }
            PowerAction::AbortShutdown => {
                let status = Command::new("shutdown.exe")
                    .args(["/a"])
                    .creation_flags(CREATE_NO_WINDOW)
                    .status()
                    .map_err(|e| PowerError::ActionFailed(e.to_string()))?;
                if !status.success() {
                    return Err(PowerError::ActionFailed(
                        "No pending shutdown/restart to cancel.".to_string(),
                    ));
                }
                Ok("Pending shutdown/restart cancelled.".to_string())
            }
        }
    }

    /// Read current internal display brightness percentage (0..=100) via WMI if supported.
    pub fn get_brightness_percent() -> Option<u8> {
        let out = Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                "(Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightness -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty CurrentBrightness)",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse::<u8>()
            .ok()
            .map(|b| b.min(100))
    }

    /// Set internal laptop/display brightness (`0..=100`) via WMI `WmiMonitorBrightnessMethods`.
    pub fn set_brightness_percent(percent: i32) -> Result<u8, PowerError> {
        if !(0..=100).contains(&percent) {
            return Err(PowerError::InvalidBrightness(percent));
        }
        let target = percent as u8;
        let cmd = format!(
            "$m = Get-CimInstance -Namespace root/WMI -ClassName WmiMonitorBrightnessMethods -ErrorAction Stop | Select-Object -First 1; $null = Invoke-CimMethod -InputObject $m -MethodName WmiSetBrightness -Arguments @{{Timeout=1; Brightness={target}}}"
        );
        let out = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &cmd])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| PowerError::BrightnessUnavailable(e.to_string()))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(PowerError::BrightnessUnavailable(if err.is_empty() {
                "Monitor WMI brightness method unavailable.".to_string()
            } else {
                err
            }));
        }
        Ok(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_power_actions_and_rejects_invalid_brightness() {
        assert_eq!(PowerAction::parse("lock").ok(), Some(PowerAction::Lock));
        assert!(!PowerAction::Lock.is_destructive());
        assert!(PowerAction::Shutdown.is_destructive());
        assert!(matches!(
            PowerAction::parse("wipe_disk"),
            Err(PowerError::InvalidAction(_))
        ));
        assert!(matches!(
            PowerController::set_brightness_percent(150),
            Err(PowerError::InvalidBrightness(150))
        ));
    }
}
