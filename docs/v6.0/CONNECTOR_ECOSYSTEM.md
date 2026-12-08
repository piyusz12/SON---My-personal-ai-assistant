# SON V6.0 Connector Ecosystem Architecture

## Declarative `ConnectorProvider` & Manifest Registry

`son-connectors::provider` ([provider.rs](file:///C:/AI/SON/crates/son-connectors/src/provider.rs)) introduces:
- **`ConnectorPermissionTier`**:
  - `ReadOnly` — permits read queries only; rejects all external mutations.
  - `AskEveryTime` — every write requires explicit operator approval (`approval_id` verified through `ActionExecutor` -> `ConnectorExecutionLedger`).
  - `AllowSpecificActions` — permits only an operator-whitelisted subset (`allowed_operations`) of write actions while still blocking unlisted mutations.
- **`ConnectorManifest` & `builtin_manifests()`**: drives tool schemas, default OAuth endpoints, scopes, and `DefensiveToolRegistry` registration cleanly without duplicating per-provider boilerplate.

---

## Supported Production Connectors (7 Providers)

| Connector | Tool Namespace | Read Operations | Approved Write Operations |
|---|---|---|---|
| **GitHub** | `conn.github.*` | `list_repos`, `list_issues` | `create_issue` |
| **Google Calendar** | `conn.google_calendar.*` | `list_calendars`, `list_events` | `create_event` |
| **Gmail** | `conn.gmail.*` | `list_messages`, `read_message` | `send_message` |
| **Google Drive** | `conn.google_drive.*` | `list_files`, `read_metadata` | `upload_text_file` |
| **Microsoft 365 (Graph)** | `conn.microsoft_graph.*` | `list_messages`, `list_events`, `list_drive_items` | `send_mail`, `create_event` |
| **Slack** | `conn.slack.*` | `list_channels`, `list_messages` | `post_message` |
| **Notion** | `conn.notion.*` | `search`, `get_page` | `create_page` |
