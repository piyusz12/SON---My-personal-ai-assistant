# SON V6.0 Provider & Routing Architecture

## Unified Provider Router (`son-providers`)

- Supports Local Ollama, OpenAI-Compatible Local (LM Studio / llama.cpp), OpenAI, Anthropic Claude, Google Gemini, and Generic OpenAI-Compatible cloud APIs.
- Each profile maintains its own non-secret `providers.json` configuration, `TaskRole` routing map (`DefaultChat`, `Coding`, `Planning`, `Vision`, `Embedding`, `Summarization`, `FastResponse`), explicit opt-in fallback policy, and Windows DPAPI-protected API keys (`credentials.dpapi`).
- Vision requests from `son-vision` now route cleanly through `ProviderRouter` (`TaskRole::Vision`) rather than bypassing profile privacy policies.
