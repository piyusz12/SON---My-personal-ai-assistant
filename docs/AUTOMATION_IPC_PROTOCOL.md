# SON V4.2 — Automation Center & Routine IPC Protocol (`crates/son-ipc/src/automation_handlers.rs`)

All V4.2 operations run over the existing authenticated Named Pipe, WebSocket, and HTTP transports, require valid `SON_IPC_TOKEN` (when set) and `SecurityPolicyEngine::is_user_authorized`, validate `schema_version = "1.0"`, bound payload/reason sizes, attach `correlation_id`, and emit security audit records.

| Action | Responsibility |
|---|---|
| `routine.create` | Validate & persist new `BackgroundRoutineRecord`, compute initial `next_run_at`, seed watcher snapshot |
| `routine.update` | Update routine fields, bump `version` (`v1 -> v2`), invalidate stale approvals |
| `routine.delete` | Delete routine definition cleanly (cascade runs/queue) |
| `routine.enable` / `routine.disable` | Enable (`WaitingForTrigger` + compute `next_run_at`) or disable routine |
| `routine.pause` / `routine.resume` | Pause or resume individual routine |
| `routine.duplicate` | Clone routine configuration safely in `Disabled` state |
| `routine.run_now` | Trigger manual execution immediately via `WorkflowEngine` (90s bounded wait option) |
| `routine.list` / `routine.get` | List routines or fetch `RoutineDetail` (recent runs, next run, source health) |
| `routine.get_runs` / `routine.get_events` / `routine.get_next_run` | Query run ledger, monotonic per-run events, and TZ/DST metadata |
| `routine.approve` / `routine.reject` | Approve or reject pending workflow step bound to `routine_id`, `routine_version`, `run_id` |
| `automation.pause_all` / `automation.resume_all` | Persisted global pause/resume of all automatic triggers |
| `automation.stop_active` | Emergency stop cancelling active routine runs and linked workflows |
| `automation.get_status` / `automation.set_preferences` | Dashboard KPIs, source health, notification history, and quiet hours config |
