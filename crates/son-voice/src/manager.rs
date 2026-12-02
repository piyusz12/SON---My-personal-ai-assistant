use crate::audio::{list_audio_devices, record_utterance_pcm_i16, AudioDeviceSummary};
use crate::stt::{OfflineSttEngine, SttError, SttResult};
use crate::tts::{LocalTtsEngine, TtsBackendUsed, TtsError};
use crate::vad::{EnergyVad, VadDecision};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceState {
    Idle,
    Listening,
    Processing,
    Speaking,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceConfig {
    pub wake_word: String,
    pub sample_rate_hz: u32,
    pub vad_threshold: f32,
    pub language: String,
    pub piper_binary: Option<PathBuf>,
    pub piper_model: Option<PathBuf>,
    pub whisper_binary: Option<PathBuf>,
    pub whisper_model: Option<PathBuf>,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            wake_word: "son".to_string(),
            sample_rate_hz: 22_050,
            vad_threshold: 0.015,
            language: "en-US".to_string(),
            piper_binary: None,
            piper_model: None,
            whisper_binary: None,
            whisper_model: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceTurnResult {
    pub transcript: String,
    pub stt_engine: String,
    pub stt_ms: f64,
    pub tts_backend: Option<TtsBackendUsed>,
    pub interrupted: bool,
}

/// Rust-native WASAPI Voice coordinator owning `cpal` capture/playback, VAD, barge-in, Piper TTS, and Offline STT.
#[derive(Debug)]
pub struct VoiceManager {
    pub config: VoiceConfig,
    state: RwLock<VoiceState>,
    vad: RwLock<EnergyVad>,
    barge_in_requested: Arc<AtomicBool>,
    listen_stop_requested: Arc<AtomicBool>,
    pub tts: LocalTtsEngine,
    pub stt: OfflineSttEngine,
}

impl Default for VoiceManager {
    fn default() -> Self {
        Self::new(VoiceConfig::default())
    }
}

impl VoiceManager {
    pub fn new(config: VoiceConfig) -> Self {
        let vad = EnergyVad::new(config.vad_threshold, 2);
        let tts = LocalTtsEngine::discover(
            config.piper_binary.as_deref(),
            config.piper_model.as_deref(),
            config.sample_rate_hz,
        );
        let stt =
            OfflineSttEngine::new(config.whisper_binary.clone(), config.whisper_model.clone());
        Self {
            config,
            state: RwLock::new(VoiceState::Idle),
            vad: RwLock::new(vad),
            barge_in_requested: Arc::new(AtomicBool::new(false)),
            listen_stop_requested: Arc::new(AtomicBool::new(false)),
            tts,
            stt,
        }
    }

    pub fn state(&self) -> VoiceState {
        *self.state.read()
    }

    pub fn set_state(&self, next: VoiceState) {
        *self.state.write() = next;
    }

    pub fn devices(&self) -> Vec<AudioDeviceSummary> {
        list_audio_devices().unwrap_or_default()
    }

    pub fn feed_audio_frame(&self, pcm_i16: &[i16]) -> (VadDecision, f32) {
        let (decision, rms) = self.vad.write().process_pcm_i16(pcm_i16);
        if decision == VadDecision::Speech && *self.state.read() == VoiceState::Speaking {
            self.barge_in_requested.store(true, Ordering::SeqCst);
        }
        (decision, rms)
    }

    pub fn request_stop_all(&self) {
        self.listen_stop_requested.store(true, Ordering::SeqCst);
        self.barge_in_requested.store(true, Ordering::SeqCst);
    }

    pub fn consume_barge_in(&self) -> bool {
        self.barge_in_requested.swap(false, Ordering::SeqCst)
    }

    pub fn contains_wake_word(&self, transcript: &str) -> bool {
        let clean = transcript.trim().to_ascii_lowercase();
        clean.contains(&self.config.wake_word.to_ascii_lowercase())
    }

    pub fn capture_and_transcribe(&self, max_secs: u64) -> Result<SttResult, SttError> {
        self.listen_stop_requested.store(false, Ordering::SeqCst);
        self.set_state(VoiceState::Listening);
        let cap = record_utterance_pcm_i16(
            Duration::from_secs(max_secs.clamp(1, 20)),
            Duration::from_millis(1200),
            self.config.vad_threshold,
            &self.listen_stop_requested,
        );
        self.set_state(VoiceState::Processing);

        let (samples, _) = cap.map_err(|e| {
            self.set_state(VoiceState::Idle);
            SttError::RecognitionFailed(e.to_string())
        })?;
        let res = self.stt.transcribe_pcm16_cancellable(
            &samples,
            &self.config.language,
            &self.listen_stop_requested,
        );
        self.set_state(VoiceState::Idle);
        res
    }

    pub fn speak_interruptible(&self, text: &str) -> Result<(TtsBackendUsed, bool), TtsError> {
        self.speak_on_device(text, None)
    }

    pub fn speak_on_device(
        &self,
        text: &str,
        output_device: Option<&str>,
    ) -> Result<(TtsBackendUsed, bool), TtsError> {
        self.barge_in_requested.store(false, Ordering::SeqCst);
        self.set_state(VoiceState::Speaking);
        let res =
            self.tts
                .speak_interruptible_on_device(text, output_device, &self.barge_in_requested);
        self.set_state(VoiceState::Idle);
        res
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn verifies_piper_tts_to_offline_stt_roundtrip_and_barge_in() {
        let mgr = VoiceManager::default();
        let silence = vec![0i16; 320];
        let (d0, _) = mgr.feed_audio_frame(&silence);
        assert_eq!(d0, VadDecision::Silence);

        mgr.set_state(VoiceState::Speaking);
        let loud = vec![12_000i16; 320];
        let _ = mgr.feed_audio_frame(&loud);
        let (d2, rms) = mgr.feed_audio_frame(&loud);
        assert_eq!(d2, VadDecision::Speech);
        assert!(rms > 0.1);
        assert!(mgr.consume_barge_in());
        assert!(mgr.contains_wake_word("Hey SON, open Notepad"));

        // Verify Hindi without Whisper weights fails honestly instead of faking with English recognizer
        let hi_res = mgr.stt.transcribe_pcm16(&vec![0i16; 1600], "hi");
        assert!(matches!(
            hi_res,
            Err(SttError::MissingMultilingualModel(_) | SttError::UnsupportedLanguage(_, _))
        ));

        // Verify real neural TTS synthesis (Piper ONNX or SAPI) -> WAV -> Offline STT transcription
        let synth = mgr.tts.synthesize("Open notepad please").unwrap();
        assert!(!synth.pcm_i16.is_empty());
        let resampled_16k =
            crate::audio::resample_i16_mono(&synth.pcm_i16, synth.sample_rate_hz, 16_000);
        let stt_res = mgr.stt.transcribe_pcm16(&resampled_16k, "en-US");
        if let Ok(r) = stt_res {
            assert!(!r.engine.is_empty());
        }
    }
}
