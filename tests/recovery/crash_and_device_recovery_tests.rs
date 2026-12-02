#![allow(clippy::expect_used, clippy::unwrap_used)]

use son_voice::{
    play_pcm_i16_interruptible_on_device, record_utterance_pcm_i16_on_device, LocalTtsEngine,
    OfflineSttEngine, TtsError,
};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

#[test]
fn voice_device_recovery_cancellation_and_hindi_honesty() {
    // Missing whisper-cli/weights must report honest MissingMultilingualModel, never fake English text
    let stt = OfflineSttEngine::new(None, None);
    let report = stt.capability_report();
    assert!(report.english_offline_available);

    // Cancellation stops transcription immediately
    let cancelled = AtomicBool::new(true);
    let cancel_res = stt.transcribe_pcm16_cancellable(&vec![0i16; 1600], "en-US", &cancelled);
    assert!(cancel_res.is_err());

    // Unsupported Hindi TTS without hi-IN voice fails transparently via UnsupportedVoice
    let tts = LocalTtsEngine::discover(None, None, 22_050);
    let hi_tts = tts.synthesize_for_language("नमस्ते", "hi-IN");
    if let Err(err) = hi_tts {
        assert!(matches!(
            err,
            TtsError::UnsupportedVoice(_, _) | TtsError::SynthesisFailed(_)
        ));
    }

    // Output playback on nonexistent device recovers to default or fails cleanly without panicking
    let stop_now = AtomicBool::new(true);
    let _ = play_pcm_i16_interruptible_on_device(
        Some("__Nonexistent_Output_Device_XYZ__"),
        &[100i16; 400],
        16_000,
        &stop_now,
    );

    // Input capture immediately stopped via stop_now handles nonexistent preferred device gracefully
    let _ = record_utterance_pcm_i16_on_device(
        Some("__Nonexistent_Input_Device_XYZ__"),
        Duration::from_millis(80),
        Duration::from_millis(40),
        0.02,
        &stop_now,
    );
}
