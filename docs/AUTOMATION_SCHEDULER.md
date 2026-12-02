# SON V4.2 — Durable Automation Scheduler (`crates/son-automation/src/scheduler.rs`)

## 1. Persistent Schedule Types

All scheduled triggers are validated at creation/update via [`validate_trigger`](file:///C:/AI/SON/crates/son-automation/src/scheduler.rs), stored durably in SQLite (`son_automations.db`), and evaluated through the deterministic [`TimeSource`](file:///C:/AI/SON/crates/son-automation/src/scheduler.rs) trait (`SystemTimeSource` in production; `MockClock` in unit/integration tests):

- **One-Time Schedules (`TriggerDefinition::OneTime`)**: Validates RFC 3339 timestamp, records `executed = true` after running or missed-skip, and clears `next_run_at` to prevent duplicate execution.
- **Interval Schedules (`TriggerDefinition::Interval`)**: Supports every `N` minutes (`every_minutes >= 1` for minutes/hours/days), optional `start_at_utc`, and optional `end_at_utc`.
- **Calendar Schedules (`TriggerDefinition::Calendar`)**: Supports daily (`weekdays = []`), selected ISO weekdays (`1..=7`), weekly or N-week cadence (`weekly_interval >= 1`), local `HH:MM`, date bounds (`start_date..=end_date`), and explicit DST behavior policies.

## 2. Timezone & Daylight-Saving Behavior

- **Timezone Resolution**: [`resolve_timezone`](file:///C:/AI/SON/crates/son-automation/src/scheduler.rs) resolves `"Local"` dynamically via `iana_time_zone::get_timezone()`, translates common Windows timezone identifiers (e.g., `"India Standard Time"` -> `"Asia/Kolkata"`, `"Eastern Standard Time"` -> `"America/New_York"`), and parses canonical IANA identifiers through `chrono_tz::Tz`.
- **Fall-Back Ambiguous Local Time (`DstAmbiguousPolicy`)**: Defaults to `RunFirstOccurrence` and also supports `RunSecondOccurrence` and `SkipAmbiguous`.
- **Spring-Forward Nonexistent Local Time (`DstNonexistentPolicy`)**: Defaults to `ShiftForward` (advancing cleanly to the first valid local instant after the gap) and also supports `SkipOccurrence`.
- The resolved IANA timezone and active DST policy note (`dst_behavior_note`) are persisted on each routine and surfaced in the WPF Automation Center.

## 3. Missed-Run & Overlap Policies

- **Missed-Run Reconciliation (`reconcile_schedule_due`)**:
  - `Skip` (default): Marks past missed ticks skipped cleanly without replay storms.
  - `RunOnceAfterRestart`: Collapses any number of missed occurrences (e.g., 7 missed days) into at most 1 execution.
  - `BoundedCatchUp { max_catchup }`: Enforces hard upper cap (`MAX_BOUNDED_CATCHUP = 5`) on catch-up occurrences.
- **Overlap Policies (`OverlapPolicy`)**:
  - `Skip`: Drops overlapping trigger and records `RoutineRunState::Skipped` + `RunSkipped` event.
  - `Coalesce`: Maintains at most one queued pending trigger while an active run is executing.
  - `BoundedQueue { max_queued }`: Queues up to `max_queued` (capped at `5`) pending triggers durably in `queued_triggers` alongside `RoutineRunState::Queued`.
- **System Clock Adjustments**: Backward clock shifts leave future `next_run_at` waiting without re-firing completed keys; durable `idempotency_key` deduplication (`routine_id:version:sched:<utc>`) prevents double execution.
