//! External service connectors with OAuth 2.0 PKCE + Windows DPAPI token isolation (`SON V5.0 Phase 4`).
//!
//! Includes verified clients for:
//! - GitHub REST API (`conn.github.list_repos`, `conn.github.list_issues`, `conn.github.create_issue`)
//! - Google Calendar API v3 (`conn.google_calendar.list_calendars`, `conn.google_calendar.list_events`, `conn.google_calendar.create_event`)

pub mod github;
pub mod google_calendar;
pub mod manager;
pub mod oauth;

pub use github::GitHubClient;
pub use google_calendar::GoogleCalendarClient;
pub use manager::{ConnectorConfig, ConnectorKind, ConnectorManager, ConnectorSummary};
pub use oauth::{
    connector_secret_key, store_token_set, ConnectorError, OAuthFlowManager, OAuthPkceRequest,
    OAuthTokenSet,
};

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use axum::{
        extract::State,
        http::{HeaderMap, StatusCode},
        routing::{get, post},
        Form, Json, Router,
    };
    use serde_json::{json, Value};
    use son_tools::DefensiveToolRegistry;
    use son_windows::DpapiSecretVault;
    use std::collections::HashMap;
    use std::sync::Arc;
    use tokio::net::TcpListener;

    #[derive(Clone, Default)]
    struct MockApiState {
        last_verifier: Arc<parking_lot::Mutex<Option<String>>>,
        last_auth_header: Arc<parking_lot::Mutex<Option<String>>>,
    }

    async fn spawn_mock_connector_apis(st: MockApiState) -> String {
        let app = Router::new()
            .route(
                "/oauth/token",
                post(
                    |State(s): State<MockApiState>, Form(form): Form<HashMap<String, String>>| async move {
                        *s.last_verifier.lock() = form.get("code_verifier").cloned();
                        Json(json!({
                            "access_token": "oauth_tok_secret_xyz",
                            "refresh_token": "oauth_ref_secret_abc",
                            "token_type": "Bearer",
                            "scope": "repo read:user",
                            "expires_in": 3600
                        }))
                    },
                ),
            )
            .route(
                "/gh/user",
                get(|State(s): State<MockApiState>, headers: HeaderMap| async move {
                    *s.last_auth_header.lock() = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string);
                    Json(json!({ "login": "alice-dev", "name": "Alice" }))
                }),
            )
            .route(
                "/gh/user/repos",
                get(|| async {
                    Json(json!([{ "full_name": "alice-dev/son-test", "private": false }]))
                }),
            )
            .route(
                "/gh/repos/{owner}/{repo}/issues",
                post(|Json(body): Json<Value>| async move {
                    (
                        StatusCode::CREATED,
                        Json(json!({
                            "number": 42,
                            "title": body.get("title").cloned().unwrap_or(Value::Null),
                            "state": "open"
                        })),
                    )
                }),
            )
            .route(
                "/gcal/users/me/calendarList",
                get(|| async {
                    Json(json!({
                        "items": [{ "id": "primary", "summary": "Personal", "primary": true }]
                    }))
                }),
            )
            .route(
                "/gcal/calendars/{cal}/events",
                get(|| async {
                    Json(json!({
                        "items": [{ "id": "evt_1", "summary": "Standup", "status": "confirmed" }]
                    }))
                })
                .post(|Json(body): Json<Value>| async move {
                    (
                        StatusCode::OK,
                        Json(json!({ "id": "evt_2", "summary": body.get("summary").cloned().unwrap_or(Value::Null) })),
                    )
                }),
            )
            .with_state(st);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn oauth_pkce_dpapi_github_calendar_read_only_and_disconnect() {
        let dir = tempfile::tempdir().unwrap();
        let profile_root = dir.path();
        let vault = Arc::new(DpapiSecretVault::open(
            profile_root.join("vault.json"),
            "prof_conn_test",
        ));
        let state = MockApiState::default();
        let base = spawn_mock_connector_apis(state.clone()).await;

        let mgr = Arc::new(ConnectorManager::open(profile_root, Arc::clone(&vault)));
        let registry = DefensiveToolRegistry::new();
        mgr.register_tools(&registry);

        // Configure GitHub & Google Calendar to point to local mock server
        let mut gh_cfg = mgr.get_connector("github").unwrap();
        gh_cfg.base_url = format!("{base}/gh");
        gh_cfg.token_endpoint = format!("{base}/oauth/token");
        gh_cfg.client_id = "son-gh-client".to_string();
        gh_cfg.read_only = true;
        mgr.configure_connector(gh_cfg.clone()).unwrap();

        let mut gcal_cfg = mgr.get_connector("google_calendar").unwrap();
        gcal_cfg.base_url = format!("{base}/gcal");
        gcal_cfg.read_only = false;
        mgr.configure_connector(gcal_cfg).unwrap();

        // 1. OAuth PKCE flow verifies CSRF state + sends S256 verifier + persists DPAPI secret
        let pkce = mgr
            .begin_oauth_pkce("github", None, "http://127.0.0.1:54321/cb", None)
            .unwrap();
        assert!(pkce.authorize_url.contains("code_challenge_method=S256"));
        let summary = mgr
            .complete_oauth_exchange("github", None, "auth_code_123", &pkce.state)
            .await
            .unwrap();
        assert!(summary.connected);
        assert!(state.last_verifier.lock().is_some());

        // Plain connectors.json must NOT contain the OAuth token
        let raw_json =
            std::fs::read_to_string(profile_root.join("connectors/connectors.json")).unwrap();
        assert!(!raw_json.contains("oauth_tok_secret_xyz"));

        // 2. Test GitHub connection & list_repos tool
        let test_res = mgr.test_connector("github").await.unwrap();
        assert_eq!(
            test_res.get("account_label").and_then(|v| v.as_str()),
            Some("alice-dev")
        );
        assert_eq!(
            state.last_auth_header.lock().as_deref(),
            Some("Bearer oauth_tok_secret_xyz")
        );

        let repos_val = registry
            .dispatch("conn.github.list_repos", json!({ "per_page": 5 }))
            .await
            .unwrap();
        assert_eq!(
            repos_val
                .pointer("/data/repos/0/full_name")
                .and_then(|v| v.as_str()),
            Some("alice-dev/son-test")
        );

        // 3. Read-only mode denies create_issue cleanly!
        let ro_err = registry
            .dispatch(
                "conn.github.create_issue",
                json!({ "owner": "alice-dev", "repo": "son-test", "title": "Bug" }),
            )
            .await
            .unwrap_err();
        assert!(ro_err.to_string().contains("read-only"));

        // Enable write permission -> create_issue succeeds
        gh_cfg.read_only = false;
        gh_cfg.enabled = true;
        mgr.configure_connector(gh_cfg).unwrap();
        let created_issue = registry
            .dispatch(
                "conn.github.create_issue",
                json!({ "owner": "alice-dev", "repo": "son-test", "title": "Feature V5" }),
            )
            .await
            .unwrap();
        assert_eq!(
            created_issue
                .pointer("/data/number")
                .and_then(|v| v.as_i64()),
            Some(42)
        );

        // 4. Google Calendar personal token + list_events + create_event
        mgr.set_personal_token(
            "google_calendar",
            "gcal_tok_secret_999",
            None,
            Some("user@example.com".to_string()),
        )
        .unwrap();
        let events = registry
            .dispatch(
                "conn.google_calendar.list_events",
                json!({ "calendar_id": "primary" }),
            )
            .await
            .unwrap();
        assert_eq!(
            events
                .pointer("/data/events/0/summary")
                .and_then(|v| v.as_str()),
            Some("Standup")
        );

        // 5. Disconnecting revokes DPAPI token and disables further calls
        let after_disc = mgr.disconnect_connector("github").unwrap();
        assert!(!after_disc.connected);
        assert!(mgr.test_connector("github").await.is_err());
    }
}
