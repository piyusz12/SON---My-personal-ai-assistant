# Database & Profile Isolation QA Test Results (Phase 9)

- **Status:** **PASS**

## Verified Boundaries

1. **Multi-Profile Storage & API Isolation (`qa_concurrency_profile_isolation_and_sqlite_contention`, `v5_platform_scenarios`):**
   - Created independent profiles (`Friday`, `Nova`) backed by isolated directories (`profiles/<profile_id>/`).
   - Seeded confidential facts (`ALPHA_ONLY_SECRET_FACT_991`) and goals (`Alpha Confidential Goal`) in Profile A, switched to Profile B, and executed **24 concurrent async IPC memory/goal writes & queries** (`memory.add`, `memory.list_all`, `goal.list`) with **0 SQLite lock errors** and **0 cross-profile leakage**.
   - Verified profile-scoped secrets, provider catalogs, connectors, workflows, automations, and conversations never cross profile boundaries on disk or via IPC (`agent_v6_scenarios`, `v5_platform_scenarios`).
2. **Legacy Isolation Fix (`BUG-QA-001`):**
   - Fixed `SonPaths.SeedLegacyUserDataIfNeeded()` in `SON.Desktop/Services/SonPaths.cs` so explicit `SON_ROOT_DIR` sandboxes/test roots never copy repo-local `C:\AI\SON\memory\son_structured.db` ("Father likes warm coffee..." / "Dad") unless `SON_SEED_LEGACY=1` is set. Verified via `Test60` and live isolated `SON.Desktop.exe` run (`Owner` profile, zero leaked rows).
3. **SQLite WAL, `busy_timeout = 5000`, & Foreign-Key Enforcement (`son-memory`, `son-workflow`, `son-automation`, `son-runtime`):**
   - Verified `PRAGMA foreign_keys = ON`, `PRAGMA journal_mode = WAL`, `PRAGMA busy_timeout = 5000`, and `ON CONFLICT(fact) DO UPDATE` across conversation/fact/goal operations (`structured.rs` & `goals.rs`).
4. **Profile Export, Import & Deletion (`v5_platform_scenarios`):**
   - Tested clean export/import roundtrip without corrupting existing profiles and non-destructive V4.6 -> V5/V6 database migration.
