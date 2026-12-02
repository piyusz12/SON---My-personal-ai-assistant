pub mod audio;
pub mod manager;
pub mod stt;
pub mod tts;
pub mod vad;

pub use audio::{
    encode_wav_pcm16_mono, invalidate_audio_device_cache, list_audio_devices,
    play_pcm_i16_interruptible, play_pcm_i16_interruptible_on_device, record_utterance_pcm_i16,
    record_utterance_pcm_i16_on_device, recover_audio_devices, AudioDeviceSummary, AudioError,
    AudioRecoveryReport,
};
pub use manager::{VoiceConfig, VoiceManager, VoiceState, VoiceTurnResult};
pub use stt::{
    MissingModelDetails, OfflineSttEngine, SttCapabilityReport, SttError, SttResult, SttSegment,
};
pub use tts::{LocalTtsEngine, SynthesizedAudio, TtsBackendUsed, TtsError};
pub use vad::{segment_speech_pcm_i16, EnergyVad, SpeechSegment, VadDecision};
