# SON V5.0 Non-Destructive Migration from V4.6 / V4.7

Implemented in [`crates/son-profiles/src/migration.rs`](../crates/son-profiles/src/migration.rs) (`run_v46_to_v5_migration_if_needed`).

## Migration Guarantees
1. **Idempotent Execution**: Emits `global/migration_state/v4_6_to_v5.json`; subsequent launches skip re-migration.
2. **Pre-Migration Backup**: Copies existing SQLite databases (`son_structured.db`, `son_vectors.db`, `chroma.sqlite3`, `son_workflows.db`, `son_automations.db`), `history.jsonl`, `app_settings.json`, `automations.json`, `routines.json`, `mcp_servers.json`, and `contacts.json` into `global/backups/pre_v5_<timestamp>/` BEFORE modifying or copying into V5 paths.
3. **Default Profile Mapping**: Copies migrated user memory and settings into `profiles/prof_default/`, preserving existing facts and workflows without data loss.
4. **Fresh Installs**: When no prior V4.6 databases exist, writes a clean first-run `MigrationReport` (`migrated: false`) and presents the 8-step Onboarding Wizard in `SON.Desktop`.
