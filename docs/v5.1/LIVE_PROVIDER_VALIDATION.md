# SON V5.1 Tiered Provider Validation Report (`LIVE_PROVIDER_VALIDATION.md`)

**Milestone:** SON V5.1 Phase 3  
**Status:** Verified Cleanly Across Tier A (Unit), Tier B (`axum` Mock HTTP), and Configured Tier C Local Endpoint

---

## 1. Test Tier Separation

| Tier | Scope | Execution Path | Condition |
|---|---|---|---|
| **Tier A (Unit)** | SSE framing (`\r\n`, split UTF-8, comments, EOF), DPAPI/cost formulas | `son-providers::sse::tests` | Always runs offline |
| **Tier B (Mock HTTP)** | OpenAI/Anthropic/Gemini SSE streaming, tool call deltas, mid-stream cancel, malformed SSE, budgets, circuit breakers | `son-providers::tests::tier_b_*` (`127.0.0.1` `axum`) | Always runs locally, zero cost |
| **Tier C (Live Opt-In)** | Live vendor & local Ollama endpoints | `crates/son-providers/tests/live_providers.rs` | Env-gated (`SON_TEST_*`) |

---

## 2. Observed Tier C Results (2026-12-08)

| Provider Target | Status | Observed Evidence |
|---|---|---|
| Local Ollama (`http://127.0.0.1:11434`) | **PASS** | `LIVE_PASS ollama model=qwen3-vl:8b ttft_ms=16546.7 total_ms=16583.4 deltas=1` |
| OpenAI (`SON_TEST_OPENAI_API_KEY`) | **SKIPPED** | `SON_TEST_OPENAI_API_KEY` not configured |
| Anthropic (`SON_TEST_ANTHROPIC_API_KEY`) | **SKIPPED** | `SON_TEST_ANTHROPIC_API_KEY` not configured |
| Gemini (`SON_TEST_GEMINI_API_KEY`) | **SKIPPED** | `SON_TEST_GEMINI_API_KEY` not configured |

> **Honesty Guarantee:** Cloud provider live integration tests are explicitly reported as `SKIPPED` above and are never counted toward live vendor verification without real credentials.
