#![allow(clippy::expect_used, clippy::unwrap_used)]

use serde_json::json;
use son_config::SonConfig;
use son_core::{HostAgent, InterfaceRequest, IpcMessageEnvelope, SonOrchestrator};
use son_ipc::ProtocolDispatcher;
use son_runtime::RuntimeSupervisor;
use son_windows::{SystemMonitor, UiaClient};
use std::sync::Arc;
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessesToUpdate, System};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

fn sample_process_rss_mb() -> f64 {
    let Ok(mut sys) = System::new() else {
        return 0.0;
    };
    let pid = Pid::from_u32(std::process::id());
    sys.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    sys.process(pid)
        .map_or(0.0, |p| p.memory() as f64 / (1024.0 * 1024.0))
}

fn wal_bytes(mem_dir: &std::path::Path) -> u64 {
    std::fs::metadata(mem_dir.join("son_structured.db-wal")).map_or(0, |m| m.len())
        + std::fs::metadata(mem_dir.join("son_vectors.db-wal")).map_or(0, |m| m.len())
        + std::fs::metadata(mem_dir.join("son_workflows.db-wal")).map_or(0, |m| m.len())
        + std::fs::metadata(mem_dir.join("son_automations.db-wal")).map_or(0, |m| m.len())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let mut mixed_secs: u64 = 30;
    let mut idle_secs: u64 = 20;
    for i in 1..args.len() {
        if args[i] == "--mixed-seconds" && i + 1 < args.len() {
            mixed_secs = args[i + 1].parse().unwrap_or(30);
        } else if args[i] == "--idle-seconds" && i + 1 < args.len() {
            idle_secs = args[i + 1].parse().unwrap_or(20);
        }
    }

    let dir = TempDir::new()?;
    let mut cfg = SonConfig::load_from_root(dir.path())?;
    cfg.paths = son_config::PathsConfig::from_root(dir.path());
    cfg.paths.ensure_directories()?;
    cfg.models.ollama_host = "http://127.0.0.1:9".to_string();

    let sup = RuntimeSupervisor::new(cfg.clone())?;
    let orch = SonOrchestrator::bootstrap_with_runtime(
        Arc::clone(&sup.config),
        Arc::clone(&sup.event_bus),
        Arc::clone(&sup.health),
        Arc::clone(&sup.diagnostics),
        Arc::clone(&sup.circuit_breakers),
        Arc::clone(&sup.registry),
    )?;
    let host_agent = Arc::new(HostAgent::new(Arc::clone(&orch)));
    let dispatcher = ProtocolDispatcher::new(Arc::clone(&host_agent));

    let bg_cancel = CancellationToken::new();
    let autom = Arc::clone(&orch.automation);
    let bg_handle = tokio::spawn(autom.run_background_loop(bg_cancel.clone()));

    let rss_start = sample_process_rss_mb();
    let wal_start = wal_bytes(&cfg.paths.memory_dir);
    println!(
        "SON V4.5 Stability Soak Starting | mixed={mixed_secs}s idle={idle_secs}s | rss_start={rss_start:.2}MB wal_start={wal_start}B"
    );

    let t_mixed = Instant::now();
    let mut ops: u64 = 0;
    let mut last_log = Instant::now();
    let sample_vec = vec![0.1f32; 128];

    while t_mixed.elapsed() < Duration::from_secs(mixed_secs) {
        let req = InterfaceRequest::new("usr_primary", "desktop", "system status")?;
        let _ = host_agent.handle_request(req).await;
        orch.memory.remember_fact_with_embedding(
            &format!("soak fact {ops}"),
            "soak",
            &sample_vec,
        )?;
        let _ = orch.memory.vectors.query("facts", &sample_vec, 5)?;
        let _ = UiaClient::shared().inspect_window("NonExistentSoakWindow", 2);

        let health_env: IpcMessageEnvelope = serde_json::from_value(json!({
            "action": "system.health",
            "request_id": format!("soak_{ops}"),
            "payload": {}
        }))?;
        let _ = dispatcher.dispatch_envelope(health_env).await;
        ops += 1;

        if last_log.elapsed() >= Duration::from_secs(10) {
            let sys = SystemMonitor::snapshot();
            let gpu = orch.gpu.snapshot();
            println!(
                "[mixed +{:.0}s] ops={ops} rss={:.2}MB wal={}B events={} cpu={:.1}% vram={}MB",
                t_mixed.elapsed().as_secs_f64(),
                sample_process_rss_mb(),
                wal_bytes(&cfg.paths.memory_dir),
                orch.events.recent_events(1000).len(),
                sys.cpu_percent,
                gpu.vram_used_mb
            );
            last_log = Instant::now();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let rss_after_mixed = sample_process_rss_mb();
    let wal_after_mixed = wal_bytes(&cfg.paths.memory_dir);
    let ticks_before_idle = orch.automation.background_tick_count();
    let t_idle = Instant::now();

    while t_idle.elapsed() < Duration::from_secs(idle_secs) {
        let _ = orch.run_idle_maintenance_once();
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
    let idle_ticks = orch
        .automation
        .background_tick_count()
        .saturating_sub(ticks_before_idle);
    let rss_end = sample_process_rss_mb();
    let wal_end = wal_bytes(&cfg.paths.memory_dir);

    bg_cancel.cancel();
    let _ = bg_handle.await;
    orch.graceful_shutdown_cleanup();
    sup.shutdown(Duration::from_secs(2)).await?;

    println!(
        "SON V4.5 Soak Summary | ops={ops} | idle_ticks={idle_ticks} | rss_start={rss_start:.2}MB -> after_mixed={rss_after_mixed:.2}MB -> end={rss_end:.2}MB | wal_start={wal_start}B -> after_mixed={wal_after_mixed}B -> end={wal_end}B | browsers={}",
        orch.browser.active_session_count()
    );
    Ok(())
}
