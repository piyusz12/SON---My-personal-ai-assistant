# SON V5.0 Provider Compatibility Matrix

This document lists the AI providers, endpoint conventions, negotiated capabilities, authentication storage, and honest usage/cost accounting implemented in [`crates/son-providers`](../crates/son-providers/src/lib.rs).

| Provider Kind | Enum Variant | Local / Cloud | Default Base URL | Auth Header (DPAPI Vault Key) | Chat | Tools | Structured JSON | Streaming | Vision | Embeddings | Audio |
|---|---|---|---|---|---|---|---|---|---|---|---|
| Ollama | `ollama` | Local | `http://localhost:11434` | None required | Yes | Yes | Yes | Yes | Yes | Yes | No |
| OpenAI-Compatible Local (LM Studio / vLLM / llama.cpp) | `openai_compatible_local` | Local | `http://127.0.0.1:1234/v1` | Optional Bearer token | Yes | Yes | Yes | Yes | Yes | Yes | No |
| OpenAI | `openai` | Cloud | `https://api.openai.com/v1` | `Authorization: Bearer` (`provider:<id>:api_key`) | Yes | Yes | Yes | Yes | Yes | Yes | No |
| Anthropic Messages API | `anthropic` | Cloud | `https://api.anthropic.com/v1` | `x-api-key` + `anthropic-version: 2023-06-01` | Yes | Yes | Yes | Yes | Yes | No | No |
| Google Gemini API | `gemini` | Cloud | `https://generativelanguage.googleapis.com/v1beta` | `x-goog-api-key` | Yes | Yes | Yes | Yes | Yes | Yes | Yes |
| Generic OpenAI-Compatible | `generic_openai_compatible` | Auto (`localhost`/`127.0.0.1` = Local, else Cloud) | User-supplied | Optional Bearer token | Yes | Yes | Yes | Yes | Yes | Yes | No |

## Honest Usage & Cost Accounting Rules
1. Token usage (`input_tokens`, `output_tokens`, `cached_tokens`) is populated strictly from provider responses. When a provider omits usage fields, `usage_available` remains `false`.
2. Cost estimation (`estimated_cost_usd`) uses static reference pricing dated `2026-12-01` (`PRICING_CATALOG_UPDATED_AT`) strictly when BOTH usage counts and a matching model entry exist, and `0.0` for verified local inference. For unknown models or missing token counts, `estimated_cost_usd` remains `None` (never fabricated).
3. Operating Mode guarantees:
   - **Local Only (`local_only`)**: Blocks all non-local providers before constructing outbound HTTP calls.
   - **Cloud Powered (`cloud_powered`) / Hybrid (`hybrid`)**: Enforces per-profile `PrivacySettings` (`allow_cloud_conversations`, `allow_cloud_files`, `allow_cloud_images`, `allow_cloud_memory`, `redact_sensitive_context`, `confirm_before_cloud`) before transmission.
4. **Explicit Fallback Only**: Fallback from a failing primary provider to `fallback_provider_id` executes only when `allow_explicit_fallback = true` and the primary failure is fallback-eligible (policy blocks, budget exhaustion, and cancellations never trigger silent fallback).
