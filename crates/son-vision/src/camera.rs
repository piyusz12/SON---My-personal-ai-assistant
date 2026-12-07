//! Hardware webcam discovery and privacy-gated single-frame DirectShow capture.
//!
//! Bridges SON to Windows Plug-and-Play camera enumeration via PowerShell CIM
//! (`Win32_PnPEntity`) and one-shot frame capture via `ffmpeg` (`dshow`).
//! Enforces `WebcamPrivacyController` fail-closed locks so no background stream
//! remains open between explicit on-demand captures.

use crate::privacy::{PrivacyMode, WebcamPrivacyController};
use serde::{Deserialize, Serialize};
use std::process::Command;
use std::sync::Arc;
use thiserror::Error;

/// Errors returned by camera discovery or privacy-gated single-frame capture.
#[derive(Debug, Error)]
pub enum CameraError {
    #[error("Camera privacy lock active: enable camera explicitly before capturing.")]
    PrivacyDisabled,

    #[error("No local camera hardware device detected.")]
    NoDeviceFound,

    #[error("Camera capture failed: {0}")]
    CaptureFailed(String),
}

/// Metadata for an installed Windows camera device reported by `Win32_PnPEntity`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraDeviceInfo {
    pub index: usize,
    pub name: String,
    pub status: String,
}

/// Single JPEG frame captured on demand along with the post-capture privacy state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraCaptureFrame {
    pub device_name: String,
    pub jpeg_bytes: Vec<u8>,
    pub privacy_mode: PrivacyMode,
}

/// Hardware camera discovery & strict privacy-gated one-shot DirectShow capture controller.
/// Never leaves a background camera stream open idle; releases hardware device handle immediately after capture.
#[derive(Debug, Clone)]
pub struct CameraManager {
    pub privacy: Arc<WebcamPrivacyController>,
}

impl Default for CameraManager {
    fn default() -> Self {
        Self::new(Arc::new(WebcamPrivacyController::default()))
    }
}

impl CameraManager {
    pub fn new(privacy: Arc<WebcamPrivacyController>) -> Self {
        Self { privacy }
    }

    /// Enumerate installed local camera hardware cleanly without keeping any device handle open.
    pub fn list_cameras() -> Vec<CameraDeviceInfo> {
        let out = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Get-CimInstance Win32_PnPEntity -Filter \"PNPClass='Camera' OR PNPClass='Image'\" | Select-Object Name, Status | ConvertTo-Json -Compress",
            ])
            .output();

        let Ok(o) = out else {
            return Vec::new();
        };
        if !o.status.success() {
            return Vec::new();
        }
        let raw = String::from_utf8_lossy(&o.stdout);
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let parsed: serde_json::Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => return Vec::new(),
        };
        let mut devs = Vec::new();
        // PowerShell `ConvertTo-Json` emits a bare JSON object when only one camera is
        // present and an array when multiple exist; normalize both shapes into a Vec.
        let arr = match parsed {
            serde_json::Value::Array(items) => items,
            single @ serde_json::Value::Object(_) => vec![single],
            _ => return Vec::new(),
        };
        for (idx, item) in arr.into_iter().enumerate() {
            let name = item
                .get("Name")
                .and_then(|v| v.as_str())
                .unwrap_or("Camera")
                .to_string();
            let status = item
                .get("Status")
                .and_then(|v| v.as_str())
                .unwrap_or("OK")
                .to_string();
            devs.push(CameraDeviceInfo {
                index: idx,
                name,
                status,
            });
        }
        devs
    }

    /// Explicitly open the camera privacy gate for an upcoming on-demand capture.
    pub fn enable_camera(&self) {
        self.privacy.enable_on_demand();
    }

    /// Immediately lock the camera privacy gate back to `PrivacyMode::Disabled`.
    pub fn disable_camera(&self) {
        self.privacy.disable();
    }

    /// Capture one frame only when camera privacy gate is enabled, then immediately close hardware handle.
    pub fn capture_single_frame_and_release(
        &self,
        device_index: usize,
    ) -> Result<CameraCaptureFrame, CameraError> {
        // Re-evaluate idle standby timeout before allowing hardware access.
        let state = self.privacy.tick_standby_check();
        if !state.camera_enabled {
            return Err(CameraError::PrivacyDisabled);
        }

        let cams = Self::list_cameras();
        let target = cams.get(device_index).ok_or(CameraError::NoDeviceFound)?;

        // Invoke ffmpeg with `-frames:v 1` to grab a single MJPEG frame over DirectShow
        // and write it straight to stdout so no temporary image touches disk.
        let input_arg = format!("video={}", target.name);
        let out = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "dshow",
                "-i",
                &input_arg,
                "-frames:v",
                "1",
                "-f",
                "image2pipe",
                "-vcodec",
                "mjpeg",
                "pipe:1",
            ])
            .output()
            .map_err(|e| CameraError::CaptureFailed(format!("ffmpeg dshow unavailable: {e}")))?;

        // Always transition immediately back to standby/off semantics unless re-enabled intentionally.
        self.privacy.disable();

        if !out.status.success() || out.stdout.is_empty() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(CameraError::CaptureFailed(
                err.lines().last().unwrap_or("empty frame").to_string(),
            ));
        }

        Ok(CameraCaptureFrame {
            device_name: target.name.clone(),
            jpeg_bytes: out.stdout,
            privacy_mode: PrivacyMode::Disabled,
        })
    }
}
