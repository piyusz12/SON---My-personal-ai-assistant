# SON V5.1 Desktop OAuth 2.0 PKCE & Token Lifecycle (`OAUTH_IMPLEMENTATION.md`)

**Milestone:** SON V5.1 Phase 2  
**Status:** Implemented & Verified (Mock OAuth Token/Revoke + Real Ephemeral TCP Loopback Listener + WPF Tests)

---

## 1. Ephemeral Loopback OAuth 2.0 PKCE Flow (`crates/son-connectors/src/oauth.rs`)

- `OAuthFlowManager::begin_loopback_pkce` binds an OS-assigned ephemeral loopback port via `TcpListener::bind("127.0.0.1:0")` and builds the exact callback URI `http://127.0.0.1:<port>/oauth/callback` BEFORE constructing the S256 PKCE `authorize_url`.
- Enforces:
  - CSPRNG `state` and 64-hex S256 `code_verifier` / `code_challenge`.
  - Bounded authorization session expiration (`expires_at_epoch`, default 180s).
  - Non-callback paths (e.g. `/favicon.ico`) receive HTTP `404` without aborting the active OAuth session.
  - CSRF `state` validation returns HTTP `400` with HTML-escaped error output cleanly.
  - **Single-use consumption:** the pending PKCE entry is removed atomically once matched so duplicate browser/script callbacks cannot replay the code exchange.
- `OAuthFlowManager::loopback_status(session_id)` reports `Waiting`, `Completed`, `Failed`, `Expired`, or `NotFound`.

---

## 2. Automatic Token Refresh, Rotation & Revocation

- `OAuthFlowManager::load_valid_token` checks token expiry with a `60s` safety skew (`REFRESH_SKEW_SECS`).
- When expired and a `refresh_token` is available, `refresh_access_token` acquires a per-connector `tokio::sync::Mutex` lock and performs **single-flight double-checked refresh** (`POST token_endpoint`, `grant_type=refresh_token`), persisting rotated `refresh_token` + updated `access_token` back into Windows DPAPI (`DpapiSecretVault`).
- HTTP `400`/`401` refresh rejections surface `reauth_required` cleanly via both `ConnectorError::OAuthError` and `ConnectorSummary.reauth_required`.
- `ConnectorManager::disconnect_connector_async` invokes best-effort upstream token revocation (`POST revocation_endpoint`, e.g., `https://oauth2.googleapis.com/revoke`) before unconditionally wiping the local DPAPI secret and clearing connector state.

---

## 3. WPF Desktop UX (`SON.Desktop`)

- `ConnectorsView.xaml` & `ConnectorsViewModel.cs` launch the user's default browser against the bound loopback `authorize_url`, display listening port & status feedback with a `Cancel Wait` button, poll `connector.oauth_status` until completion, and display connected account label, granted scopes, and UTC expiration timestamp cleanly while keeping manual code entry available for constrained setups.
- **Note on Live Cloud Consent:** Live GitHub / Google Cloud OAuth consent was NOT tested without developer OAuth Client IDs; all protocol mechanics (TCP loopback listener, CSRF, single-use state, concurrent refresh, token rotation, and revocation) are verified against real loopback sockets and mock HTTP token/revoke endpoints.
