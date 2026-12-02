# SON V4.5 — Bounded Background Task Supervision & Lifecycle

**Implementation:** [`crates/son-runtime/src/supervisor.rs`](file:///C:/AI/SON/crates/son-runtime/src/supervisor.rs) & [`SON.Desktop/ViewModels/MainWindowViewModel.cs`](file:///C:/AI/SON/SON.Desktop/ViewModels/MainWindowViewModel.cs)

---

## 1. Supervised Task Lifecycle (`TaskLifecycleState`)
Every background task registered in `SupervisionRegistry` tracks:
- `Created` -> `Starting` -> `Running` -> `Degraded` / `Restarting` -> `Stopped` / `Failed` / `Disabled`
- Metadata: `task_id`, `task_type`, `dependencies`, `started_at_epoch`, `last_heartbeat_epoch`, `last_success_epoch`, `last_failure_epoch`, `last_failure`, `failure_class`, `restart_count`, `next_retry_at_epoch`, `manual_restart_required`, and `TaskRetryPolicy`.

## 2. Bounded Recovery Policy
[`RuntimeSupervisor::spawn_supervised`](file:///C:/AI/SON/crates/son-runtime/src/supervisor.rs) guarantees:
- **Exponential Backoff + Jitter:** `base_backoff_ms * 2^(attempt-1)` capped at `max_backoff_ms` plus bounded per-attempt jitter.
- **No Infinite Restarts:** Exceeding `retry_policy.max_restarts` transitions the task to `Failed`, opens its circuit breaker, and logs a critical diagnostic event.
- **Permanent / User-Action Short-Circuit:** `OperationErrorClass::Configuration`, `Authentication`, `MissingDependency`, `UserInterventionRequired`, and `Permanent` immediately halt restarts, set `TaskLifecycleState::Disabled`, and mark `manual_restart_required = true`.

## 3. WPF Backend Process Supervision
[`MainWindowViewModel.HandleUnexpectedBackendExitAsync`](file:///C:/AI/SON/SON.Desktop/ViewModels/MainWindowViewModel.cs) enforces a `MaxAutoRestartAttempts = 3` budget over a sliding 2-minute window (`750 ms -> 2000 ms -> 4000 ms`) and stops automatically if `exitCode == 2` (configuration error) or when retry budget is exhausted.
