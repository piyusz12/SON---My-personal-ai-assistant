# SON V4.5 — Unified Observability & Correlation Tracing

**Implementation:** [`crates/son-telemetry/src/diagnostics.rs`](file:///C:/AI/SON/crates/son-telemetry/src/diagnostics.rs), [`ProtocolDispatcher`](file:///C:/AI/SON/crates/son-ipc/src/dispatcher.rs), [`SonOrchestrator`](file:///C:/AI/SON/crates/son-core/src/orchestrator.rs)

---

## 1. Structured Diagnostic Records & Correlation IDs
`DiagnosticBuffer` captures bounded operational records (`capacity = 500`, `slow_threshold_ms = 1000.0`) propagating IPC `request_id` as `correlation_id` across WPF -> IPC -> Orchestrator -> Tool / Workflow / Recovery adapters:
- Fields: `seq`, `timestamp_epoch`, `severity` (`trace`/`info`/`warn`/`error`/`critical`), `category` (`operation`/`error`/`slow_operation`/`recovery`/`health_transition`/`resource_pressure`/`circuit_breaker`/`lifecycle`), `component`, `correlation_id`, `workflow_id`, `routine_id`, `operation`, `duration_ms`, `result`, `error_class`, `message`.
- **Fail-Safe Log Persistence:** Appends structured JSON lines to `logs/diagnostics_v45.jsonl` with `5 MB` rotation (`diagnostics_v45.1.jsonl`). IO errors update `sink_healthy = false` without ever crashing or panicking the application.
- **Audit Separation:** Security events remain isolated in [`logs/security_audit.jsonl`](file:///C:/AI/SON/crates/son-security/src/audit.rs).

## 2. Automatic Secret & Sensitive Content Redaction (`scrub_sensitive_text`)
Before buffering or writing to disk:
- Scrubs `Bearer <token>`, `sk-...`, `AIza...`, `ghp_...`, `e2b_...`, PEM private-key blocks, and `api_key`/`token`/`son_ipc_token`/`password`/`secret`/`hmac`/`approval_token`/`cookie`/`authorization` assignments (`[REDACTED]`).
- Caps diagnostic message length at `512` characters so raw file payloads and conversation transcripts never populate diagnostic logs.
