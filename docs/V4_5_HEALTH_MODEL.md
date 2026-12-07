# SON V4.5 — Unified Health Model

**Implementation:** [`crates/son-runtime/src/health.rs`](file:///C:/AI/SON/crates/son-runtime/src/health.rs) & [`SonOrchestrator::refresh_all_health_probes`](file:///C:/AI/SON/crates/son-core/src/orchestrator.rs)

---

## 1. Component States & Semantics
[`ComponentHealthState`](file:///C:/AI/SON/crates/son-runtime/src/health.rs#L17-L26) separates subsystem health cleanly:
- `Healthy` | `Degraded` | `Unavailable` | `Recovering` | `Disabled` | `Unknown`

Every monitored component tracks:
- **Liveness (`liveness: bool`)**: Whether the underlying service/process/handle responds or is running.
- **Readiness (`readiness: bool`)**: Whether it can perform its intended operation safely (e.g., Ollama may be *live* at `/api/tags`, yet *not ready* if the configured model or VRAM budget is unavailable).
- **Capabilities (`capabilities: Vec<String>`)**: Verified supported operations (`en`, `hi_whisper`, `com_sta`, `wal`, `quick_check_ok`, active models).
- **Recovery & User Action Flags**: `last_success_epoch`, `last_failure_epoch`, `latest_failure`, `error_class`, `recovery_state`, `restart_count`, `consecutive_failures`, `requires_user_action`, and `suggested_user_action`.

---

## 2. Monitored 19-Component Catalog (`CORE_COMPONENT_CATALOG`)
1. `rust_backend` (`Rust Backend`)
2. `wpf_desktop` (`WPF Desktop`)
3. `named_pipe_ipc` (`Named Pipe IPC`)
4. `http_ipc` (`HTTP IPC`)
5. `websocket_ipc` (`WebSocket IPC`)
6. `sqlite_structured` (`SQLite Structured Memory`)
7. `sqlite_vector` (`SQLite Vector Memory`)
8. `workflow_engine` (`Workflow Engine`)
9. `automation_scheduler` (`Automation Scheduler`)
10. `browser_sessions` (`Browser Sessions`)
11. `windows_uia_worker` (`Windows UIA STA Worker`)
12. `ollama` (`Ollama Inference`)
13. `model_resource_manager` (`Model Resource Manager`)
14. `gpu_telemetry` (`GPU Telemetry`)
15. `audio_devices` (`Audio Devices`)
16. `speech_to_text` (`Speech-to-Text`)
17. `text_to_speech` (`Text-to-Speech`)
18. `vision_ocr` (`Vision & OCR`)
19. `background_supervisor` (`Background Supervisor`)
