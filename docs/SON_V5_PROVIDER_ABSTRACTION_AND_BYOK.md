# SON V5.0 Provider Abstraction & BYOK Keys

Implemented in [`crates/son-providers`](../crates/son-providers/src/lib.rs).

## Unified `AIProvider` Contract
Every adapter implements:
- `list_models`, `get_model_info`
- `generate`, `stream`, `generate_structured`, `run_tool_exchange`, `embed`, `check_health`

## Supported Adapters
- `OllamaProviderAdapter` (`son-models::OllamaClient`)
- `OpenAiCompatibleAdapter` (handles `OpenAi`, `OpenAiCompatibleLocal` such as LM Studio / vLLM, and `GenericOpenAiCompatible`)
- `AnthropicAdapter` (`x-api-key` + `anthropic-version: 2023-06-01`)
- `GeminiAdapter` (`x-goog-api-key` header)

## BYOK Credential Security & Routing
- Plaintext keys are submitted over authenticated IPC (`provider.upsert` / `provider.set_key`) and stored immediately inside `DpapiSecretVault` under `provider:<provider_id>:api_key`.
- Keys are scrubbed from WPF ViewModel properties right after save (`EditApiKey = string.Empty`), never written into `providers.json`, and never echoed back by `provider.list`.
- Per-`TaskRole` routing maps `DefaultChat`, `Coding`, `Planning`, `Vision`, `Embedding`, `Summarization`, and `FastResponse` cleanly.
- Daily USD budget, monthly USD budget, and daily token limits enforce fail-closed `ProviderError::BudgetExceeded` before issuing HTTP calls.
