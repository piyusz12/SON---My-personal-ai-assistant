//! Multi-monitor DPI-aware coordinate validation and normalized-to-physical translation.
//!
//! Bridges normalized `[0.0, 1.0]` coordinates emitted by vision grounding models
//! to physical Win32 virtual-desktop or primary-monitor pixel coordinates queried
//! from `son_windows::SystemMonitor`.

use serde::{Deserialize, Serialize};
use son_windows::{DisplayMetrics, SystemMonitor};
use thiserror::Error;

/// Coordinate validation or normalization error.
#[derive(Debug, Error)]
pub enum CoordinateError {
    #[error("Coordinates ({x}, {y}) lie outside virtual desktop bounds")]
    OutOfBounds { x: i32, y: i32 },
}

/// Physical Win32 screen pixel coordinates (may be negative on secondary monitors).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScreenPoint {
    pub x: i32,
    pub y: i32,
}

/// Multi-monitor DPI-aware coordinate validator & normalized-pixel translator.
#[derive(Debug, Clone)]
pub struct CoordinateMapper;

impl CoordinateMapper {
    /// Fetch current Win32 primary and virtual-desktop display metrics.
    pub fn metrics() -> DisplayMetrics {
        SystemMonitor::display_metrics()
    }

    /// Verify that physical `(x, y)` lies inside the multi-monitor Win32 virtual desktop.
    pub fn validate_physical(x: i32, y: i32) -> Result<ScreenPoint, CoordinateError> {
        let m = Self::metrics();
        // Virtual desktop origin `(virtual_left, virtual_top)` can be negative when
        // secondary displays are arranged to the left of or above the primary monitor.
        let right = m.virtual_left + m.virtual_width;
        let bottom = m.virtual_top + m.virtual_height;
        if x < m.virtual_left || x >= right || y < m.virtual_top || y >= bottom {
            return Err(CoordinateError::OutOfBounds { x, y });
        }
        Ok(ScreenPoint { x, y })
    }

    /// Translate normalized `[0.0, 1.0]` UI grounding coordinates into physical Win32 screen pixels.
    pub fn normalized_to_physical(nx: f64, ny: f64) -> Result<ScreenPoint, CoordinateError> {
        if !(0.0..=1.0).contains(&nx) || !(0.0..=1.0).contains(&ny) {
            return Err(CoordinateError::OutOfBounds {
                x: (nx * 1000.0) as i32,
                y: (ny * 1000.0) as i32,
            });
        }
        let m = Self::metrics();
        let x = m.virtual_left + (nx * f64::from(m.virtual_width)).round() as i32;
        let y = m.virtual_top + (ny * f64::from(m.virtual_height)).round() as i32;
        // Clamp to `width - 1` / `height - 1` so `nx == 1.0` or `ny == 1.0` stays inside
        // the exclusive `[left, right)` / `[top, bottom)` Win32 virtual bounds.
        Self::validate_physical(
            x.clamp(m.virtual_left, m.virtual_left + m.virtual_width - 1),
            y.clamp(m.virtual_top, m.virtual_top + m.virtual_height - 1),
        )
    }

    /// Translate normalized `[0.0, 1.0]` UI coordinates from a primary-monitor screenshot into physical Win32 pixels.
    pub fn primary_normalized_to_physical(
        nx: f64,
        ny: f64,
    ) -> Result<ScreenPoint, CoordinateError> {
        if !(0.0..=1.0).contains(&nx) || !(0.0..=1.0).contains(&ny) {
            return Err(CoordinateError::OutOfBounds {
                x: (nx * 1000.0) as i32,
                y: (ny * 1000.0) as i32,
            });
        }
        let m = Self::metrics();
        let w = m.primary_width.max(1);
        let h = m.primary_height.max(1);
        let x = (nx * f64::from(w)).round() as i32;
        let y = (ny * f64::from(h)).round() as i32;
        Ok(ScreenPoint {
            x: x.clamp(0, w - 1),
            y: y.clamp(0, h - 1),
        })
    }
}
