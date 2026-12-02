# SON V4.2 — Persistent Background Agent, Scheduler & Event-Driven Automation Architecture

## 1. Phase 0 Audit of Existing V4.1 Subsystems

Before modifying code, an inspection of `C:\AI\SON` (branch `rustification`) established the following verified baseline:

- **Existing `crates/son-automation`**: Currently contains `RoutineManager` (`config/routines.json`), `DesktopAutomationStore` (`data/automations.json`), and `WhatsAppService`. None of these yet implement SQLite WAL persistence, cron/calendar/DST scheduling, OS filesystem watchers, process monitors, condition rules, or autonomy profiles. **Decision:** Extend `crates/son-automation` directly rather than building a duplicate crate or second workflow runner.
- **Existing `crates/son-workflow`**: Authoritative durable DAG `WorkflowEngine`, `WorkflowPlanner`, `PlanValidator`, `WorkflowSecurityCoordinator` (HMAC approval bindings), `WorkflowStore` (`memory/son_workflows.db`), and startup `recover_incomplete_workflows`. **Constraint:** All routine executions must create and dispatch validated workflows through `WorkflowEngine` rather than executing tools directly from the scheduler.
- **Existing `crates/son-runtime`**: Contains `EventBus` (bounded `tokio::sync::broadcast`), `HealthMonitor`, and `RuntimeSupervisor` (`JoinSet` managed tasks + `CancellationToken` graceful shutdown). **Extension:** Add internal automation/crash/recovery `EventType` variants for typed event subscriptions.
- **Existing `crates/son-security` & `crates/son-tools`**: Authoritative `SecurityPolicyEngine`, `ApprovalManager`, `IdentityManager`, `SessionManager`, `SecurityAuditLogger`, `DefensiveToolRegistry`, `wrap_untrusted_content`, and `redact_secrets`.
- **Existing `crates/son-windows` & `crates/son-browser`**: `WindowManager`, `WindowsComputerUse`, `SystemMonitor`, `BrowserManager`.
- **Existing `SON.Desktop` (`.NET 8` WPF)**: `MainWindow` currently shuts down the app on close (`Closed += Application.Current.Shutdown()`), and `AutomationViewModel` reads `data/automations.json`. **Extension:** Add `TrayService` (`NotifyIcon` continue-in-tray + explicit exit), per-user opt-in `StartupManager` (`HKCU\...\Run` without elevation), typed `routine.*` / `automation.*` Named Pipe IPC client methods, and the centralized WPF Automation Center UI.

## 2. Target V4.2 Architecture Layers

```text
  +-------------------------------------------------------------------+
  |  WPF Desktop App (SON.Desktop)                                    |
  |  Automation Center | Approval Cards | Tray Icon | Opt-in Startup  |
  +---------------------------------+---------------------------------+
                                    | Authenticated Named Pipe / WS / HTTP
                                    v
  +-------------------------------------------------------------------+
  |  crates/son-ipc (automation_handlers.rs)                          |
  |  routine.* & automation.* actions (SON_IPC_TOKEN + Policy check)  |
  +---------------------------------+---------------------------------+
                                    |
                                    v
  +-------------------------------------------------------------------+
  |  crates/son-automation (AutomationEngine)                         |
  |  +-------------------+  +-------------------+  +---------------+  |
  |  | Durable Scheduler |  | Trigger Engine    |  | Condition Mon |  |
  |  | (UTC/IANA/DST,    |  | (FS notify,       |  | (Hysteresis,  |  |
  |  |  Missed, Overlap) |  |  Process, Events) |  |  Cooldown)    |  |
  |  +---------+---------+  +---------+---------+  +-------+-------+  |
  |            +----------------------+--------------------+          |
  |                                   v                               |
  |  +-------------------------------------------------------------+  |
  |  | Autonomy Profile Guard & Deduplication Queue (SQLite WAL)   |  |
  |  | ObserveOnly | Assisted | BoundedAutonomous + Idempotency    |  |
  |  +------------------------------+------------------------------+  |
  +---------------------------------|---------------------------------+
                                    v
  +-------------------------------------------------------------------+
  |  Existing V4 Authoritative Execution & Security Spine             |
  |  son-workflow (WorkflowEngine) -> son-security (Policy/Approval)  |
  |  -> son-execution (ExecutionRouter) -> son-browser / son-windows  |
  +-------------------------------------------------------------------+
```

## 3. Storage & Delivery Guarantees

- **Persistent Store (`memory/son_automations.db`)**: Transactionally versioned SQLite WAL database (`schema_migrations`) storing `routines` (with monotonic `version`), `routine_runs`, `routine_events` (monotonic `seq` per run), `queued_triggers`, `trigger_dedup_keys`, `event_source_health`, and `automation_settings` (global pause, notification preferences, quiet hours). Separating `son_automations.db` from `son_workflows.db` preserves full V4 compatibility while cross-linking runs via `workflow_id` and `correlation_id`.
- **Delivery Semantics**: SON V4.2 provides **durable at-most-once best-effort for non-idempotent side effects with explicit crash reconciliation**: every trigger carries a deterministic `idempotency_key` (`routine_id:version:occurrence_or_event_id`) committed atomically before workflow creation. If the backend crashes mid-execution and an external side effect's completion is uncertain, startup recovery checks the linked workflow run in `WorkflowEngine` and marks ambiguous runs `RecoveryRequired` rather than blindly replaying mutating external steps.

## 4. Planned Implementation Sequence

1. **Phase 0 & 1 (`son-automation/model.rs`, `migrations.rs`, `store.rs`)**: Typed routine, trigger, autonomy, DST, limit, run ledger, monotonic event sequence, and SQLite transactional migrations.
2. **Phase 2 (`son-automation/scheduler.rs`)**: Deterministic `TimeSource` (`SystemTimeSource` / `MockClock`), IANA + Windows TZ resolution, DST ambiguous/nonexistent rules, One-Time / Interval / Calendar schedules, missed-run (`Skip`, `RunOnceAfterRestart`, `BoundedCatchUp`), and overlap (`Skip`, `Coalesce`, `BoundedQueue`) policies.
3. **Phase 3 & 4 (`son-automation/triggers.rs`, `conditions.rs`)**: Safe root-confined filesystem watcher (`notify` + canonicalization + symlink rejection + debouncing + overflow rescan), opt-in process state watcher, internal `EventBus` subscriber with loop guard, and condition monitoring engine with hysteresis & cooldowns.
4. **Phase 5, 6, 7, 8, 12, 13 (`son-automation/autonomy.rs`, `engine.rs`)**: Trigger payload isolation, autonomy profile enforcement, resource/rate limits, recovery reconciliation, observability metrics, and `WorkflowEngine` submission.
5. **Phase 9 & 11 (`son-runtime`, `son-core`, `apps/son-backend`, `son-ipc`)**: `EventType` extensions, `SonOrchestrator.automation`, managed backend scheduler task, and authenticated `routine.*` / `automation.*` IPC handlers.
6. **Phase 10 (`SON.Desktop`, `SON.Desktop.Tests`)**: WPF Automation Center UI, global pause/stop controls, detailed approval cards, notification & quiet hours panel, Windows system tray host (`NotifyIcon`), and opt-in startup toggle.
7. **Phase 14–16**: Comprehensive scheduler, trigger, security, recovery, and UI unit tests; 4 real end-to-end demonstrations (A–D); full documentation suite; and final regression gate.
