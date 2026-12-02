#![allow(clippy::expect_used, clippy::unwrap_used)]

use serde_json::json;
use son_config::{RuntimeMode, SonConfig};
use son_core::{HostAgent, IpcMessageEnvelope, SonOrchestrator};
use son_ipc::ProtocolDispatcher;
use son_models::ModelTaskKind;
use son_runtime::{EventBus, ResourcePressureState, ResourceTelemetrySample};
use son_windows::UiaClient;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn v4_4_governor_ipc_idle_loop_and_resource_bounds() {
    let dir = TempDir::new().expect("temp dir");
    let mut cfg = SonConfig::load_from_root(dir.path()).expect("load config");
    cfg.paths = son_config::PathsConfig::from_root(dir.path());
    cfg.paths.ensure_directories().expect("dirs");
    cfg.models.ollama_host = "http://127.0.0.1:9".to_string();

    let events = Arc::new(EventBus::new(64));
    let orch = SonOrchestrator::bootstrap(Arc::new(cfg), events).expect("bootstrap");
    let dispatcher = ProtocolDispatcher::new(Arc::new(HostAgent::new(Arc::clone(&orch))));

    // 1. IPC runtime.get_status & runtime.set_mode across all modes
    let set_perf: IpcMessageEnvelope = serde_json::from_value(json!({
        "action": "runtime.set_mode",
        "request_id": "v44_1",
        "payload": { "mode": "performance" }
    }))
    .unwrap();
    let resp_perf = dispatcher.dispatch_envelope(set_perf).await;
    assert_eq!(
        resp_perf.payload["limits"]["configured_mode"],
        "performance"
    );

    let set_saver: IpcMessageEnvelope = serde_json::from_value(json!({
        "action": "runtime.set_mode",
        "request_id": "v44_2",
        "payload": { "mode": "battery_saver" }
    }))
    .unwrap();
    let resp_saver = dispatcher.dispatch_envelope(set_saver).await;
    assert_eq!(
        resp_saver.payload["limits"]["effective_mode"],
        "battery_saver"
    );
    assert_eq!(
        resp_saver.payload["limits"]["defer_nonessential_indexing"],
        true
    );

    let bad_mode: IpcMessageEnvelope = serde_json::from_value(json!({
        "action": "runtime.set_mode",
        "request_id": "v44_3",
        "payload": { "mode": "invalid_xyz" }
    }))
    .unwrap();
    assert!(dispatcher.dispatch_envelope(bad_mode).await.error.is_some());

    // 2. Auto mode reacts deterministically to battery & resource pressure
    orch.governor.set_mode(RuntimeMode::Auto);
    let crit = orch.governor.update_telemetry(ResourceTelemetrySample {
        cpu_percent: 96.0,
        ram_used_bytes: 15 * 1024 * 1024 * 1024,
        ram_total_bytes: 16 * 1024 * 1024 * 1024,
        vram_used_mb: 7900,
        vram_total_mb: 8188,
        on_ac_power: true,
        ..Default::default()
    });
    assert_eq!(crit.pressure_state, ResourcePressureState::Critical);
    assert!(!crit.allow_new_expensive_model_loads);
    assert_eq!(
        orch.model_manager
            .select_context_window(ModelTaskKind::Conversation, 4096, &crit),
        2048
    );

    // 3. Idle background loop sleeps adaptively instead of polling every 500ms
    let cancel = CancellationToken::new();
    let bg = tokio::spawn(Arc::clone(&orch.automation).run_background_loop(cancel.clone()));
    tokio::time::sleep(Duration::from_millis(1600)).await;
    cancel.cancel();
    let _ = bg.await;
    assert!(
        orch.automation.background_tick_count() <= 1,
        "expected <= 1 idle tick in 1.6s, got {}",
        orch.automation.background_tick_count()
    );

    // 4. Browser idle screenshot retention pruning
    for i in 0..12 {
        let p = orch
            .config
            .paths
            .screenshots_dir
            .join(format!("shot_{i:02}.png"));
        std::fs::write(&p, b"PNG_DUMMY").unwrap();
    }
    let pruned = orch.browser.prune_idle_screenshots(4);
    assert_eq!(pruned, 8);

    // 5. Vision OCR cache prevents repeated native WinRT OCR on identical bytes
    let (w, h): (u32, u32) = (64, 32);
    let pixel_bytes = w * h * 3;
    let file_size = 54 + pixel_bytes;
    let mut bmp = Vec::with_capacity(file_size as usize);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&file_size.to_le_bytes());
    bmp.extend_from_slice(&[0u8; 4]);
    bmp.extend_from_slice(&54u32.to_le_bytes());
    bmp.extend_from_slice(&40u32.to_le_bytes());
    bmp.extend_from_slice(&(w as i32).to_le_bytes());
    bmp.extend_from_slice(&(h as i32).to_le_bytes());
    bmp.extend_from_slice(&1u16.to_le_bytes());
    bmp.extend_from_slice(&24u16.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&pixel_bytes.to_le_bytes());
    bmp.extend_from_slice(&[0u8; 16]);
    bmp.resize(file_size as usize, 255);
    let _ = orch.vision.ocr_bytes(&bmp).unwrap();
    let _ = orch.vision.ocr_bytes(&bmp).unwrap();
    let (hits, misses, entries) = orch.vision.ocr_cache_stats();
    assert_eq!(misses, 1);
    assert_eq!(hits, 1);
    assert_eq!(entries, 1);

    // 6. WAL checkpoints + clean UIA STA instance drop
    assert!(orch.memory.structured.checkpoint_wal().is_ok());
    assert!(orch.memory.vectors.checkpoint_wal().is_ok());
    let uia_local = UiaClient::new();
    let _ = uia_local.inspect_window("NonExistentV44Window", 2);
    drop(uia_local);
}
