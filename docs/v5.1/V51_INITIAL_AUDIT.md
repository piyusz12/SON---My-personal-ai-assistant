# SON V5.1 Initial Repository Audit (`V51_INITIAL_AUDIT.md`)

**Date:** 2026-12-08  
**Branch:** `rustification` (`8d1a18b`)  
**Baseline Baseline Verification Status (prior commit `8d1a18b`):**
- Rust workspace: 123 unit/integration tests across 66 test suites (`cargo test --workspace`)
- `.NET 8 WPF`: 64 unit/UI tests (`SON.Desktop.Tests`)
- Python runtime (`uv`): `ruff` clean, 8 `pytest` worker tests
- Local Ollama service: Up on `127.0.0.1:11434` (`9` local models discovered)
- Cloud test env vars (`SON_TEST_OPENAI_API_KEY`, `SON_TEST_ANTHROPIC_API_KEY`, `SON_TEST_GEMINI_API_KEY`): Not set (`False`)

---

## 1. Audited Findings Across V5.0 Architecture vs V5.1 Requirements

### Phase 1 — Provider Streaming & End-to-End Cancellation
- **Current V5.0 Implementation:**
  - `son_providers::adapters`: `OpenAiCompatibleAdapter::stream`, `AnthropicAdapter::stream`, and `GeminiAdapter::stream` invoke `self.generate(req, cancel)` (blocking full-response buffering) and emit a single `StreamDelta { done: true }` after completion. Only `OllamaProviderAdapter` wraps incremental chat streaming, yet still buffers into `Vec<StreamDelta>`.
  - `son_providers::provider::AIProvider::stream` returns a completed `(UnifiedChatResponse, Vec<StreamDelta>)` future rather than streaming deltas over an asynchronous channel (`tokio::sync::mpsc::Sender<StreamEvent>`).
  - `son-ipc` / `son-core` / `SON.Desktop`: `ChatViewModel.SendMessageAsync` calls synchronous request/response `SendChatV5Async` (`chat_send`). Pressing Stop cancels the client-side `CancellationTokenSource` cleanly locally, **but** no end-to-end backend request cancellation RPC (`chat_stream_cancel`) or live delta streaming pipe/SSE/WS channel updates `ChatView` token-by-token during generation.
- **V5.1 Hardening Required:**
  1. Typed `StreamEvent` model (`Start`, `TextDelta`, `ToolCallStart`, `ToolCallDelta`, `ToolCallComplete`, `Usage`, `FinishReason`, `Error`, `Done`) plus dedicated chunked SSE parser handling CRLF/LF, TCP/UTF-8 split boundaries, multi-line `data:` payloads, keep-alive comments (`: ...`), and malformed payloads.
  2. Real HTTP SSE streaming implementations in `OpenAiCompatibleAdapter`, `AnthropicAdapter`, `GeminiAdapter`, and `OllamaProviderAdapter`.
  3. Orchestrator cancellation registry keyed by `request_id` (`CancellationToken`), IPC streaming endpoint/actions (`chat_stream_start` / `chat_stream_poll` or HTTP SSE + Named Pipe chunk push / cancellation), and live WPF `ChatViewModel` delta rendering + active `StopGeneration` RPC abort.

### Phase 2 — Desktop Loopback OAuth 2.0 PKCE & Token Lifecycle
- **Current V5.0 Implementation (`crates/son-connectors/src/oauth.rs`, `SON.Desktop/ViewModels/ConnectorsViewModel.cs`):**
  - `begin_pkce` generates PKCE `code_verifier`, `S256` challenge, and CSPRNG state, then `ConnectorsViewModel` launches browser targeting hardcoded `"http://127.0.0.1:49210/oauth/callback"` and asks the user to manually copy/paste the authorization code back into WPF. No loopback TCP listener actually binds `127.0.0.1:<ephemeral_port>`!
  - `load_token` fails cleanly when `expires_at_epoch` has passed instead of attempting automatic `refresh_token` rotation behind a concurrency guard (`tokio::sync::Mutex`).
  - `disconnect` removes DPAPI token locally, without best-effort upstream revocation when endpoint supports it.
- **V5.1 Hardening Required:**
  1. Ephemeral loopback HTTP callback listener (`127.0.0.1:0` -> `http://127.0.0.1:<port>/oauth/callback`) with exact redirect URI matching, single-use PKCE state consumption, timeout expiry, and clean browser confirmation HTML response.
  2. Concurrent-safe automatic token refresh & refresh-token rotation + explicit re-auth detection + revocation helper.
  3. Seamless browser-first Connect / Reconnect / Disconnect UX in `ConnectorsView` & `ConnectorsViewModel` while keeping manual code fallback available if needed.

### Phase 3 — Tiered Provider Test Separation
- **Current V5.0 Status:** Unit tests exist in `son-providers`; HTTP mock SSE edge-case tests and opt-in live vendor test suites (`SON_TEST_OPENAI_API_KEY`, `SON_TEST_ANTHROPIC_API_KEY`, `SON_TEST_GEMINI_API_KEY`, `SON_TEST_OLLAMA_URL`) are missing or incomplete.
- **V5.1 Hardening Required:** Strict separation into Unit (Tier A), Mock HTTP `axum` (Tier B), and `#[ignore]` / env-gated Live Provider Integration tests (Tier C) reporting `SKIPPED` cleanly when credentials/endpoints are absent.

### Phase 4 — Connector Action Security, Approval Binding & Idempotency
- **Current V5.0 Implementation (`crates/son-connectors/`, `crates/son-security/src/approval.rs`):**
  - `ApprovalManager` binds HMAC-SHA256 single-use tickets to `(approval_id, tool_name, args_hash, user_id, session_id)` — **but** connector mutating actions (`conn.github.create_issue`, `conn.google_calendar.create_event`) execute directly from `ConnectorManager::execute_connector_action` when `!read_only` without verifying an active bound approval ticket that also pins `(profile_id, connector_id, account_label, action, target)`!
  - No durable/local execution ledger prevents duplicate issue/event creation on retries or timeout ambiguity (`uncertain` status), and reads lack retry/429 backoff + pagination helpers.
- **V5.1 Hardening Required:** Exact profile/connector/account/target/args-bound approval verification, WPF pre-execution parameter preview before approval, local idempotency/execution ledger, safe read retry/backoff with jitter, never auto-retrying uncertain non-idempotent writes.

### Phase 5 — Python Runtime End-to-End Proof
- **Current V5.0 Implementation (`crates/son-python-runtime/`, `python/workers/`):**
  - `PythonRuntimeManager` implements clean env isolation, `WinJobObject` containment, manifest schema checks (`allow_arbitrary_code = false`), and diagnostic inspection (`ModelsView.xaml` -> Start/Stop/Inspect).
  - Need full E2E verification & security/runtime test proving WPF -> IPC -> Rust Orchestrator -> `SecurityPolicyEngine` -> `PythonRuntimeManager` -> `document_worker` / `ai_ml_worker` -> Schema validation -> Audit -> WPF result rendering (e.g. from `FilesView` / `ChatView` / `ModelsView`).

### Phase 6 — Multi-Profile Data & Security Isolation Audit
- **Current V5.0 Findings:**
  - `V5PlatformController` cleanly isolates `MemoryManager`, `ProviderRouter`, `ConnectorManager`, `SkillsManager`, and `DpapiSecretVault` per `profile_id` under `profiles/<id>/`.
  - **Gaps Found to Harden:**
    1. `WorkflowEngine` (`son_workflows.db`), `AutomationEngine` (`son_automations.db`), and `SecurityAuditLogger` (`security_audit.jsonl`) currently open at `config.paths` (shared across profiles rather than partitioned or strictly profile-tagged/scoped per active runtime profile!).
    2. Must verify `ChatViewModel` conversation persistence (`conversations.json`), search/vector stores, budgets, skills, exports/imports, and profile deletion/purge isolate per profile and reject any untrusted `profile_id` injection from prompts/IPC payloads.

### Phase 7 & Phase 8 — Privacy, Network Boundaries, Budgets & Circuit Breakers
- **Current V5.0 Status:**
  - `PrivacySettings` + `OperatingMode` (`LocalOnly`, `Hybrid`, `CloudPowered`) + `BudgetTracker` + `CircuitBreakerRegistry` exist in `son-profiles` and `son-providers`.
  - Must audit and harden `CloudPrivacyPreview` accuracy, PII redaction without breaking structured tool JSON arguments, strict `LocalOnly` zero-cloud-call enforcement, request/session/daily/monthly budget limits, atomic budget reservation/recording under concurrency, and retry/circuit-breaker trip & half-open recovery.

### Phase 9 — Migration, Packaging & Installer Verification
- **Current V5.0 Status (`installer/SON_V5.iss`, `scripts/package-v5.ps1`, `crates/son-profiles/src/migration.rs`):**
  - Version currently set to `"5.0.0"`; installer preserves `%LOCALAPPDATA%\SON` across install/uninstall; SBOM honestly notes `unsigned (dev release build)`.
  - Must harden corrupt/interrupted migration tests, V5.0 -> V5.1 non-destructive upgrade tests, update installer & packaging metadata cleanly to `5.1.0`, and verify generated installer/portable ZIP/checksums/SBOM without altering V3 artifacts.

---

## 2. Execution Plan & Step Sequence
1. Phase 1: Real-time SSE streaming + Orchestrator/IPC streaming & cancellation + WPF live ChatView updates + tests.
2. Phase 2 & 4: Desktop loopback OAuth PKCE listener + auto refresh/rotation + connector bound approvals, idempotency ledger, retries/pagination + WPF ConnectorsView enhancements.
3. Phase 5: Python worker manifest/protocol verification + WPF -> Rust -> Policy -> Python -> WPF E2E flow + tests.
4. Phase 6, 7 & 8: Profile-scoped workflows/routines/audit/conversations/exports + privacy/redaction + budget/circuit-breaker hardening + exhaustive tests.
5. Phase 3 & 9: Live provider test harness + V5.1 migration/packaging/installer/SBOM verification.
6. Phase 10: Complete documentation (`docs/v5.1/*.md`), full regression/performance run, and 15-section Final Report.
