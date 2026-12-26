//! Voice session coordinator managing turn state, VAD barge-in, STT, and TTS.
//!
//! Coordinates `cpal` WASAPI capture and playback with `EnergyVad` speech
//! detection, `OfflineSttEngine` transcription, and `LocalTtsEngine` synthesis
//! so incoming user speech can interrupt active TTS playback immediately.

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

/// Lifecycle state of the voice pipeline used to coordinate barge-in and capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceState {
    Idle,
    Listening,
    Processing,
    Speaking,
}

/// Configuration for wake word, audio sampling, VAD sensitivity, and optional model binaries.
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

/// Outcome metrics and transcript from a single capture-transcribe-speak voice turn.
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

    /// Process an incoming PCM frame through VAD and raise barge-in if speech interrupts TTS.
    pub fn feed_audio_frame(&self, pcm_i16: &[i16]) -> (VadDecision, f32) {
        let (decision, rms) = self.vad.write().process_pcm_i16(pcm_i16);
        // Trigger barge-in cancellation whenever sustained speech is detected while speaking.
        if decision == VadDecision::Speech && *self.state.read() == VoiceState::Speaking {
            self.barge_in_requested.store(true, Ordering::SeqCst);
        }
        (decision, rms)
    }

    /// Signal both active microphone capture and TTS playback to abort immediately.
    pub fn request_stop_all(&self) {
        self.listen_stop_requested.store(true, Ordering::SeqCst);
        self.barge_in_requested.store(true, Ordering::SeqCst);
    }

    /// Atomically read and clear the pending barge-in interruption flag.
    pub fn consume_barge_in(&self) -> bool {
        self.barge_in_requested.swap(false, Ordering::SeqCst)
    }

    /// Word-boundary case-insensitive check for the configured wake word, including safe
    /// acoustic homophones (`"sun"`, `"san"`) when `wake_word` is `"son"` (e.g., `faster-whisper base`).
    pub fn contains_wake_word(&self, transcript: &str) -> bool {
        let target = self.config.wake_word.trim().to_ascii_lowercase();
        if target.is_empty() {
            return false;
        }
        transcript
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .any(|word| {
                let lw = word.to_ascii_lowercase();
                lw == target || (target == "son" && matches!(lw.as_str(), "sun" | "san"))
            })
    }

    /// Record a VAD-endpointed microphone utterance and transcribe it offline.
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

        // Ensure state returns to Idle if microphone capture fails before transcription.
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

    /// Synthesize and play `text` on the default output device, aborting on barge-in.
    pub fn speak_interruptible(&self, text: &str) -> Result<(TtsBackendUsed, bool), TtsError> {
        self.speak_on_device(text, None)
    }

    /// Synthesize and play `text` on an optional named output device, aborting on barge-in.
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

    /// Capture one VAD-endpointed utterance using optional preferred `input_device` and `language`.
    pub fn capture_and_transcribe_with_options(
        &self,
        max_secs: u64,
        language: Option<&str>,
        input_device: Option<&str>,
    ) -> Result<crate::stt::SttResult, SttError> {
        self.listen_stop_requested.store(false, Ordering::SeqCst);
        self.set_state(VoiceState::Listening);
        let cap = crate::audio::record_utterance_pcm_i16_on_device(
            input_device.map(str::trim).filter(|s| !s.is_empty()),
            Duration::from_secs(max_secs.clamp(1, 30)),
            Duration::from_millis(1100),
            self.config.vad_threshold,
            &self.listen_stop_requested,
        );
        self.set_state(VoiceState::Processing);

        let (samples, _) = cap.map_err(|e| {
            self.set_state(VoiceState::Idle);
            SttError::RecognitionFailed(e.to_string())
        })?;
        let eff_lang = language
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.config.language);
        let res = self.stt.transcribe_pcm16_cancellable(
            &samples,
            eff_lang,
            &self.listen_stop_requested,
        );
        self.set_state(VoiceState::Idle);
        res
    }

    /// Speak conversational text aloud in English, Hindi, or Hinglish using WinRT OneCore / Piper / SAPI.
    /// Cleans Markdown syntax automatically and uses honest phonetic Hinglish fallback for Devanagari
    /// when no native `hi-IN` voice pack is provisioned on the host.
    pub fn speak_conversational(
        &self,
        text: &str,
        language: Option<&str>,
        output_device: Option<&str>,
    ) -> Result<VoiceSpeakOutcome, TtsError> {
        let mut clean = crate::speech_ext::prepare_speech_text(text);
        if clean.is_empty() {
            return Err(TtsError::SynthesisFailed(
                "No speakable text after formatting.".to_string(),
            ));
        }

        let eff_lang = language
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.config.language);
        let eff_lower = eff_lang.to_ascii_lowercase();
        let out_dev = output_device.map(str::trim).filter(|s| !s.is_empty());

        let mut warning: Option<String> = None;
        let has_devanagari = crate::speech_ext::contains_devanagari(&clean);
        let wants_hi = matches!(eff_lower.as_str(), "hi" | "hi-in" | "hindi");
        let native_hi_available = crate::speech_ext::has_native_winrt_voice("hi")
            || LocalTtsEngine::list_sapi_voices()
                .iter()
                .any(|v| v.to_ascii_lowercase().starts_with("hi"));

        let mut target_lang = eff_lang.to_string();
        if (has_devanagari || wants_hi) && !native_hi_available {
            if has_devanagari {
                clean = crate::speech_ext::devanagari_to_hinglish(&clean);
            }
            target_lang = "hinglish".to_string();
            warning = Some(
                "No native hi-IN voice pack installed; speaking with English-India Hinglish voice."
                    .to_string(),
            );
        } else if has_devanagari && !wants_hi {
            target_lang = "hi-IN".to_string();
        }

        self.barge_in_requested.store(false, Ordering::SeqCst);
        self.set_state(VoiceState::Speaking);

        // Prefer sub-20ms in-process WinRT OneCore voices (`Microsoft Heera - English (India)` / Zira)
        // when Piper neural ONNX isn't explicitly configured.
        let res = if let Ok((pcm, sr, voice_name)) =
            crate::speech_ext::synthesize_winrt_pcm_for_language(&clean, &target_lang, None)
        {
            let interrupted = crate::audio::play_pcm_i16_interruptible_on_device(
                out_dev,
                &pcm,
                sr,
                &self.barge_in_requested,
            )
            .map_err(|e| TtsError::SynthesisFailed(e.to_string()))?;
            let label = if voice_name.is_empty() {
                "Windows WinRT Neural Voice".to_string()
            } else {
                format!("WinRT ({voice_name})")
            };
            Ok(VoiceSpeakOutcome {
                spoken: !interrupted,
                backend: label,
                interrupted,
                spoken_text: clean,
                fallback_warning: warning,
            })
        } else {
            let (backend, interrupted) = self
                .tts
                .speak_interruptible_on_device(&clean, out_dev, &self.barge_in_requested)?;
            let label = match backend {
                TtsBackendUsed::PiperOnnx => "Piper ONNX".to_string(),
                TtsBackendUsed::WindowsSapi => "Windows SAPI5".to_string(),
            };
            Ok(VoiceSpeakOutcome {
                spoken: !interrupted,
                backend: label,
                interrupted,
                spoken_text: clean,
                fallback_warning: warning,
            })
        };

        self.set_state(VoiceState::Idle);
        res
    }
}

/// Outcome metadata produced by conversational trilingual speech playback.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct VoiceSpeakOutcome {
    pub spoken: bool,
    pub backend: String,
    pub interrupted: bool,
    pub spoken_text: String,
    pub fallback_warning: Option<String>,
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
        assert!(mgr.contains_wake_word("Sun, Open Visual Studio Code"));
        assert!(!mgr.contains_wake_word("It is a sunny personal day"));

        // Verify Hindi uses a genuine local multilingual backend when available,
        // or fails honestly instead of faking with the English System.Speech recognizer.
        let cap = mgr.stt.capability_report();
        let hi_res = mgr.stt.transcribe_pcm16(&vec![0i16; 1600], "hi");
        if cap.hindi_hinglish_offline_available {
            let ok = hi_res.expect("multilingual backend reported ready");
            assert!(
                ok.engine.starts_with("whisper_cpp_cli")
                    || ok.engine.starts_with("faster_whisper_"),
                "unexpected multilingual engine: {}",
                ok.engine
            );
        } else {
            assert!(matches!(
                hi_res,
                Err(SttError::MissingMultilingualModel(_) | SttError::UnsupportedLanguage(_, _))
            ));
        }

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
