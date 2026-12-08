# Milestone 4 — Memory, Side Conversations, Goals & Projects (`M4_MEMORY_AND_CONTEXT`)

**Status:** Complete & Verified  
**Primary Crates:** `son-memory`, `son-core`, `son-ipc`

## Delivered Capabilities

1. **Additive Memory Provenance & Controls ([structured.rs](file:///C:/AI/SON/crates/son-memory/src/structured.rs), [manager.rs](file:///C:/AI/SON/crates/son-memory/src/manager.rs))**
   - Added non-destructive schema v2 columns (`pinned`, `excluded`, `decay_score`, `expires_at`, `origin`, `confirmation_status`, `sensitivity`, scope links) to `facts`.
   - Implemented `pin_fact`, `exclude_fact`, `confirm_fact`, `apply_decay_and_prune_expired`, `get_facts_including_excluded`, and `conversation_summaries` CRUD.

2. **Side Conversations & Cross-Conversation Context ([structured.rs](file:///C:/AI/SON/crates/son-memory/src/structured.rs), [orchestrator.rs](file:///C:/AI/SON/crates/son-core/src/orchestrator.rs))**
   - Added `conversations` & `conversation_messages` persistence keyed by `conversation_id`.
   - Wired `SonOrchestrator` to store thread messages and inject thread history + cross-conversation snippets + active goals into model context.

3. **Goals, Milestones & Projects ([goals.rs](file:///C:/AI/SON/crates/son-memory/src/goals.rs), [v5_handlers.rs](file:///C:/AI/SON/crates/son-ipc/src/v5_handlers.rs))**
   - Implemented Projects/Goals/Milestones CRUD, milestone rollup (`recompute_goal_progress`), overdue detection, Goal-to-Plan blueprints, and full IPC actions (`memory.*`, `conversation.*`, `project.*`, `goal.*`).

## Verification

- Verified with `cargo test -p son-memory -p son-core -p son-ipc -j 2 -- --test-threads=1` and `cargo clippy -- -D warnings`.
