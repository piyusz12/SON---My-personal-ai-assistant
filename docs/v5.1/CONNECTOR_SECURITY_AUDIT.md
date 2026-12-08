# SON V5.1 Connector Security & Idempotency Audit (`CONNECTOR_SECURITY_AUDIT.md`)

**Milestone:** SON V5.1 Phase 4  
**Status:** Implemented & Verified (`son-connectors` + `son-ipc`)

---

## 1. Security Vulnerabilities Identified & Fixed

1. **Missing `RiskTier::High` on Mutating Connector Tools:**
   - In V5.0, `conn.github.create_issue` and `conn.google_calendar.create_event` carried `requires_approval: true` alongside `RiskTier::Medium`, causing `SecurityPolicyEngine::evaluate_action` (`if risk != RiskTier::High`) to auto-approve writes without minting an approval ticket.
   - **V5.1 Fix:** Both mutating connector tools now declare `RiskTier::High`, and `ConnectorManager::allow_tools_in_policy` registers connector tools into `SecurityPolicyEngine` on orchestrator bootstrap and `connector.invoke`.
2. **Direct IPC Bypass via `connector.invoke`:**
   - In V5.0, `v5_handlers.rs` routed `connector.invoke` straight to `state.connectors.invoke_operation(...)` without consulting `SecurityPolicyEngine` / `ApprovalManager`.
   - **V5.1 Fix:** `connector.invoke` for mutating operations (`create_issue`, `create_event`) constructs bound context (`_bound_profile_id`, `_bound_connector_id`, `_bound_account_label`) inside arguments evaluated by `orch.policy.evaluate_action`, returns `PENDING_APPROVAL` with preview details if unapproved, returns `BLOCKED` if tampered/replayed `approval_id` fails HMAC verification, and records verified `approval_id` against the execution ledger.

---

## 2. Profile-Scoped Idempotency Ledger & Uncertain Failure Handling (`crates/son-connectors/src/ledger.rs`)

- Persists records at `profiles/<id>/connectors/execution_ledger.json` (bounded to 512 entries) keyed by SHA-256 over `(profile_id, connector_id, account_label, operation, target, canonical_args_hash, approval_id)` or caller `idempotency_key`.
- Prevents duplicate GitHub issues or Calendar events on identical retry/replay (`deduplicated: true` returning cached `Succeeded` output).
- Network timeouts and `5xx` ambiguity during mutating POST writes record `LedgerStatus::Uncertain` and **fail closed (`HTTP 409` / error)** on automatic retry so partial network responses never create duplicate remote objects.
- Safe GET reads (`list_repos_paged`, `list_issues_paged`, `list_events_paged`, `list_calendars`) implement bounded jittered retry on `429 Retry-After` and `5xx` errors plus pagination (`page`, `per_page`, `page_token`).

---

## 3. Verification Results

- `cargo test -p son-connectors`: **2 passed, 0 failed** (testing loopback OAuth, single-flight refresh, revocation, `RiskTier::High`, `429` retry + pagination, idempotent deduplication, and `503` uncertain-write retry blocking).
- `cargo test -p son-ipc --lib v5_handlers`: **1 passed, 0 failed** (`connector_invoke_requires_bound_approval_and_blocks_tampered_arguments`).
