use serde::{Deserialize, Serialize};
use son_windows::{DisplayMetrics, SystemMonitor};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoordinateError {
    #[error("Coordinates ({x}, {y}) lie outside virtual desktop bounds")]
    OutOfBounds { x: i32, y: i32 },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScreenPoint {
    pub x: i32,
    pub y: i32,
}

/// Multi-monitor DPI-aware coordinate validator & normalized-pixel translator.
#[derive(Debug, Clone)]
pub struct CoordinateMapper;

impl CoordinateMapper {
    pub fn metrics() -> DisplayMetrics {
        SystemMonitor::display_metrics()
    }

    pub fn validate_physical(x: i32, y: i32) -> Result<ScreenPoint, CoordinateError> {
        let m = Self::metrics();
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
        Self::validate_physical(
            x.clamp(m.virtual_left, m.virtual_left + m.virtual_width - 1),
            y.clamp(m.virtual_top, m.virtual_top + m.virtual_height - 1),
        )
    }
}
