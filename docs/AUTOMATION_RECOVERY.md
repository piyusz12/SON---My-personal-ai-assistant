# SON V4.2 — Startup Recovery & Delivery Guarantees

## 1. Backend Restart Reconciliation (`AutomationEngine::recover_on_startup`)

1. **Corrupted Record Isolation**: `AutomationStore::list_routines_safe` isolates invalid or corrupted SQLite rows individually so valid routines remain operational.
2. **Interrupted Run Reconciliation**: Inspects every `Queued`, `Running`, or `AwaitingApproval` run against its linked `WorkflowEngine` record:
   - If the workflow already completed before crash, syncs `RoutineRunState::Completed`.
   - If interrupted on a non-idempotent routine (`!routine.idempotent_safe`), marks both run and routine `RecoveryRequired` (`RunRecovered` event + warning notification) instead of blindly retrying external actions.
3. **Queue & Schedule Recovery**: Restores persisted `queued_triggers`, recomputes due schedules across downtime, and applies each routine's `MissedRunPolicy` (`Skip`, `RunOnceAfterRestart`, `BoundedCatchUp`).

## 2. Idempotency & Honest Delivery Semantics

- **Idempotency Keys**: Every trigger claims an atomic row in `trigger_dedup_keys` (`routine_id:routine_version:occurrence_or_event_id`) before creating a workflow run. Repeated OS filesystem events or restart scans cannot start duplicate runs for the same occurrence.
- **Delivery Semantics**: SON V4.2 guarantees **durable at-most-once side-effect protection for non-idempotent routines with explicit `RecoveryRequired` reconciliation** and **bounded at-least-once only for explicitly idempotent routines**. It does not claim universal distributed exactly-once external execution because a process crash or power loss between an external HTTP/desktop side effect and SQLite commit leaves external completion inherently uncertain.
