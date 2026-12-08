# Milestone 6 — Connector Ecosystem & Scoped Trust (`M6_CONNECTOR_PLATFORM`)

**Status:** Complete & Verified  
**Primary Crates:** `son-connectors`, `son-execution`, `son-ipc`

## Delivered Capabilities

1. **Connector Manifests & 3-Tier Scoped Trust ([provider.rs](file:///C:/AI/SON/crates/son-connectors/src/provider.rs), [manager.rs](file:///C:/AI/SON/crates/son-connectors/src/manager.rs))**
   - Added `ConnectorProvider` contract, `ConnectorManifest` registry (`builtin_manifests()`), and `ConnectorPermissionTier` (`ReadOnly`, `AskEveryTime`, `AllowSpecificActions`).
   - Persisted `permission_tier` and `allowed_operations` in per-profile `ConnectorConfig` with `set_permission_policy`.

2. **5 New Official API Clients ([gmail.rs](file:///C:/AI/SON/crates/son-connectors/src/gmail.rs), [google_drive.rs](file:///C:/AI/SON/crates/son-connectors/src/google_drive.rs), [microsoft_graph.rs](file:///C:/AI/SON/crates/son-connectors/src/microsoft_graph.rs), [slack.rs](file:///C:/AI/SON/crates/son-connectors/src/slack.rs), [notion.rs](file:///C:/AI/SON/crates/son-connectors/src/notion.rs))**
   - Implemented Gmail, Google Drive, Microsoft Graph (Mail/Calendar/OneDrive), Slack, and Notion clients over shared `ConnectorHttpHelper` with retry, timeouts, and secret redaction.

3. **Approval ID Propagation & IPC Actions ([executor.rs](file:///C:/AI/SON/crates/son-execution/src/executor.rs), [v5_handlers.rs](file:///C:/AI/SON/crates/son-ipc/src/v5_handlers.rs))**
   - Forwarded `ActionExecutor`'s verified `decision.approval_id` through `register_tools` to `invoke_operation_with_approval`.
   - Added `connector.manifests` and `connector.set_permission_policy` IPC actions.

## Verification

- Verified with local `axum` mock integration tests (`v6_connectors_gmail_drive_msgraph_slack_notion_and_three_tier_trust`) + full `son-connectors`, `son-execution`, `son-ipc` tests and strict Clippy `-D warnings`.
