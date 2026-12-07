# SON V5.0 Memory & Privacy Model

Each profile owns an isolated SQLite memory directory (`profiles/{profile_id}/memory/`) opened lazily through `V5PlatformController::state_for_profile`.

## Per-Profile Memory Isolation
- Switching active profile rebinds `SonOrchestrator` memory lookups and conversation history reads/writes to the target profile's `MemoryManager`. Facts stored in Profile A cannot be read from Profile B.
- UI & IPC actions (`memory_list`, `memory_add`, `memory_delete`, `memory.edit`, `memory.clear_category`, `memory.categories`, `memory.export`, `memory.set_enabled`) operate strictly against `orch.active_memory()`.

## Consent & Privacy Controls (`PrivacySettings`)
- `memory_enabled`: When `false`, `SonOrchestrator::process_request` neither reads personal facts/vectors into prompts nor records conversation turns.
- `allow_cloud_conversations`, `allow_cloud_files`, `allow_cloud_images`, `allow_cloud_memory`: Fine-grained cloud transmission gates enforced prior to HTTP dispatch.
- `redact_sensitive_context`: Applies `scrub_sensitive_text` to outbound cloud message payloads.
- `confirm_before_cloud`: Pauses cloud inference with `CloudConfirmationRequired` and returns `CloudPrivacyPreview` so the user inspects what leaves the PC before clicking Confirm in `ChatView`.
