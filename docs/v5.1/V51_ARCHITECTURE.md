# SON V5.1 Platform Architecture (`V51_ARCHITECTURE.md`)

**Milestone:** SON V5.1 — Production Provider Integration & Platform Hardening  
**Date:** 2026-12-08  
**Branch:** `rustification`  

---

## 1. Polyglot Architecture & Component Ownership

| Layer | Technology | Core Responsibilities | Primary Entry Points |
|---|---|---|---|
| **Core Platform & Orchestration** | Rust (`.exe` / workspace crates) | Multi-profile state, AI provider routing & SSE streaming, cancellation registry, OAuth 2.0 PKCE + token lifecycle, DPAPI secrets, `SecurityPolicyEngine`, `ApprovalManager`, `ExecutionRouter`, Named Pipe IPC, SQLite memory & audit | [`apps/son-backend/src/main.rs`](file:///C:/AI/SON/apps/son-backend/src/main.rs), [`crates/son-core/src/orchestrator.rs`](file:///C:/AI/SON/crates/son-core/src/orchestrator.rs), [`crates/son-core/src/v5_platform.rs`](file:///C:/AI/SON/crates/son-core/src/v5_platform.rs) |
| **Desktop Presentation** | C# / `.NET 8` WPF (`SON.Desktop`) | Windows desktop UX, onboarding & persona editor, streaming chat UI, loopback OAuth UX, connector approval prompts, file extraction UI, per-profile conversation storage | [`SON.Desktop/App.xaml.cs`](file:///C:/AI/SON/SON.Desktop/App.xaml.cs), [`SON.Desktop/Services/NamedPipeIpcClient.cs`](file:///C:/AI/SON/SON.Desktop/Services/NamedPipeIpcClient.cs), [`SON.Desktop/ViewModels/ChatViewModel.cs`](file:///C:/AI/SON/SON.Desktop/ViewModels/ChatViewModel.cs) |
| **Sandboxed AI/ML Workers** | Python (`python/.venv` + `uv`) | Manifest-locked document & AI/ML workers executed inside Windows Job Objects with stripped parent env and schema-validated framed stdio IPC | [`crates/son-python-runtime/src/manager.rs`](file:///C:/AI/SON/crates/son-python-runtime/src/manager.rs), [`python/workers/document_worker/worker_manifest.json`](file:///C:/AI/SON/python/workers/document_worker/worker_manifest.json) |
| **Packaging & Installer** | PowerShell + Inno Setup 6 | Release staging (`dist/SON-V5.1-Release`), SBOM generation, SHA-256 manifest, portable archive, and non-destructive upgrade installer | [`scripts/package-v5.ps1`](file:///C:/AI/SON/scripts/package-v5.ps1), [`installer/SON_V5.iss`](file:///C:/AI/SON/installer/SON_V5.iss) |

---

## 2. End-to-End Request & Security Data Flows

### 2.1 Streaming Chat & End-to-End Cancellation
1. WPF [`ChatViewModel`](file:///C:/AI/SON/SON.Desktop/ViewModels/ChatViewModel.cs) calls `NamedPipeIpcClient.SendChatV5StreamAsync`, invoking IPC action `chat_stream_start`.
2. [`ProtocolDispatcher`](file:///C:/AI/SON/crates/son-ipc/src/dispatcher.rs) delegates to `HostAgent::start_streaming_request`, validating `InterfaceRequest` and binding `SecurityContext`.
3. [`SonOrchestrator::process_request_with_stream`](file:///C:/AI/SON/crates/son-core/src/orchestrator.rs) builds the active profile's five-layer prompt, attaches an active `CancellationToken` (`active_cancels`), and calls `ProviderRouter::stream_execute`.
4. [`ProviderRouter`](file:///C:/AI/SON/crates/son-providers/src/router.rs) verifies `OperatingMode`, `PrivacySettings`, `CloudPrivacyPreview` confirmation, untruncated PII redaction (`scrub_context_untruncated` / `scrub_json_value`), request/session/daily/monthly budgets, and circuit breaker state before opening a real HTTP SSE stream (`SseParser::feed_bytes`) across OpenAI-compatible, Anthropic, Gemini (`:streamGenerateContent?alt=sse`), or Ollama adapters.
5. Incremental `ChatStreamWireEvent` updates (`start`, `delta`, `tool_call_*`, `usage`, `done`, `error`) wake `chat_stream_next` via `tokio::sync::Notify` and stream straight to the UI; pressing **Stop** fires `chat_stream_cancel` over the Named Pipe, aborting the upstream HTTP request immediately.

### 2.2 Desktop Loopback OAuth & Bound Connector Execution
1. [`OAuthFlowManager::begin_loopback_pkce`](file:///C:/AI/SON/crates/son-connectors/src/oauth.rs) binds `127.0.0.1:0` and constructs S256 PKCE + CSPRNG state tied to `http://127.0.0.1:<port>/oauth/callback`.
2. Tokens are stored per profile inside Windows DPAPI (`credentials.dpapi`) and refreshed atomically under a single-flight `tokio::sync::Mutex` with rotation persistence and upstream revocation on disconnect.
3. Mutating connector tools (`conn.github.create_issue`, `conn.google_calendar.create_event`) declare `RiskTier::High` and are enforced through [`SecurityPolicyEngine`](file:///C:/AI/SON/crates/son-security/src/policy_engine.rs) + HMAC-SHA256 bound approvals (`_bound_profile_id`, `_bound_connector_id`, `_bound_account_label`) and recorded inside `execution_ledger.json` (`ConnectorExecutionLedger`) to prevent replay or uncertain duplicate creation.

### 2.3 Profile Isolation & Managed Python Runtime
1. All profile state resides under `profiles/<id>/` (`profile.json` + `.bak`, `credentials.dpapi`, `memory/`, `providers/`, `connectors/`, `skills/`, `conversations.json`), guarded by [`is_safe_profile_id`](file:///C:/AI/SON/crates/son-profiles/src/profile.rs) and `ProfileManager::authorize_profile_access`.
2. [`python.worker.invoke`](file:///C:/AI/SON/crates/son-ipc/src/python_handlers.rs) routes requests through `ExecutionRouter::route` and `SecurityPolicyEngine`, then launches Python workers inside Windows Job Objects (`WinJobObject`) via `PythonRuntimeManager`.
