# SON V5.1 Privacy, Network Boundaries & Redaction Audit (`PRIVACY_AND_NETWORK_AUDIT.md`)

**Milestone:** SON V5.1 Phase 7  
**Status:** Audited, Hardened & Verified

---

## 1. Operating Mode & Privacy Policy Boundaries (`crates/son-providers/src/router.rs`)

- **`OperatingMode::LocalOnly`:** Enforced inside BOTH `ProviderRouter::execute` and `ProviderRouter::stream_execute`, plus `embed_with_routing`: rejects non-local endpoints BEFORE budget/network setup (`ProviderError::BlockedByLocalOnlyMode`), guaranteeing zero outbound AI HTTP traffic.
- **`OperatingMode::Hybrid` / `CloudPowered` + `PrivacySettings`:**
  - Enforces granular toggles: `allow_cloud_conversations`, `allow_cloud_files`, `allow_cloud_images`, `allow_cloud_memory`.
  - When `confirm_before_cloud: true` and `req.cloud_confirmed: false`, `ProviderRouter` halts with `CloudConfirmationRequired` returning an accurate `CloudPrivacyPreview` (`target_provider_id`, `target_provider_name`, `target_model`, attached memory/file/image summary, and redaction flag).
  - Explicit fallback never triggers silently on user policy blocks, budget caps, or after any streaming output delta has reached the UI.

---

## 2. Untruncated & Structure-Preserving Cloud Redaction Fix (`crates/son-telemetry/src/diagnostics.rs`)

- **Critical Bug Fixed:** In V5.0, `ProviderRouter` ran diagnostic `scrub_sensitive_text` on cloud-bound prompts/messages, which truncated strings above `512` chars (`MAX_DIAGNOSTIC_MESSAGE_CHARS`) and collapsed newlines!
- **V5.1 Replacement:**
  - `scrub_context_untruncated`: preserves arbitrary message lengths (>1,000+ chars), line breaks, and code indentation while redacting API keys (`sk-*`, `AIza*`, `ghp_*`, `e2b_*`), `Bearer <tok>`, PEM private key blocks, and sensitive `key=value` tokens.
  - `scrub_json_value`: recursively redacts sensitive string values and secret keys inside structured `role == "tool"` messages and `tool_calls[].arguments` without breaking JSON object keys or schemas.

---

## 3. Verified Test Evidence

- `son-providers::tests::tier_b_mock_http_streams_openai_anthropic_gemini_tools_utf8_and_cancel` (check #7 `LocalOnly` block + check #8 >1,200-char newline & JSON tool redaction preserving full content): **PASS**
- `son-providers::tests::providers_dpapi_privacy_routing_fallback_and_budget_enforcement`: **PASS**
