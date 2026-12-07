# SON V5.0 Known Limitations

This document records verified gaps and environment boundaries honestly without omission:

1. **Connector Family Scope**: Real REST clients + OAuth 2.0 PKCE + DPAPI tokens are implemented and tested for **GitHub** (`github`) and **Google Calendar** (`google_calendar`). Additional connector adapters (Gmail, Notion, Slack, etc.) are not yet implemented.
2. **Live Cloud Provider Credentials**: OpenAI, Anthropic, and Gemini wire adapters, headers, request/response mappers, PII redaction, cost pricing, and DPAPI key retrieval are verified against local `axum` HTTP mock endpoints, not live vendor API keys (no live cloud keys are present on this offline-first machine).
3. **OAuth Loopback Redirect Listener**: `OAuthFlowManager::begin_pkce` generates S256 PKCE challenges, state CSRF tokens, and opens the consent URL in the user's browser, requiring pasting/passing the authorization code to `complete_oauth_exchange` rather than binding a background HTTP listener on the redirect port.
4. **Streaming Adapter Behavior**: `OllamaProviderAdapter::stream` streams NDJSON chunks incrementally via `OllamaClient::chat_stream`, whereas `OpenAiCompatibleAdapter::stream`, `AnthropicAdapter::stream`, and `GeminiAdapter::stream` currently wrap single-turn `generate` calls into final `StreamDelta` emissions (`done: true`).
5. **Authenticode Code Signing**: `SON-V5-Setup-x64.exe`, `SON.Desktop.exe`, and `son-backend.exe` are unsigned development release builds cleanly noted in `sbom_v5.json`.
6. **Hardware/Media Boundaries Inherited from V4.x**: Offline Hindi Whisper STT and `hi-IN` TTS remain unprovisioned unless model weights are supplied; physical camera capture remains hardware-gated unless explicitly enabled interactively.
