# SON V5.0 Data Portability & Privacy

Implemented via `ProfileManager::{export_profile, import_profile, delete_profile}` and `StructuredMemory::{update_fact, clear_facts_by_category}` + `memory.export`.

## Non-Secret Profile Export & Import
- Requires explicit confirmation (`confirmed: true`).
- Writes `ProfileExportBundle` JSON containing schema version, profile metadata, identity/personality/style preferences, non-secret `providers.json`, and approved memory facts.
- **Strictly sets `credentials_included = false` and omits `credentials.dpapi`**: Verified by integration tests asserting neither API keys nor OAuth tokens appear anywhere in exported JSON.
- Importing creates a brand-new immutable `profile_id` and `owner_id` so imported settings never collide with existing profiles.

## Clean Profile & Memory Deletion
- `profile.delete` requires `confirmed: true`, refuses deleting the last remaining profile, releases open SQLite handles (`release_profile_handles`), purges the DPAPI vault, and removes `profiles/{profile_id}/` recursively.
- `MemoryView` supports editing individual facts, deleting individual facts, clearing an entire category, exporting memory JSON, and pausing memory persistence (`memory_enabled = false`).
