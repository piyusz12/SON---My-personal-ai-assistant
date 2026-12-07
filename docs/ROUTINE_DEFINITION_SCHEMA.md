# SON V4.2 — Persistent Routine Definition & SQLite Schema

## 1. Routine Data Model (`crates/son-automation/src/model.rs`)

Each [`BackgroundRoutineRecord`](file:///C:/AI/SON/crates/son-automation/src/model.rs) persists:

- Identity & Metadata: `routine_id`, `name`, `description`, `enabled`, `state`, `version`, `user_id`, `created_at`, `updated_at`, `last_run_at`, `next_run_at`.
- Trigger & Timezone: `trigger` (`Manual`, `OneTime`, `Interval`, `Calendar`, `Filesystem`, `Process`, `InternalEvent`, `Condition`), `timezone`, `resolved_iana_timezone`, `dst_behavior_note`.
- Execution Template & Guardrails: `workflow_template` (`objective_template`, optional predefined `WorkflowPlan`, `auto_execute`), `allowed_tools`, `allowed_roots`, `autonomy_profile`, `approval_policy`, `missed_run_policy`, `overlap_policy`, `limits`, `retry_policy`, `idempotent_safe`, `notify_on_start`.

## 2. Authoritative Routine State Machine

Valid transitions enforced centrally by `can_transition_routine_state` and `AutomationStore::transition_routine_state`:

- States: `Draft`, `Enabled`, `Disabled`, `WaitingForTrigger`, `Triggered`, `Queued`, `Running`, `AwaitingApproval`, `Paused`, `Completed`, `Failed`, `RecoveryRequired`.
- Editing a routine increments `version` (`v1 -> v2`), isolating running executions and invalidating stale approvals from earlier versions.

## 3. SQLite WAL Schema (`crates/son-automation/src/migrations.rs`)

Stored transactionally in `<memory_dir>/son_automations.db`:

1. `schema_migrations`: Transactional migration versions.
2. `routines`: Versioned persistent routine records.
3. `routine_runs`: Per-trigger execution ledger linking `routine_id`, `routine_version`, `trigger_event_id`, `idempotency_key`, `workflow_id`, `state`, `approval_id`, `correlation_id`, and `resource_usage_json`.
4. `routine_events`: Monotonic per-run event sequence (`UNIQUE(run_id, seq)`) recording `RoutineCreated`, `RoutineEnabled`, `TriggerDetected`, `TriggerDeduplicated`, `RunQueued`, `RunStarted`, `ApprovalRequested`, `ApprovalGranted`, `ApprovalRejected`, `RunPaused`, `RunResumed`, `RunCompleted`, `RunFailed`, `RunSkipped`, `RunRecovered`.
5. `queued_triggers`: Durable bounded overlap queue.
6. `trigger_dedup_keys`: Atomic `INSERT OR IGNORE` deduplication keys.
7. `event_source_health`, `notifications`, `automation_settings`: Health telemetry, quiet-hour notifications, and persisted global pause flag.
