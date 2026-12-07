# SON V5.0 Local & Cloud Operating Modes

Defined by `OperatingMode` (`son-profiles`) and enforced inside `ProviderRouter::execute` (`son-providers`).

## Modes
1. **`local_only` (`Local Only`):**
   - Permits only local providers (`ProviderKind::Ollama`, `ProviderKind::OpenAiCompatibleLocal`, or `GenericOpenAiCompatible` bound to loopback hosts).
   - Blocks any non-local provider with `ProviderError::BlockedByLocalOnlyMode` BEFORE constructing HTTP requests. Verified by mock HTTP tests asserting `calls == 0`.
2. **`hybrid` (`Hybrid`):**
   - Defaults to configured local/task providers while allowing explicit cloud provider routing subject to `PrivacySettings`.
3. **`cloud_powered` (`Cloud`):**
   - Routes enabled cloud providers according to task role and primary selection, enforcing `PrivacySettings` consent flags, PII redaction (`redact_sensitive_context`), and optional `confirm_before_cloud` gating.

## Explicit-Only Fallback
- Fallback executes ONLY when `allow_explicit_fallback = true` AND a valid `fallback_provider_id` is configured AND the primary failure is fallback-eligible (`BlockedByLocalOnlyMode`, `BlockedByPrivacyPolicy`, `CloudConfirmationRequired`, `BudgetExceeded`, and `Cancelled` never trigger fallback).
- Responses set `fallback_used = true` when fallback runs so the user sees what actually answered.
