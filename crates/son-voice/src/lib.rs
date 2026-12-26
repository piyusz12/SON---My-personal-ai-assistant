//! Offline voice pipeline crate for SON: WASAPI audio I/O, VAD, STT, and TTS.
//!
//! Bridges SON to Windows WASAPI capture/playback (`cpal`), low-latency RMS
//! voice activity detection, offline speech recognition (`whisper-cli.exe` /
//! Windows `System.Speech`), and neural/SAPI speech synthesis with barge-in.

pub mod audio;
pub mod live_voice;
pub mod manager;
pub mod speech_ext;
pub mod stt;
pub mod tts;
pub mod vad;

pub use audio::{
    encode_wav_pcm16_mono, invalidate_audio_device_cache, list_audio_devices,
    play_pcm_i16_interruptible, play_pcm_i16_interruptible_on_device, record_utterance_pcm_i16,
    record_utterance_pcm_i16_on_device, recover_audio_devices, AudioDeviceSummary, AudioError,
    AudioRecoveryReport,
};
pub use live_voice::{
    detect_voice_interruption, reconcile_overlapping_transcripts, slice_overlapping_chunks,
    EchoSuppressionGuard, LiveUtteranceTracker, LiveUtteranceUpdate, UtteranceStage,
    VoiceInterruptionCommand,
};
pub use manager::{VoiceConfig, VoiceManager, VoiceSpeakOutcome, VoiceState, VoiceTurnResult};
pub use speech_ext::{
    contains_devanagari, devanagari_to_hinglish, has_native_winrt_voice, list_winrt_voices,
    prepare_speech_text, WinRtVoiceInfo,
};
pub use stt::{
    MissingModelDetails, OfflineSttEngine, SttCapabilityReport, SttError, SttResult, SttSegment,
};
pub use tts::{LocalTtsEngine, SynthesizedAudio, TtsBackendUsed, TtsError};
pub use vad::{segment_speech_pcm_i16, EnergyVad, SpeechSegment, VadDecision};
