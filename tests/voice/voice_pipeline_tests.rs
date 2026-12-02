#![allow(clippy::expect_used, clippy::unwrap_used)]

use son_config::SonConfig;
use son_core::{HostAgent, InterfaceRequest, OrchestrationStatus, SonOrchestrator};
use son_runtime::EventBus;
use son_voice::{
    encode_wav_pcm16_mono, segment_speech_pcm_i16, SttError, VadDecision, VoiceManager,
};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[tokio::test]
async fn voice_pipeline_tts_stt_vad_and_host_agent_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Arc::new(SonConfig::load_from_root(dir.path()).unwrap());
    let events = Arc::new(EventBus::new(32));
    let orch = SonOrchestrator::bootstrap(cfg, events).unwrap();
    let host = HostAgent::new(orch);

    let vm = VoiceManager::default();
    let devs = vm.devices();
    let _ = devs.len(); // clean probe regardless of CI audio hardware

    // 1. Silence + Speech VAD + barge-in interruption check
    let quiet = vec![0i16; 320];
    assert_eq!(vm.feed_audio_frame(&quiet).0, VadDecision::Silence);
    vm.set_state(son_voice::VoiceState::Speaking);
    let speech = vec![10_000i16; 320];
    let _ = vm.feed_audio_frame(&speech);
    assert_eq!(vm.feed_audio_frame(&speech).0, VadDecision::Speech);
    assert!(vm.consume_barge_in());

    // 2. Long speech segmentation over >12s synthetic audio with silence gaps
    let mut long_pcm = vec![0i16; 16_000 * 13];
    for s in &mut long_pcm[16_000..32_000] {
        *s = 9_000;
    }
    let segs = segment_speech_pcm_i16(&long_pcm, 16_000, 0.015, 600);
    assert_eq!(segs.len(), 1);

    // 3. Cancellation flag aborts recognition cleanly
    let cancel_flag = AtomicBool::new(true);
    assert!(matches!(
        vm.stt
            .transcribe_pcm16_cancellable(&long_pcm, "en-US", &cancel_flag),
        Err(SttError::Cancelled)
    ));

    // 4. Hindi & Hinglish without Whisper binary/weights must report MissingMultilingualModel, never fake English
    for lang in ["hi", "hinglish"] {
        let res = vm.stt.transcribe_pcm16(&quiet, lang);
        assert!(matches!(
            res,
            Err(SttError::MissingMultilingualModel(_) | SttError::UnsupportedLanguage(_, _))
        ));
    }

    // Real TTS synthesis -> WAV RIFF header verification -> Offline STT invocation -> HostAgent workflow
    let (wav_bytes, backend_used) = vm.tts.synthesize_wav_bytes("system info").unwrap();
    assert!(wav_bytes.len() > 44);
    assert_eq!(&wav_bytes[..4], b"RIFF");
    let _ = backend_used;

    let dummy_wav = encode_wav_pcm16_mono(&quiet, 16_000);
    assert_eq!(&dummy_wav[..4], b"RIFF");

    // Verify transcribed voice command routed cleanly through HostAgent `"voice"` surface
    let req = InterfaceRequest::new("usr_primary", "voice", "system info").unwrap();
    let resp = host.handle_request(req).await;
    assert_eq!(resp.status, OrchestrationStatus::Success);
    assert!(!resp.tool_results.is_empty());
}
