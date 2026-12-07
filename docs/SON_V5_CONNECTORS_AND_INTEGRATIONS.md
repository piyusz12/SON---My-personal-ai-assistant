# SON V5.0 Connectors & External Integrations

Implemented in [`crates/son-connectors`](../crates/son-connectors/src/lib.rs).

## Supported Real Connectors
1. **GitHub (`connector_id = "github"`, `GitHubClient`)**:
   - Tools: `conn.github.list_repos` (`RiskTier::Low`), `conn.github.list_issues` (`RiskTier::Low`), `conn.github.create_issue` (`RiskTier::Medium`, `requires_approval: true`).
2. **Google Calendar (`connector_id = "google_calendar"`, `GoogleCalendarClient`)**:
   - Tools: `conn.google_calendar.list_calendars` (`RiskTier::Low`), `conn.google_calendar.list_events` (`RiskTier::Low`), `conn.google_calendar.create_event` (`RiskTier::Medium`, `requires_approval: true`).

## Security & OAuth 2.0 PKCE Governance
- PKCE (`OAuthFlowManager::begin_pkce`) generates random CSRF `state` and SHA-256 `S256` code challenge pairs (`code_verifier` held only in RAM).
- Exchanged tokens and personal access tokens are persisted strictly inside the profile's `DpapiSecretVault` (`connector:<id>:oauth_token`). Plain `connectors.json` stores only non-secret configuration (`base_url`, `client_id`, `read_only`, `enabled`, `account_label`).
- Connectors default to `read_only = true`, denying mutating writes (`create_issue`, `create_event`) with `ConnectorError::ReadOnlyViolation` until explicitly allowed by the user.
- External responses are wrapped in `<untrusted_external_content>` via `son_security::wrap_untrusted_content`.
- Disconnecting wipes DPAPI credentials and disables the connector immediately.
