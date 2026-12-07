# SON V5.0 Architecture

SON V5.0 transforms SON from a single-user local assistant into a customizable, multi-profile, provider-agnostic personal AI agent platform.

## High-Level Architecture
1. **Rust Control Plane & Core (`crates/`)**:
   - `son-profiles`: Multi-profile registry (`ProfileManager`), immutable `profile_id` / `owner_id`, customizable `AssistantIdentity`, `PersonalityProfile`, `CommunicationStyle`, `VoicePreferences`, layered `PromptBuilder`, and V4.6 -> V5.0 migration (`run_v46_to_v5_migration_if_needed`).
   - `son-providers`: Unified `AIProvider` trait, concrete adapters (`OllamaProviderAdapter`, `OpenAiCompatibleAdapter`, `AnthropicAdapter`, `GeminiAdapter`), DPAPI-backed `ProviderRouter`, per-`TaskRole` routing, explicit-only fallback, `UsageTracker` budget limits, and verifiable pricing catalog.
   - `son-connectors`: OAuth 2.0 PKCE (`OAuthFlowManager`), DPAPI token storage, real `GitHubClient` and `GoogleCalendarClient` registered as `conn.*` tools in `DefensiveToolRegistry` under `SecurityPolicyEngine`.
   - `son-windows`: Win32 DPAPI (`CryptProtectData` / `CryptUnprotectData`) per-profile vault (`DpapiSecretVault`), UIA, audio, and sandboxing.
   - `son-core`: `SonOrchestrator` + `V5PlatformController` managing isolated `ProfileRuntimeState` (`MemoryManager`, `ProviderRouter`, `ConnectorManager`, `SkillsManager`) and routing `process_request` via `PromptBuilder` + `ProviderRouter`.
   - `son-ipc`: Authenticated Named Pipe, WebSocket, and HTTP transports routing `profile.*`, `onboarding.*`, `privacy.*`, `provider.*`, `usage.*`, `connector.*`, `skill.*`, and `memory.*` actions (`v5_handlers.rs`).
2. **.NET 8 WPF Desktop (`SON.Desktop/`)**:
   - Fluent Dark/Light themed shell with dynamic profile/assistant branding, 8-step Onboarding Wizard (`OnboardingView`), `AssistantIdentityView`, `ProvidersView`, `ConnectorsView`, `PrivacyPermissionsView`, `SkillsView`, updated `HomeView`, `ChatView` (AgentMode + CloudPrivacyConfirmation), and `MemoryView` (edit/clear/persistence controls).
3. **Optional Managed Python AI Runtime (`son-python-runtime` + `python/`)**:
   - Preserves V4.7 `uv`-managed isolated Python workers (`WinJobObject` contained) alongside declarative `SKILL.md` skills.
