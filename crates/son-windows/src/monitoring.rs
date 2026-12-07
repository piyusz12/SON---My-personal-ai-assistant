//! Real-time Windows hardware, power, disk, and multi-monitor display telemetry.
//!
//! Bridges SON to `sysinfo` (using a persistent shared `System` instance for
//! accurate CPU usage deltas) and Win32 `GetSystemMetrics` / `GetSystemPowerStatus`.

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;
use sysinfo::{Disks, System};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

/// Host battery presence, charge percentage, and AC power status.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BatteryInfo {
    pub present: bool,
    pub percent: Option<u8>,
    pub ac_connected: bool,
}

/// Primary and multi-monitor virtual desktop pixel dimensions from `GetSystemMetrics`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DisplayMetrics {
    pub primary_width: i32,
    pub primary_height: i32,
    pub virtual_left: i32,
    pub virtual_top: i32,
    pub virtual_width: i32,
    pub virtual_height: i32,
}

/// Mounted filesystem capacity snapshot in GiB.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DiskSnapshot {
    pub mount: String,
    pub total_gb: f64,
    pub available_gb: f64,
}

/// Aggregate host telemetry snapshot covering CPU, RAM, battery, displays, and disks.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SystemSnapshot {
    pub cpu_percent: f32,
    pub cpu_logical_cores: usize,
    pub ram_used_bytes: u64,
    pub ram_total_bytes: u64,
    pub battery: BatteryInfo,
    pub display: DisplayMetrics,
    pub disks: Vec<DiskSnapshot>,
}

static SHARED_SYSTEM: LazyLock<Mutex<Option<System>>> = LazyLock::new(|| Mutex::new(None));

/// Real-time hardware & OS telemetry monitor backed by `sysinfo` and Win32 APIs.
#[derive(Debug, Default)]
pub struct SystemMonitor;

impl SystemMonitor {
    /// Lightweight CPU + RAM metrics using a persistent `System` handle (avoids enumerating all
    /// OS processes on every telemetry poll and yields accurate inter-poll CPU deltas).
    pub fn cpu_and_memory() -> (f32, usize, u64, u64) {
        let mut guard = SHARED_SYSTEM.lock();
        if guard.is_none() {
            if let Ok(mut sys) = System::new() {
                sys.refresh_cpu_usage();
                *guard = Some(sys);
            }
        }
        match guard.as_mut() {
            Some(sys) => {
                sys.refresh_cpu_usage();
                sys.refresh_memory();
                (
                    sys.global_cpu_usage(),
                    sys.cpus().len(),
                    sys.used_memory(),
                    sys.total_memory(),
                )
            }
            None => (0.0, 0, 0, 0),
        }
    }
    /// Query primary and multi-monitor virtual desktop geometry via Win32 `GetSystemMetrics`.
    pub fn display_metrics() -> DisplayMetrics {
        // SAFETY: `GetSystemMetrics` reads read-only OS display configuration integers.
        unsafe {
            DisplayMetrics {
                primary_width: GetSystemMetrics(SM_CXSCREEN),
                primary_height: GetSystemMetrics(SM_CYSCREEN),
                virtual_left: GetSystemMetrics(SM_XVIRTUALSCREEN),
                virtual_top: GetSystemMetrics(SM_YVIRTUALSCREEN),
                virtual_width: GetSystemMetrics(SM_CXVIRTUALSCREEN),
                virtual_height: GetSystemMetrics(SM_CYVIRTUALSCREEN),
            }
        }
    }

    /// Query host battery and AC adapter state via Win32 `GetSystemPowerStatus`.
    pub fn battery_info() -> BatteryInfo {
        let mut status = SYSTEM_POWER_STATUS::default();
        // SAFETY: `status` points to a valid stack-allocated `SYSTEM_POWER_STATUS`.
        let ok = unsafe { GetSystemPowerStatus(&mut status).is_ok() };
        // `BatteryFlag == 128` indicates no system battery is installed (e.g., desktop PC).
        if !ok || status.BatteryFlag == 128 {
            return BatteryInfo {
                present: false,
                percent: None,
                ac_connected: status.ACLineStatus == 1,
            };
        }
        BatteryInfo {
            present: true,
            // Win32 reports 255 when battery charge percentage is unknown; accept only 0..=100.
            percent: (status.BatteryLifePercent <= 100).then_some(status.BatteryLifePercent),
            ac_connected: status.ACLineStatus == 1,
        }
    }

    /// Collect a combined snapshot of CPU, RAM, battery, display bounds, and mounted disks.
    pub fn snapshot() -> SystemSnapshot {
        let (cpu_percent, cpu_logical_cores, ram_used_bytes, ram_total_bytes) =
            Self::cpu_and_memory();

        let disks = match Disks::new_with_refreshed_list() {
            Ok(disks) => (&disks)
                .into_iter()
                .map(|d| DiskSnapshot {
                    mount: d.mount_point().display().to_string(),
                    total_gb: d.total_space() as f64 / (1024.0 * 1024.0 * 1024.0),
                    available_gb: d.available_space() as f64 / (1024.0 * 1024.0 * 1024.0),
                })
                .collect(),
            Err(_) => Vec::new(),
        };

        SystemSnapshot {
            cpu_percent,
            cpu_logical_cores,
            ram_used_bytes,
            ram_total_bytes,
            battery: Self::battery_info(),
            display: Self::display_metrics(),
            disks,
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn collects_windows_telemetry_and_virtual_display() {
        let snap = SystemMonitor::snapshot();
        assert!(snap.ram_total_bytes > 0);
        assert!(snap.cpu_logical_cores > 0);
        assert!(snap.display.virtual_width > 0);
        assert!(snap.display.virtual_height > 0);
    }
}
