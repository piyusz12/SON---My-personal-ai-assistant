//! Win32 CoreAudio master speaker volume controller via COM.
//!
//! Bridges SON to `IMMDeviceEnumerator` and `IAudioEndpointVolume` on the
//! default multimedia render endpoint (`eRender` / `eMultimedia`), managing
//! per-call MTA COM initialization cleanly.

use thiserror::Error;
use windows::core::GUID;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};

/// Errors returned by CoreAudio COM initialization or volume bounds checks.
#[derive(Debug, Error)]
pub enum AudioControlError {
    #[error("CoreAudio COM error: {0}")]
    Com(String),

    #[error("Volume percent must be 0..=100, got {0}")]
    InvalidLevel(i32),
}

/// Native Win32 CoreAudio master speaker volume controller (`IMMDeviceEnumerator` + `IAudioEndpointVolume`).
#[derive(Debug, Clone)]
pub struct AudioVolumeController;

impl AudioVolumeController {
    /// Query the default multimedia output endpoint's master volume as `0..=100`.
    pub fn get_volume_percent() -> Result<u8, AudioControlError> {
        unsafe {
            // Only pair with `CoUninitialize` if `CoInitializeEx` succeeded on this thread;
            // `RPC_E_CHANGED_MODE` (already initialized as STA) must not be uninitialized by us.
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let must_uninit = hr.is_ok();
            let res = (|| {
                let enumerator: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                        .map_err(|e| AudioControlError::Com(e.to_string()))?;
                let device = enumerator
                    .GetDefaultAudioEndpoint(eRender, eMultimedia)
                    .map_err(|e| AudioControlError::Com(e.to_string()))?;
                let endpoint: IAudioEndpointVolume = device
                    .Activate(CLSCTX_ALL, None)
                    .map_err(|e| AudioControlError::Com(e.to_string()))?;
                let scalar = endpoint
                    .GetMasterVolumeLevelScalar()
                    .map_err(|e| AudioControlError::Com(e.to_string()))?;
                Ok((scalar * 100.0).round().clamp(0.0, 100.0) as u8)
            })();
            if must_uninit {
                CoUninitialize();
            }
            res
        }
    }

    /// Set the default multimedia output endpoint's master volume (`0..=100`).
    pub fn set_volume_percent(percent: i32) -> Result<u8, AudioControlError> {
        if !(0..=100).contains(&percent) {
            return Err(AudioControlError::InvalidLevel(percent));
        }
        let scalar = (percent as f32) / 100.0;
        unsafe {
            // Balance COM apartment initialization only when this call opened MTA.
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let must_uninit = hr.is_ok();
            let res = (|| {
                let enumerator: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                        .map_err(|e| AudioControlError::Com(e.to_string()))?;
                let device = enumerator
                    .GetDefaultAudioEndpoint(eRender, eMultimedia)
                    .map_err(|e| AudioControlError::Com(e.to_string()))?;
                let endpoint: IAudioEndpointVolume = device
                    .Activate(CLSCTX_ALL, None)
                    .map_err(|e| AudioControlError::Com(e.to_string()))?;
                // Pass a zeroed event-context GUID so volume changes appear as standard system updates.
                endpoint
                    .SetMasterVolumeLevelScalar(scalar, &GUID::zeroed())
                    .map_err(|e| AudioControlError::Com(e.to_string()))?;
                Ok(percent as u8)
            })();
            if must_uninit {
                CoUninitialize();
            }
            res
        }
    }

    fn with_render_endpoint<T, F>(f: F) -> Result<T, AudioControlError>
    where
        F: FnOnce(&IAudioEndpointVolume) -> Result<T, AudioControlError>,
    {
        // SAFETY: Initializes CoreAudio COM apartment on this thread cleanly and balances CoUninitialize.
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let must_uninit = hr.is_ok();
            let res = (|| {
                let enumerator: IMMDeviceEnumerator =
                    CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                        .map_err(|e| AudioControlError::Com(e.to_string()))?;
                let device = enumerator
                    .GetDefaultAudioEndpoint(eRender, eMultimedia)
                    .map_err(|e| AudioControlError::Com(e.to_string()))?;
                let endpoint: IAudioEndpointVolume = device
                    .Activate(CLSCTX_ALL, None)
                    .map_err(|e| AudioControlError::Com(e.to_string()))?;
                f(&endpoint)
            })();
            if must_uninit {
                CoUninitialize();
            }
            res
        }
    }

    /// Read current master mute state (`true` = muted).
    pub fn get_mute() -> Result<bool, AudioControlError> {
        Self::with_render_endpoint(|ep| {
            // SAFETY: Valid COM interface pointer on active default render endpoint.
            let muted = unsafe { ep.GetMute() }.map_err(|e| AudioControlError::Com(e.to_string()))?;
            Ok(muted.as_bool())
        })
    }

    /// Set master output mute state (`true` = mute, `false` = unmute).
    pub fn set_mute(muted: bool) -> Result<bool, AudioControlError> {
        Self::with_render_endpoint(|ep| {
            // SAFETY: Valid COM interface pointer and event context GUID.
            unsafe { ep.SetMute(muted, &GUID::zeroed()) }
                .map_err(|e| AudioControlError::Com(e.to_string()))?;
            Ok(muted)
        })
    }

    /// Adjust master speaker volume relatively by `delta` (`-100..=100`), clamping to `0..=100`.
    pub fn adjust_volume_percent(delta: i32) -> Result<u8, AudioControlError> {
        let current = i32::from(Self::get_volume_percent()?);
        let next = (current + delta).clamp(0, 100);
        if delta > 0 {
            let _ = Self::set_mute(false);
        }
        Self::set_volume_percent(next)
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn validates_volume_bounds_and_queries_endpoint() {
        assert!(AudioVolumeController::set_volume_percent(150).is_err());
        assert!(AudioVolumeController::set_volume_percent(-5).is_err());
        // Querying host volume should either succeed (0..=100) or fail gracefully in headless mode without panic
        if let Ok(v) = AudioVolumeController::get_volume_percent() {
            assert!(v <= 100);
        }
    }
}
