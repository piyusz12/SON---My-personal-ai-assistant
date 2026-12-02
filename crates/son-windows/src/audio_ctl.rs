use thiserror::Error;
use windows::core::GUID;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};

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
    pub fn get_volume_percent() -> Result<u8, AudioControlError> {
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

    pub fn set_volume_percent(percent: i32) -> Result<u8, AudioControlError> {
        if !(0..=100).contains(&percent) {
            return Err(AudioControlError::InvalidLevel(percent));
        }
        let scalar = (percent as f32) / 100.0;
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
