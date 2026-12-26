# SON V8.0 — Project Memory & Context Management

**Date:** 2026-12-26  
**Modules:** `crates/son-memory/src/structured.rs`, `crates/son-memory/src/goals.rs`, `crates/son-profiles/`

## 1. Profile & Project Isolation Guarantees

- **Per-Profile Databases:** Each SON user/assistant profile opens its own independent WAL SQLite database (`StructuredMemory::open`), preventing cross-profile leakage at the storage layer.
- **Per-Project Scoping:** `facts` carries `project_id`, `goal_id`, and `memory_scope` indexed by `idx_facts_project_scope`. `list_project_memories` filters strictly on `project_id = ?1`, optional `memory_scope`, `excluded = 0`, `confirmation_status != 'rejected'`, and unexpired `expires_at`.

## 2. V8.0 `MemoryScope` Taxonomy

| Enum Variant | SQLite Value | Purpose |
|---|---|---|
| `UserPreference` | `user_preference` | Enduring user formatting/interaction preferences |
| `ProfileContext` | `profile_context` | Assistant identity/profile persona context |
| `ProjectKnowledge` | `project_knowledge` | Architecture notes, constraints, repo facts scoped to one project |
| `TaskHistory` | `task_history` | Verified execution outcomes & lessons |
| `ConversationHistory` | `conversation_history` | Summarized thread context |
| `WorkingContext` | `working_context` | Short-lived scratch context with `expires_at` TTL |
| `ExplicitSaved` | `explicit_saved` | Information explicitly saved by the user |

## 3. Data Hygiene & Safety Guards

- `store_scoped_memory` rejects raw media URIs (`data:image/`, `data:audio/`) and credential-like material (`begin private key`, `sk-proj-`, `ghp_`) with `MemoryError::Validation`.
- Existing V6 controls remain intact: inspect (`memory.list_all`, `project.get_detail`), pin (`memory.pin`), exclude (`memory.exclude`), confirm (`memory.confirm`), edit (`memory.edit`), clear category (`memory.clear_category`), TTL prune (`memory.prune_expired`), and export (`memory.export`).
- Zero invented memories: only explicit user notes, verified tool results, or confirmed facts enter `facts`.
