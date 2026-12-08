# SON V5.1 Multi-Profile Data & Security Isolation Audit (`PROFILE_ISOLATION_AUDIT.md`)

**Milestone:** SON V5.1 Phase 6  
**Status:** Implemented & Verified (`son-profiles` + `son-ipc` + `SON.Desktop`)

---

## 1. Per-Profile Storage & Credential Boundaries

| Subsystem | Isolation Mechanism | Verified Behavior |
|---|---|---|
| Profiles & Identity | `profiles/<id>/profile.json` + atomic temp-write rename (`crates/son-profiles/src/store.rs`) | Independent identities, presets, operating modes |
| Credentials | `profiles/<id>/credentials.dpapi` scoped by `profile_id` | Profile B cannot list/decrypt Profile A DPAPI keys |
| Memory & Vectors | `profiles/<id>/memory/son_structured.db` + `son_vectors.db` (`ProfileRuntimeState`) | Profile switching swaps active memory manager cleanly |
| Providers & Budgets | `profiles/<id>/providers/providers.json` + `usage_ledger.json` | Separate routing & spend tracking per profile |
| Connectors & Ledger | `profiles/<id>/connectors/connectors.json` + `execution_ledger.json` | Separate OAuth tokens, scopes, & idempotency ledger |
| Skills | `profiles/<id>/skills/` | Profile-owned skills isolated from peer profiles |
| WPF Chat History | `profiles/<id>/conversations.json` (`ChatViewModel.SwitchProfileScope`) | Switching active assistant isolates sidebar conversations |

---

## 2. Vulnerabilities Closed in V5.1

1. **Untrusted `profile_id` Impersonation via IPC (`crates/son-ipc/src/v5_handlers.rs`):**
   - Previously `target_profile_id` honored any arbitrary `payload["profile_id"]` string.
   - Now `resolve_authorized_profile_id` checks `son_profiles::is_safe_profile_id` (blocking path traversal characters `..`, `/`, `\`) and enforces `ProfileManager::authorize_profile_access(&active, explicit)` rejecting cross-profile rename/update/export/privacy/memory tampering cleanly.
2. **Export Path Traversal Guard (`crates/son-profiles/src/store.rs`):**
   - `ProfileManager::export_profile` now rejects `ParentDir` (`..`) path traversal attempts cleanly.
3. **Profile Deletion Handle Cleanup (`crates/son-profiles/src/store.rs` & `v5_handlers.rs`):**
   - Evicts cached `V5PlatformController` handles before purging `DpapiSecretVault` and retrying brief Windows NTFS SQLite handle release so `profile.delete` removes `profiles/<id>/` cleanly without breaking surviving profiles.

---

## 3. Verified Test Evidence

- `son-ipc::v5_handlers::tests::v51_enforces_multi_profile_isolation_and_blocks_cross_profile_impersonation`: **PASS**
- `son-profiles::store::tests::multi_profile_creation_rename_isolation_migration_and_deletion`: **PASS**
- `SON.Desktop.Tests.V5PlatformUiTests.Test42_ChatViewModel_IsolatesConversationsPerProfile`: **PASS**
