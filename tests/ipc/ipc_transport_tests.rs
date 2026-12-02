#![allow(clippy::expect_used, clippy::unwrap_used)]

use reqwest::StatusCode;
use serde_json::json;
use son_config::SonConfig;
use son_core::{HostAgent, SonOrchestrator};
use son_ipc::{serve_http_listener, ProtocolDispatcher};
use son_runtime::{EventBus, HealthMonitor};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn http_ipc_enforces_token_auth_and_serves_authenticated_requests() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Arc::new(SonConfig::load_from_root(dir.path()).unwrap());
    let events = Arc::new(EventBus::new(32));
    let orch = SonOrchestrator::bootstrap(Arc::clone(&cfg), events).unwrap();
    let dispatcher = Arc::new(ProtocolDispatcher::new(Arc::new(HostAgent::new(orch))));
    let health = Arc::new(HealthMonitor::new());
    let shutdown = CancellationToken::new();

    // Ephemeral loopback port so parallel tests never conflict
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    std::env::set_var("SON_IPC_TOKEN", "audit-http-token-999");

    let tok = shutdown.clone();
    let server = tokio::spawn(serve_http_listener(listener, dispatcher, health, tok));

    let client = reqwest::Client::new();
    let env_json = json!({
        "action": "ping",
        "payload": {},
        "request_id": "ipc-http-1",
    });

    // Unauthenticated call must return 401 UNAUTHORIZED
    let unauth = client
        .post(format!("http://{addr}/ipc"))
        .json(&env_json)
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // Authenticated Bearer token must succeed
    let authed = client
        .post(format!("http://{addr}/ipc"))
        .bearer_auth("audit-http-token-999")
        .json(&env_json)
        .send()
        .await
        .unwrap();
    assert_eq!(authed.status(), StatusCode::OK);
    let body: serde_json::Value = authed.json().await.unwrap();
    assert_eq!(body["payload"]["status"], "PONG");

    shutdown.cancel();
    let _ = server.await;
    std::env::remove_var("SON_IPC_TOKEN");
}
