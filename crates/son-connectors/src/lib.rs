//! External service connectors with OAuth 2.0 PKCE + Windows DPAPI token isolation (`SON V5.0 Phase 4`).
//!
//! Includes verified clients for:
//! - GitHub REST API (`conn.github.list_repos`, `conn.github.list_issues`, `conn.github.create_issue`)
//! - Google Calendar API v3 (`conn.google_calendar.list_calendars`, `conn.google_calendar.list_events`, `conn.google_calendar.create_event`)

pub mod github;
pub mod gmail;
pub mod google_calendar;
pub mod google_drive;
pub mod ledger;
pub mod manager;
pub mod microsoft_graph;
pub mod notion;
pub mod oauth;
pub mod provider;
pub mod slack;

pub use github::GitHubClient;
pub use gmail::GmailClient;
pub use google_calendar::GoogleCalendarClient;
pub use google_drive::GoogleDriveClient;
pub use ledger::{ConnectorExecutionLedger, ExecutionLedgerEntry, LedgerStatus};
pub use manager::{ConnectorConfig, ConnectorKind, ConnectorManager, ConnectorSummary};
pub use microsoft_graph::MicrosoftGraphClient;
pub use notion::NotionClient;
pub use oauth::{
    connector_secret_key, is_token_expired, store_token_set, ConnectorError, LoopbackOAuthStatus,
    OAuthFlowManager, OAuthPkceRequest, OAuthTokenSet,
};
pub use provider::{
    builtin_manifests, ConnectorHttpHelper, ConnectorManifest, ConnectorOperationSpec,
    ConnectorPermissionTier, ConnectorProvider,
};
pub use slack::SlackClient;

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

        // Enable write permission -> AskEveryTime fails closed without _approval_id, succeeds with approval
        gh_cfg.read_only = false;
        gh_cfg.enabled = true;
        mgr.configure_connector(gh_cfg).unwrap();
        let blocked_issue = registry
            .dispatch(
                "conn.github.create_issue",
                json!({ "owner": "alice-dev", "repo": "son-test", "title": "Feature V5" }),
            )
            .await;
        assert!(
            blocked_issue.is_err(),
            "AskEveryTime write operation without _approval_id must fail closed"
        );
        let created_issue = registry
            .dispatch(
                "conn.github.create_issue",
                json!({
                    "owner": "alice-dev",
                    "repo": "son-test",
                    "title": "Feature V5",
                    "_approval_id": "appr_v5_gh_1"
                }),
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

    #[tokio::test]
    async fn v51_loopback_oauth_refresh_rotation_revocation_idempotency_and_retries() {
        use axum::extract::Query;
        use serde::Deserialize;
        use std::collections::HashMap as StdMap;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        #[derive(Clone, Default)]
        struct V51Mock {
            token_refresh_calls: Arc<AtomicUsize>,
            revoked_tokens: Arc<parking_lot::Mutex<Vec<String>>>,
            repos_hits: Arc<AtomicUsize>,
            issues_created: Arc<AtomicUsize>,
            drop_next_create: Arc<AtomicBool>,
        }

        #[derive(Deserialize)]
        struct RevokeForm {
            token: String,
        }

        async fn token_ep(
            State(st): State<V51Mock>,
            Form(form): Form<StdMap<String, String>>,
        ) -> (StatusCode, Json<Value>) {
            match form.get("grant_type").map(String::as_str) {
                Some("authorization_code") => (
                    StatusCode::OK,
                    Json(json!({
                        "access_token": "tok_initial_1",
                        "refresh_token": "ref_initial_1",
                        "expires_in": 2,
                        "scope": "calendar.readonly calendar.events"
                    })),
                ),
                Some("refresh_token") => {
                    let count = st.token_refresh_calls.fetch_add(1, Ordering::SeqCst) + 1;
                    if form.get("refresh_token").map(String::as_str) == Some("ref_revoked") {
                        return (
                            StatusCode::BAD_REQUEST,
                            Json(json!({ "error": "invalid_grant" })),
                        );
                    }
                    (
                        StatusCode::OK,
                        Json(json!({
                            "access_token": format!("tok_refreshed_{count}"),
                            "refresh_token": format!("ref_rotated_{count}"),
                            "expires_in": 3600,
                            "scope": "calendar.readonly calendar.events"
                        })),
                    )
                }
                _ => (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "unsupported" })),
                ),
            }
        }

        async fn revoke_ep(State(st): State<V51Mock>, Form(form): Form<RevokeForm>) -> StatusCode {
            st.revoked_tokens.lock().push(form.token);
            StatusCode::OK
        }

        async fn list_repos_retry(
            State(st): State<V51Mock>,
            Query(q): Query<StdMap<String, String>>,
        ) -> (StatusCode, HeaderMap, Json<Value>) {
            let n = st.repos_hits.fetch_add(1, Ordering::SeqCst) + 1;
            if n == 1 {
                let mut h = HeaderMap::new();
                h.insert("retry-after", "0".parse().unwrap());
                return (
                    StatusCode::TOO_MANY_REQUESTS,
                    h,
                    Json(json!({ "message": "rate limited" })),
                );
            }
            (
                StatusCode::OK,
                HeaderMap::new(),
                Json(
                    json!([{ "full_name": format!("son/repo-p{}", q.get("page").map(String::as_str).unwrap_or("1")) }]),
                ),
            )
        }

        async fn create_issue_ep(
            State(st): State<V51Mock>,
            Json(body): Json<Value>,
        ) -> (StatusCode, Json<Value>) {
            if st.drop_next_create.swap(false, Ordering::SeqCst) {
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({ "message": "upstream gateway stalled" })),
                );
            }
            let num = st.issues_created.fetch_add(1, Ordering::SeqCst) + 100;
            (
                StatusCode::CREATED,
                Json(json!({ "number": num, "title": body["title"] })),
            )
        }

        async fn calendar_list_ep(headers: HeaderMap) -> (StatusCode, Json<Value>) {
            let auth = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            assert!(
                auth.contains("tok_refreshed_1") || auth.contains("tok_initial_1"),
                "expected valid/refreshed bearer token, got {auth}"
            );
            (
                StatusCode::OK,
                Json(json!({ "items": [{ "id": "user@v51.example", "summary": "Main" }] })),
            )
        }

        let st = V51Mock::default();
        let app = Router::new()
            .route("/oauth/token", post(token_ep))
            .route("/oauth/revoke", post(revoke_ep))
            .route("/gh/user/repos", get(list_repos_retry))
            .route("/gh/repos/{owner}/{repo}/issues", post(create_issue_ep))
            .route("/gcal/users/me/calendarList", get(calendar_list_ep))
            .with_state(st.clone());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let base = format!("http://{addr}");

        let td = tempfile::tempdir().unwrap();
        let profile_root = td.path().join("profiles").join("prof_v51");
        let vault = Arc::new(DpapiSecretVault::open(
            profile_root.join("vault.dpapi"),
            "prof_v51",
        ));
        let mgr = Arc::new(ConnectorManager::open(&profile_root, Arc::clone(&vault)));

        // High risk tier check for mutating tools
        let reg = DefensiveToolRegistry::new();
        mgr.register_tools(&reg);
        let issue_def = reg.get_definition("conn.github.create_issue").unwrap();
        let event_def = reg
            .get_definition("conn.google_calendar.create_event")
            .unwrap();
        assert_eq!(issue_def.risk_tier, son_security::policy::RiskTier::High);
        assert_eq!(event_def.risk_tier, son_security::policy::RiskTier::High);
        assert!(issue_def.requires_approval && event_def.requires_approval);

        // Configure Google Calendar against mock HTTP endpoints
        let mut gcal_cfg = mgr.get_connector("google_calendar").unwrap();
        gcal_cfg.base_url = format!("{base}/gcal");
        gcal_cfg.token_endpoint = format!("{base}/oauth/token");
        gcal_cfg.revocation_endpoint = Some(format!("{base}/oauth/revoke"));
        gcal_cfg.client_id = "desktop-gcal-client".to_string();
        mgr.configure_connector(gcal_cfg).unwrap();

        // 1. Ephemeral loopback OAuth listener binds free port cleanly + rejects CSRF + completes once
        let pkce = mgr
            .begin_loopback_oauth("google_calendar", Some("desktop-gcal-client"), None, 30)
            .await
            .unwrap();
        assert!(pkce.redirect_uri.starts_with("http://127.0.0.1:"));
        assert!(pkce.authorize_url.contains("code_challenge_method=S256"));

        let http = reqwest::Client::new();
        let bad_state = http
            .get(format!("{}?code=c1&state=wrong_state", pkce.redirect_uri))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_state.status().as_u16(), 400);

        let good_cb = http
            .get(format!(
                "{}?code=auth_code_ok&state={}",
                pkce.redirect_uri, pkce.state
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(good_cb.status().as_u16(), 200);
        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
        assert!(matches!(
            mgr.loopback_oauth_status(&pkce.session_id),
            LoopbackOAuthStatus::Completed { .. }
        ));

        // 2. Concurrent expiry -> single-flight automatic refresh & rotation (only 1 refresh POST!)
        let (r1, r2, r3) = tokio::join!(
            mgr.test_connector("google_calendar"),
            mgr.test_connector("google_calendar"),
            mgr.test_connector("google_calendar")
        );
        r1.unwrap();
        r2.unwrap();
        r3.unwrap();
        assert_eq!(st.token_refresh_calls.load(Ordering::SeqCst), 1);

        // 3. Upstream revocation on disconnect wipes DPAPI secret cleanly
        let disc = mgr
            .disconnect_connector_async("google_calendar")
            .await
            .unwrap();
        assert!(!disc.connected);
        assert_eq!(st.revoked_tokens.lock().len(), 1);
        assert_eq!(st.revoked_tokens.lock()[0], "ref_rotated_1");

        // 4. Safe GET retries on 429 + pagination, while mutating writes deduplicate + block uncertain retries
        let mut gh_cfg = mgr.get_connector("github").unwrap();
        gh_cfg.base_url = format!("{base}/gh");
        gh_cfg.read_only = false;
        gh_cfg.enabled = true;
        mgr.configure_connector(gh_cfg).unwrap();
        mgr.set_personal_token("github", "ghp_mock", None, Some("son-dev".to_string()))
            .unwrap();

        let repos_p2 = mgr
            .invoke_operation(
                "github",
                "list_repos",
                &json!({ "page": 2, "per_page": 10 }),
            )
            .await
            .unwrap();
        assert_eq!(repos_p2["data"]["page"], json!(2));
        assert_eq!(st.repos_hits.load(Ordering::SeqCst), 2);

        // Same approval + args invoked twice creates only 1 upstream GitHub issue!
        let args = json!({ "owner": "son", "repo": "core", "title": "Harden V5.1" });
        let first = mgr
            .invoke_operation_with_approval("github", "create_issue", &args, Some("appr_1"))
            .await
            .unwrap();
        assert_eq!(first["data"]["number"], json!(100));
        let second = mgr
            .invoke_operation_with_approval("github", "create_issue", &args, Some("appr_1"))
            .await
            .unwrap();
        assert_eq!(second["deduplicated"], json!(true));
        assert_eq!(st.issues_created.load(Ordering::SeqCst), 1);

        // Simulated 503 during write -> marks ledger Uncertain & blocks automatic retry!
        st.drop_next_create.store(true, Ordering::SeqCst);
        let unc_args = json!({ "owner": "son", "repo": "core", "title": "Uncertain Write" });
        let err1 = mgr
            .invoke_operation_with_approval("github", "create_issue", &unc_args, Some("appr_2"))
            .await
            .unwrap_err();
        assert!(matches!(err1, ConnectorError::ApiError { status: 503, .. }));
        let err_retry = mgr
            .invoke_operation_with_approval("github", "create_issue", &unc_args, Some("appr_2"))
            .await
            .unwrap_err();
        assert!(matches!(
            err_retry,
            ConnectorError::ApiError { status: 409, .. }
        ));
        assert_eq!(st.issues_created.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn v6_connectors_gmail_drive_msgraph_slack_notion_and_three_tier_trust() {
        let app = Router::new()
            .route(
                "/gmail/users/me/profile",
                get(|| async { Json(json!({ "emailAddress": "alice@gmail.com", "messagesTotal": 42 })) }),
            )
            .route(
                "/gmail/users/me/messages",
                get(|| async { Json(json!({ "messages": [{ "id": "m1", "threadId": "t1" }], "resultSizeEstimate": 1 })) }),
            )
            .route(
                "/gmail/users/me/messages/send",
                post(|| async { Json(json!({ "id": "sent_1", "threadId": "t1" })) }),
            )
            .route(
                "/drive/about",
                get(|| async { Json(json!({ "user": { "emailAddress": "alice@gmail.com" } })) }),
            )
            .route(
                "/drive/files",
                get(|| async { Json(json!({ "files": [{ "id": "f1", "name": "notes.txt" }] })) })
                    .post(|body: String| async move {
                        assert!(
                            body.contains("hello-multipart-drive"),
                            "expected Drive multipart upload body to contain actual content, got: {body}"
                        );
                        Json(json!({ "id": "f_new", "name": "report.txt" }))
                    }),
            )
            .route(
                "/msgraph/me/events",
                post(|| async { Json(json!({ "id": "evt_ms_1", "subject": "Architecture Review" })) }),
            )
            .route(
                "/msgraph/me",
                get(|| async { Json(json!({ "userPrincipalName": "alice@contoso.com" })) }),
            )
            .route(
                "/msgraph/me/messages",
                get(|| async { Json(json!({ "value": [{ "id": "msg_ms_1", "subject": "Hello" }] })) }),
            )
            .route(
                "/msgraph/me/sendMail",
                post(|| async { (StatusCode::ACCEPTED, "") }),
            )
            .route(
                "/slack/auth.test",
                post(|| async { Json(json!({ "ok": true, "user": "son_bot" })) }),
            )
            .route(
                "/slack/conversations.list",
                get(|| async { Json(json!({ "channels": [{ "id": "C1", "name": "general" }] })) }),
            )
            .route(
                "/slack/chat.postMessage",
                post(|Json(body): Json<Value>| async move {
                    if body.get("channel").and_then(|v| v.as_str()) == Some("BAD_CH") {
                        Json(json!({ "ok": false, "error": "channel_not_found" }))
                    } else {
                        Json(json!({ "ok": true, "channel": "C1", "ts": "1700.123" }))
                    }
                }),
            )
            .route(
                "/notion/users/me",
                get(|| async { Json(json!({ "name": "SON Workspace" })) }),
            )
            .route(
                "/notion/search",
                post(|| async { Json(json!({ "results": [{ "id": "page_1" }] })) }),
            )
            .route(
                "/notion/pages",
                post(|| async { Json(json!({ "id": "page_new", "url": "https://notion.so/page_new" })) }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let base = format!("http://{addr}");

        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(DpapiSecretVault::open(
            dir.path().join("vault.dpapi"),
            "prof_m6",
        ));
        let mgr = Arc::new(ConnectorManager::open(dir.path(), vault));
        let reg = DefensiveToolRegistry::new();
        mgr.register_tools(&reg);

        // Verify all 7 built-in connectors registered cleanly into DefensiveToolRegistry
        for expected_tool in [
            "conn.github.list_repos",
            "conn.gmail.send_message",
            "conn.google_drive.upload_text_file",
            "conn.microsoft_graph.send_mail",
            "conn.slack.post_message",
            "conn.notion.create_page",
        ] {
            assert!(
                reg.get_definition(expected_tool).is_some(),
                "missing registered connector tool {expected_tool}"
            );
        }

        for (cid, suffix) in [
            ("gmail", "/gmail"),
            ("google_drive", "/drive"),
            ("microsoft_graph", "/msgraph"),
            ("slack", "/slack"),
            ("notion", "/notion"),
        ] {
            let mut cfg = mgr.get_connector(cid).unwrap();
            cfg.base_url = format!("{base}{suffix}");
            cfg.enabled = true;
            mgr.configure_connector(cfg).unwrap();
            mgr.set_personal_token(cid, "tok_m6", None, Some(format!("{cid}_acct")))
                .unwrap();
            let health = mgr.test_connector(cid).await.unwrap();
            assert_eq!(health["connected"], json!(true));
        }

        // Tier 1: ReadOnly blocks Gmail send_message
        let ro_err = mgr
            .invoke_operation_with_approval(
                "gmail",
                "send_message",
                &json!({ "to": "bob@example.com", "subject": "Hi", "body": "Test" }),
                Some("appr_ro"),
            )
            .await
            .unwrap_err();
        assert!(matches!(ro_err, ConnectorError::ReadOnlyViolation(_)));

        // Tier 2: AllowSpecificActions allows only whitelisted write operations
        mgr.set_permission_policy(
            "microsoft_graph",
            ConnectorPermissionTier::AllowSpecificActions,
            vec!["send_mail".to_string()],
        )
        .unwrap();
        // Unlisted create_event blocked cleanly!
        let blocked_event = mgr
            .invoke_operation_with_approval(
                "microsoft_graph",
                "create_event",
                &json!({ "subject": "Sync", "start": "2026-12-10T10:00:00Z", "end": "2026-12-10T11:00:00Z" }),
                Some("appr_ev"),
            )
            .await
            .unwrap_err();
        assert!(matches!(blocked_event, ConnectorError::ReadOnlyViolation(_)));
        // Whitelisted send_mail succeeds with approval!
        let mail_res = mgr
            .invoke_operation_with_approval(
                "microsoft_graph",
                "send_mail",
                &json!({ "to": "team@contoso.com", "subject": "Status", "body": "Done" }),
                Some("appr_ms_1"),
            )
            .await
            .unwrap();
        assert!(mail_res["data"]["id"].as_str().is_some());

        // Tier 3: AskEveryTime enabled -> Slack post_message, Notion create_page, Drive upload_text_file succeed with approval
        mgr.set_permission_policy("slack", ConnectorPermissionTier::AskEveryTime, vec![])
            .unwrap();
        let sl = mgr
            .invoke_operation_with_approval(
                "slack",
                "post_message",
                &json!({ "channel": "C1", "text": "Hello team" }),
                Some("appr_slack_1"),
            )
            .await
            .unwrap();
        assert_eq!(sl["data"]["ts"], json!("1700.123"));

        mgr.set_permission_policy("notion", ConnectorPermissionTier::AskEveryTime, vec![])
            .unwrap();
        let nt = mgr
            .invoke_operation_with_approval(
                "notion",
                "create_page",
                &json!({ "parent_page_id": "p0", "title": "V6 Plan", "content": "Details" }),
                Some("appr_notion_1"),
            )
            .await
            .unwrap();
        assert_eq!(nt["data"]["page_id"], json!("page_new"));

        mgr.set_permission_policy("google_drive", ConnectorPermissionTier::AskEveryTime, vec![])
            .unwrap();
        let dr = mgr
            .invoke_operation_with_approval(
                "google_drive",
                "upload_text_file",
                &json!({ "name": "report.txt", "content": "hello-multipart-drive" }),
                Some("appr_drive_1"),
            )
            .await
            .unwrap();
        assert_eq!(dr["data"]["id"], json!("f_new"));

        // Regression checks: AskEveryTime refuses missing approval_id; Microsoft Graph create_event works with 'subject'; Slack ok:false returns Err
        let missing_appr = mgr
            .invoke_operation_with_approval(
                "slack",
                "post_message",
                &json!({ "channel": "C1", "text": "No approval" }),
                None,
            )
            .await
            .unwrap_err();
        assert!(matches!(missing_appr, ConnectorError::ReadOnlyViolation(_)));

        let slack_fail = mgr
            .invoke_operation_with_approval(
                "slack",
                "post_message",
                &json!({ "channel": "BAD_CH", "text": "Bad channel" }),
                Some("appr_slack_bad"),
            )
            .await
            .unwrap_err();
        assert!(matches!(slack_fail, ConnectorError::ApiError { status: 400, .. }));

        mgr.set_permission_policy("microsoft_graph", ConnectorPermissionTier::AskEveryTime, vec![])
            .unwrap();
        let ms_evt = mgr
            .invoke_operation_with_approval(
                "microsoft_graph",
                "create_event",
                &json!({ "subject": "Architecture Review", "start": "2026-12-10T10:00:00Z", "end": "2026-12-10T11:00:00Z" }),
                Some("appr_ms_evt_1"),
            )
            .await
            .unwrap();
        assert_eq!(ms_evt["data"]["id"], json!("evt_ms_1"));
    }
}
