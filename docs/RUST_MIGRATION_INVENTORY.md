# SON V3 — Rust Migration Inventory (Final)

Every legacy first-party backend subsystem has been mapped and replaced:

| Legacy Component | Rust Replacement | Status |
|---|---|---|
| `son.py`, `brain.py`, `main.py`, `ui.py`, `core/host_agent.py`, `core/orchestrator.py`, `core/brain.py`, `core/intent_router.py`, `core/thinking.py`, `core/pipeline.py` | `crates/son-core` + `apps/son-backend` | Migrated & Python removed |
| `config.py`, `core/config.py`, `core/health.py`, `core/metrics.py`, `core/profiler.py`, `core/event_bus.py` | `crates/son-config`, `crates/son-telemetry`, `crates/son-runtime` | Migrated & Python removed |
| `core/security/*`, `core/action_executor.py`, `tools/registry.py`, `services/sandbox/e2b_service.py` | `crates/son-security`, `crates/son-tools`, `crates/son-execution` | Migrated & Python removed |
| `tools/windows_control.py`, `core/execution/tier1..3`, `plugins/*`, `native_windows/`, `native_rust/`, `native/`, `native_core/`, `native_vision/` | `crates/son-windows`, `crates/son-tools`, `crates/son-execution` | Migrated & legacy code removed |
| `memory/*.py`, `memory.py`, `codebase.py`, `embedding.py`, `core/cache.py` | `crates/son-memory` | Migrated & Python removed (DBs preserved) |
| `core/ollama_client.py`, `core/gpu_manager.py` | `crates/son-models` | Migrated & Python removed |
| `core/mcp/*` | `crates/son-mcp` | Migrated & Python removed |
| `audio.py`, `stt.py`, `tts.py`, `wakeword.py`, `agents/voice_agent.py` | `crates/son-voice` | Migrated & Python removed |
| `vision.py`, `vision/*`, `core/execution/tier4_visual/*` | `crates/son-vision` | Migrated & Python removed |
| `tools/automation.py`, `services/whatsapp/*`, `tools/web.py`, `tools/docker_control.py` | `crates/son-automation`, `crates/son-tools` | Migrated & Python removed |
| `services/ipc/*` | `crates/son-ipc` | Migrated & Python removed |
| `SON.Desktop/ViewModels/{Automation,Tasks,Code}ViewModel.cs` direct PowerShell spawning | Routed through `IIpcClient` -> `son-ipc` -> `HostAgent` | Refactored to thin UI |
