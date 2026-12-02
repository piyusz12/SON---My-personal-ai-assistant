# SON V4.4 — Database, Memory & Storage Efficiency

**Crates:** [`son-memory`](file:///C:/AI/SON/crates/son-memory/src/vector.rs), [`son-automation`](file:///C:/AI/SON/crates/son-automation/src/store.rs), [`son-core`](file:///C:/AI/SON/crates/son-core/src/orchestrator.rs)

---

## 1. Preserving V4.3 SQLite Foundations

SON V4.4 builds directly on the V4.3 persistent WAL connections, bounded vector read pool (`VectorReadPool`), prepared-statement caches, and `idx_facts_category_active` indexing without introducing parallel database layers.

---

## 2. V4.4 Storage & Query Optimizations

1. **Event-Driven Change Notification Eliminating Idle SQLite Polling (`AutomationStore::mutation_seq` & `Notify`):**
   Previously, `AutomationEngine::run_background_loop` called `store.list_routines()` and `store.tick_once()` (`is_global_paused`, `list_queued_triggers`, `list_routines`) every `500 ms` regardless of idle state. In V4.4:
   - [`AutomationStore`](file:///C:/AI/SON/crates/son-automation/src/store.rs) tracks an atomic `mutation_seq` incremented alongside `Notify` wakeup whenever routines, states, queues, or pauses change.
   - [`AutomationEngine::run_background_loop`](file:///C:/AI/SON/crates/son-automation/src/engine.rs#L1945-L2066) reconciles OS filesystem watchers only when `cur_seq != last_reconciled_seq`, eliminating idle routine scans when configuration hasn't changed.
2. **Idle-Gated Passive WAL Checkpointing (`checkpoint_wal`):**
   Added [`VectorStore::checkpoint_wal`](file:///C:/AI/SON/crates/son-memory/src/vector.rs#L120-L127) alongside [`StructuredMemory::checkpoint_wal`](file:///C:/AI/SON/crates/son-memory/src/structured.rs#L211-L218) executing `PRAGMA wal_checkpoint(PASSIVE);` so idle WAL frames are bounded without blocking active readers/writers.
3. **Idle Maintenance Eligibility Gate (`SonOrchestrator::run_idle_maintenance_once`):**
   Checkpointing and screenshot pruning (`prune_idle_screenshots`) execute ONLY when [`AdaptiveResourceGovernor`](file:///C:/AI/SON/crates/son-runtime/src/governor.rs#L328-L332) certifies `idle_maintenance_eligible`: `checkpoint_wal_on_idle == true`, `idle_secs >= idle_threshold_secs`, `active_workflows == 0`, `active_inference == 0`, and `pressure < ResourcePressureState::High`.
4. **Adaptive Memory Context Retrieval:**
   `turn_limit` and `fact_limit` passed to `MemoryManager::build_context_bundle` scale automatically under `BatterySaver` and `High`/`Critical` memory pressure (`3`/`6` vs `6`/`12`), reducing prompt tokens and SQLite row scans during constrained conditions.
