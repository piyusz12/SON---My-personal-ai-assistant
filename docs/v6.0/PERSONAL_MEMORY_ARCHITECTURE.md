# SON V6.0 Personal Memory & Side Conversations Architecture

## Overview

`son-memory` (`son_structured.db` in SQLite WAL mode) manages durable personal context inside each profile's isolated directory (`profiles/{profile_id}/memory/`) without leaking memory or thread state across users.

---

## Additive Schema V2 (`facts` Provenance & Controls)

Non-destructive `PRAGMA table_info(facts)` + `ALTER TABLE` migration extends `facts` with:
- `pinned` (`INTEGER DEFAULT 0`) — protects vital memories from TTL expiry or confidence decay
- `excluded` (`INTEGER DEFAULT 0`) — soft-suppresses a fact from active prompt injection while retaining audit visibility in Memory Management
- `decay_score` (`REAL DEFAULT 1.0`) — decays unpinned non-excluded facts gradually via `apply_decay_and_prune_expired`
- `expires_at` (`TEXT`) — optional RFC3339 expiration deadline for temporary memories
- `last_accessed_at`, `access_count` — recency/frequency tracking
- `origin` (`user_stated`, `inferred_assistant`, `imported`, `goal_derived`)
- `confirmation_status` (`confirmed`, `unconfirmed`, `rejected`)
- `sensitivity` (`standard`, `sensitive`, `secret_redacted`)
- `conversation_id`, `project_id`, `goal_id` — scoped relationship links

---

## Conversation Summaries CRUD

`conversation_summaries` exposes full lifecycle management:
- `upsert_conversation_summary(session_date, summary, key_topics)`
- `list_conversation_summaries(limit)`
- `delete_conversation_summary(id)`

---

## Side Conversations & Cross-Conversation Context

- **`conversations`** & **`conversation_messages`** tables (`ON DELETE CASCADE`) isolate distinct chat threads (`conversation_id`), optional `project_id` / `goal_id` links, rename, archive, and delete operations.
- `SonOrchestrator::process_request_with_stream` appends user & assistant messages into the thread's `conversation_id`, injects recent thread turns into the active prompt, and retrieves keyword-relevant snippets from sibling threads in the same profile (`get_shared_cross_conversation_context`) without leaking across profiles.
