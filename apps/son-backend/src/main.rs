//! Authoritative Native Rust Backend Binary for SON V3 (`son-backend.exe`).
//!
//! Role in SON architecture:
//! - Process entrypoint handling CLI inspection flags (`--check-config`, `--health`,
//!   `--prompt`, `--cli`) and launching the long-running background daemon.
//! - Wires together `son-config`, `son-telemetry`, `son-runtime` (`RuntimeSupervisor`),
//!   `son-core` (`SonOrchestrator` and `HostAgent`), and `son-ipc` (Named Pipe,
//!   WebSocket, and HTTP servers).
//!
//! Startup & shutdown lifecycle:
//! - Loads and validates `SonConfig`, initializes non-blocking logging, constructs
//!   `RuntimeSupervisor`, bootstraps `SonOrchestrator` + `HostAgent`, and runs initial
//!   health probes before branching into CLI mode or daemon mode.
//! - In daemon mode, recovers durable automation schedules (`recover_on_startup`)
//!   before opening IPC listeners, spawns supervised background loops (`idle-maintenance`,
//!   `health-monitor`, `automation-scheduler`, `mcp-connector`), and then opens the
//!   Named Pipe, WebSocket (`ws_port`), and HTTP (`ws_port + 1`) transports.
//! - Waits on Ctrl+C to run the bounded graceful shutdown cleanup across orchestrator
//!   subsystems and `RuntimeSupervisor`.
//!
//! Crucial invariants:
//! - `init_logging` returns a drop guard (`_log_guard`) that must stay alive for the
//!   entire duration of `main` so buffered file logs flush cleanly.
//! - IPC listeners are only registered after core config, security, storage, and
//!   orchestrator bootstrap succeed.

use anyhow::{Context, Result};
use clap::Parser;
use son_config::SonConfig;
use son_core::{HostAgent, InterfaceRequest, SonOrchestrator};
use son_ipc::{serve_http, serve_named_pipe, serve_websocket, ProtocolDispatcher};
use son_runtime::{ComponentHealthState, RuntimeSupervisor, ServiceStatus, StartupStage};
use son_telemetry::{init_logging, OperationErrorClass};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Command-line arguments and environment overrides (`SON_ROOT_DIR`) for `son-backend`.
#[derive(Debug, Parser)]
#[command(
    name = "son-backend",
    version,
    about = "SON V3 Native Rust AI Assistant Runtime"
)]
struct Cli {
    /// Override SON workspace root directory (defaults to C:\\AI\\SON or current directory).
    #[arg(long, env = "SON_ROOT_DIR")]
    root_dir: Option<PathBuf>,

    /// Validate configuration, probe subsystems, output JSON health snapshot, and exit 0.
    #[arg(long)]
    health: bool,

    /// Validate configuration files and exit without starting background services.
    #[arg(long)]
    check_config: bool,

    /// Run an interactive local terminal session routed directly through HostAgent.
    #[arg(long)]
    cli: bool,

    /// Execute a single prompt in headless CLI mode and exit.
    #[arg(long)]
    prompt: Option<String>,

    /// Emit JSON-formatted console logs.
    #[arg(long)]
    json_logs: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    // Ensure Win32 window bounds, capture, SendInput, and WPF overlays share physical pixel coordinates.
    let _ = son_windows::enable_per_monitor_dpi_awareness();
    let cli = Cli::parse();

    let cfg = match &cli.root_dir {
        Some(dir) => SonConfig::load_from_root(dir),
        None => SonConfig::load(),
    }
    .context("Failed to load and validate SON configuration")?;

    if cli.check_config {
        let summary = serde_json::json!({
            "status": "valid",
            "root_dir": cfg.paths.root_dir,
            "main_model": cfg.models.main_model,
            "ollama_host": cfg.models.ollama_host,
            "ipc_pipe": cfg.runtime.ipc_pipe_name,
            "backend_engine": cfg.runtime.backend_engine,
        });
        println!("{}", serde_json::to_string_pretty(&summary)?);
        return Ok(());
    }

    // Initialize non-blocking rolling file + console logging; keep `_log_guard` alive until exit.
    let _log_guard = init_logging(&cfg.paths.logs_dir, cli.json_logs)
        .context("Failed to initialize SON diagnostic logging")?;

    // Build shared runtime supervisor (EventBus, HealthMonitor, Diagnostics, CircuitBreakers, Registry)
    // and inject those singletons into SonOrchestrator so background tasks and core share one state.
    let mut supervisor =
        RuntimeSupervisor::new(cfg.clone()).context("Failed to initialize runtime supervisor")?;
    let cfg_arc = Arc::new(cfg);

    let orchestrator = SonOrchestrator::bootstrap_with_runtime(
        Arc::clone(&cfg_arc),
        Arc::clone(&supervisor.event_bus),
        Arc::clone(&supervisor.health),
        Arc::clone(&supervisor.diagnostics),
        Arc::clone(&supervisor.circuit_breakers),
        Arc::clone(&supervisor.registry),
    )
    .map_err(|e| anyhow::anyhow!(e))?;
    let host_agent = Arc::new(HostAgent::new(Arc::clone(&orchestrator)));

    supervisor
        .health
        .set_status("runtime", ServiceStatus::Online, 0.0, "orchestrator ready");
    // Prime component readiness upfront so `--health` or early IPC callers see live probe data.
    let _ = orchestrator.refresh_all_health_probes().await;

    // Headless diagnostic mode: emit unified 19-component health snapshot JSON and exit.
    if cli.health {
        let snap = supervisor.health.snapshot();
        println!("{}", serde_json::to_string_pretty(&snap)?);
        supervisor.shutdown(Duration::from_secs(2)).await?;
        return Ok(());
    }

    // Single-shot headless prompt mode: route one CLI request through HostAgent and shut down.
    if let Some(single_prompt) = cli.prompt {
        let req = InterfaceRequest::new("usr_primary", "cli", single_prompt)?;
        let resp = host_agent.handle_request(req).await;
        println!("{}", resp.response_text);
        supervisor.shutdown(Duration::from_secs(2)).await?;
        return Ok(());
    }

    // Interactive local REPL mode: bypasses IPC servers and calls HostAgent directly over stdin/stdout.
    if cli.cli {
        let active_profile = orchestrator.v5.profiles.active_profile();
        println!(
            "SON V5 Native Rust CLI ready — Profile: {} | Assistant: {} (type 'exit' or 'quit' to close).",
            active_profile.owner_display_name, active_profile.identity.name
        );
        let stdin = io::stdin();
        loop {
            let cur = orchestrator.v5.profiles.active_profile();
            print!("{}> ", cur.owner_display_name);
            let _ = io::stdout().flush();
            let mut line = String::new();
            // EOF (0 bytes read) exits cleanly when stdin is closed.
            if stdin.lock().read_line(&mut line)? == 0 {
                break;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if matches!(trimmed.to_ascii_lowercase().as_str(), "exit" | "quit") {
                break;
            }
            let req = InterfaceRequest::new("usr_primary", "cli", trimmed)?;
            let resp = host_agent.handle_request(req).await;
            println!("{}> {}\n", cur.identity.name, resp.response_text);
        }
        supervisor.shutdown(Duration::from_secs(2)).await?;
        return Ok(());
    }

    // Reconcile durable V4.2 automation routines/schedules before opening IPC listeners.
    match orchestrator.automation.recover_on_startup().await {
        Ok(rep) => {
            tracing::info!(
                loaded = rep.loaded_routines,
                reconciled = rep.reconciled_schedules,
                skipped = rep.skipped_missed_runs,
                recovery_marked = rep.interrupted_marked_recovery,
                "SON V4.2 startup automation scheduler recovery reconciled"
            );
            if rep.interrupted_marked_recovery > 0 || rep.reconciled_schedules > 0 {
                supervisor.event_bus.publish(
                    son_runtime::EventType::BackendRecovered,
                    "automation",
                    std::collections::BTreeMap::from([(
                        "reconciled_schedules".to_string(),
                        serde_json::json!(rep.reconciled_schedules),
                    )]),
                    None,
                    None,
                );
            }
        }
        Err(e) => tracing::warn!(error = %e, "Automation startup recovery warning"),
    }

    // Spawn quiet adaptive idle maintenance loop (30s wakeup, zero work unless idle threshold met).
    let maint_orch = Arc::clone(&orchestrator);
    let maint_reg = Arc::clone(&supervisor.registry);
    supervisor.spawn_managed("idle-maintenance", move |token| async move {
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        loop {
            tokio::select! {
                _ = token.cancelled() => break,
                _ = interval.tick() => {
                    maint_reg.heartbeat("idle-maintenance");
                    // Run synchronous SQLite WAL checkpoints and screenshot pruning on blocking pool.
                    let o = Arc::clone(&maint_orch);
                    let _ = tokio::task::spawn_blocking(move || o.run_idle_maintenance_once()).await;
                    let _ = maint_orch.python_runtime.reap_idle_workers().await;
                }
            }
        }
        Ok(())
    });

    // Spawn bounded background health monitor refreshing component readiness cleanly on 30s cadence.
    let probe_orch = Arc::clone(&orchestrator);
    let probe_reg = Arc::clone(&supervisor.registry);
    supervisor.spawn_managed("health-monitor", move |token| async move {
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        loop {
            tokio::select! {
                _ = token.cancelled() => break,
                _ = interval.tick() => {
                    probe_reg.heartbeat("health-monitor");
                    let _ = probe_orch.refresh_all_health_probes().await;
                }
            }
        }
        Ok(())
    });

    // Spawn durable background scheduler, filesystem/process watchers, and condition monitor.
    let autom_bg = Arc::clone(&orchestrator.automation);
    supervisor.spawn_managed("automation-scheduler", move |token| async move {
        autom_bg.run_background_loop(token).await;
        Ok(())
    });

    // Connect configured MCP servers asynchronously without blocking IPC startup.
    let mcp_bg = Arc::clone(&orchestrator.mcp);
    let opt_sup = Arc::clone(&supervisor.registry);
    supervisor.spawn_managed("mcp-connector", move |token| async move {
        if !token.is_cancelled() {
            mcp_bg.connect_enabled_servers().await;
        }
        // Optional capabilities stage completes only after non-blocking MCP probing finishes.
        let _ = opt_sup.advance_stage(
            StartupStage::OptionalCapabilitiesAvailable,
            "MCP & optional capability probes initialized",
        );
        Ok(())
    });

    // All three IPC transports share one ProtocolDispatcher -> HostAgent -> SonOrchestrator pipeline.
    let dispatcher = Arc::new(ProtocolDispatcher::new(Arc::clone(&host_agent)));
    let pipe_name = cfg_arc.runtime.ipc_pipe_name.clone();
    let max_bytes = cfg_arc.runtime.max_ipc_message_bytes;
    let disp_pipe = Arc::clone(&dispatcher);
    let health_pipe = Arc::clone(&supervisor.health);

    supervisor.spawn_managed("named-pipe-ipc", move |token| async move {
        health_pipe.set_component_health(
            "named_pipe_ipc",
            ComponentHealthState::Healthy,
            true,
            true,
            vec!["length_prefixed_json".to_string()],
            0.0,
            &pipe_name,
            OperationErrorClass::None,
            None,
        );
        if let Err(e) = serve_named_pipe(pipe_name, max_bytes, disp_pipe, token).await {
            health_pipe.set_component_health(
                "named_pipe_ipc",
                ComponentHealthState::Unavailable,
                false,
                false,
                Vec::new(),
                0.0,
                e.to_string(),
                OperationErrorClass::ProcessTerminated,
                None,
            );
            tracing::error!(error = %e, "Named pipe server exited with error");
        }
        Ok(())
    });

    let ws_addr = format!("{}:{}", cfg_arc.runtime.ws_host, cfg_arc.runtime.ws_port);
    let disp_ws = Arc::clone(&dispatcher);
    let bus_ws = Arc::clone(&supervisor.event_bus);
    let health_ws = Arc::clone(&supervisor.health);
    supervisor.spawn_managed("websocket-gateway", move |token| async move {
        health_ws.set_component_health(
            "websocket_ipc",
            ComponentHealthState::Healthy,
            true,
            true,
            vec!["ws_events".to_string()],
            0.0,
            &ws_addr,
            OperationErrorClass::None,
            None,
        );
        if let Err(e) = serve_websocket(ws_addr, disp_ws, bus_ws, token).await {
            health_ws.set_component_health(
                "websocket_ipc",
                ComponentHealthState::Degraded,
                false,
                false,
                Vec::new(),
                0.0,
                e.to_string(),
                OperationErrorClass::Transient,
                None,
            );
            tracing::warn!(error = %e, "WebSocket gateway stopped");
        }
        Ok(())
    });

    // HTTP API listens on `ws_port + 1` (e.g. 8766) alongside the WebSocket event gateway.
    let http_port = cfg_arc.runtime.ws_port.saturating_add(1);
    let http_addr = format!("{}:{http_port}", cfg_arc.runtime.ws_host);
    let disp_http = Arc::clone(&dispatcher);
    let health_http = Arc::clone(&supervisor.health);
    let health_http_flag = Arc::clone(&supervisor.health);
    supervisor.spawn_managed("http-api", move |token| async move {
        health_http_flag.set_component_health(
            "http_ipc",
            ComponentHealthState::Healthy,
            true,
            true,
            vec!["/health".to_string(), "/ipc".to_string()],
            0.0,
            &http_addr,
            OperationErrorClass::None,
            None,
        );
        if let Err(e) = serve_http(http_addr, disp_http, health_http, token).await {
            health_http_flag.set_component_health(
                "http_ipc",
                ComponentHealthState::Degraded,
                false,
                false,
                Vec::new(),
                0.0,
                e.to_string(),
                OperationErrorClass::Transient,
                None,
            );
            tracing::warn!(error = %e, "HTTP API stopped");
        }
        Ok(())
    });

    // Signal IpcReady only after all three transport tasks have been spawned under supervision.
    let _ = supervisor
        .registry
        .advance_stage(StartupStage::IpcReady, "Pipe, WebSocket & HTTP IPC active");
    supervisor.mark_ready();
    tracing::info!(
        root_dir = %cfg_arc.paths.root_dir.display(),
        pipe = %cfg_arc.runtime.ipc_pipe_name,
        ws = %format!("{}:{}", cfg_arc.runtime.ws_host, cfg_arc.runtime.ws_port),
        "SON Rust Backend operational"
    );

    tokio::signal::ctrl_c()
        .await
        .context("Failed waiting for Ctrl+C")?;

    // Bounded 10-step graceful shutdown sequence preserving workflow & DB durability.
    orchestrator.python_runtime.shutdown_all().await;
    orchestrator.graceful_shutdown_cleanup();
    supervisor.shutdown(Duration::from_secs(3)).await?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_flags_cleanly() {
        let cli = Cli::parse_from(["son-backend", "--health", "--json-logs"]);
        assert!(cli.health);
        assert!(cli.json_logs);
    }
}
