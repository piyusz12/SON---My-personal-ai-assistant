# SON V5.1 Budget, Cost & Circuit-Breaker Validation (`BUDGET_AND_RELIABILITY_VALIDATION.md`)

**Milestone:** SON V5.1 Phase 8  
**Status:** Implemented & Verified (`son-providers`)

---

## 1. Cost & Budget Controls (`crates/son-providers/src/usage.rs`, `types.rs`, `router.rs`)

- **Cumulative & Request Caps (`ProviderConfig` + `UsageTracker::check_request_budget`):**
  - Enforces **per-request** ceiling (`per_request_max_tokens`, checking both requested `max_tokens` AND approximate prompt token size BEFORE any network call).
  - Enforces **session** spend limit (`session_budget_usd`, accumulated in memory per session across requests).
  - Enforces **daily** (`daily_budget_usd`, `daily_token_limit`) and **monthly** (`monthly_budget_usd`) persistent budgets stored per profile at `profiles/<id>/providers/usage_ledger.json`.
- **Honest Usage & Pricing Policy:**
  - Local inference (`Ollama`, `OpenAiCompatibleLocal`) reports `$0.0000` (`Some(0.0)`).
  - Unknown models with no catalog pricing return `estimated_cost_usd = None` (never fabricated!).
  - Providers omitting token usage fields return `usage_available = false` with `None` counts rather than zeroing/guessing tokens.

---

## 2. Circuit Breakers & Failure-Injection Verification (`son-providers`)

- Every configured & dynamically upserted provider registers a dedicated `provider:<id>` entry in `CircuitBreakerRegistry` (`failure_threshold: 3`, `cooldown_ms: 15_000`, `half_open_max_probes: 2`).
- **Verified Failure-Injection Test (`tier_b_budgets_honest_pricing_and_circuit_breaker_recovery`):**
  - `per_request_max_tokens: Some(128)` blocks a `max_tokens: 500` request cleanly with `BudgetExceeded` and `0` outbound HTTP requests.
  - `session_budget_usd: Some(0.0001)` allows Call #1 (`$0.00045` computed accurately from `1000` input + `500` output tokens) and blocks Call #2 (`0` outbound HTTP requests).
  - Unknown model + missing usage keeps `usage_available == false` and `estimated_cost_usd == None`.
  - 3 consecutive injected HTTP `503` failures trip the breaker -> Call #4 returns `ProviderError::CircuitOpen` with `0` outbound HTTP attempts (no retry storm).
