#![allow(clippy::expect_used, clippy::unwrap_used)]

use son_mcp::{
    make_namespaced_tool_name, parse_namespaced_tool_name, validate_mcp_input_schema,
    MCPConfigManager, MCPManager, MCPServerConfig, ServerLifecycleState, TransportType,
    SAFE_CHILD_ENV_VARS,
};
use son_security::{ApprovalManager, IdentityManager, SecurityAuditLogger, SecurityPolicyEngine};
use son_tools::DefensiveToolRegistry;
use std::collections::HashMap;
use std::sync::Arc;

#[tokio::test]
async fn mcp_lifecycle_env_sanitization_and_crash_isolation() {
    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("mcp_servers.json");

    let mut cfg_mgr = MCPConfigManager::load(&cfg_path);
    cfg_mgr
        .upsert(MCPServerConfig {
            id: "broken_stdio".to_string(),
            name: "Broken Stdio Fixture".to_string(),
            transport: TransportType::Stdio,
            enabled: true,
            command: Some("nonexistent_mcp_binary_99999.exe".to_string()),
            args: vec![],
            working_directory: None,
            environment_refs: vec![],
            url: None,
            credential_ref: None,
            startup_timeout: 2.0,
            request_timeout: 5.0,
            max_reconnect_attempts: 2,
            reconnect_backoff_base: 1.5,
            risk_overrides: HashMap::new(),
        })
        .unwrap();
    cfg_mgr.save().unwrap();

    // Verify ambient secrets are stripped from child MCP environment
    std::env::set_var("E2B_API_KEY", "e2b_super_secret_should_not_leak");
    let srv_cfg = cfg_mgr.get("broken_stdio").unwrap();
    let env_map = srv_cfg.build_sanitized_env();
    assert!(!env_map.contains_key("E2B_API_KEY"));
    assert!(SAFE_CHILD_ENV_VARS.contains(&"PATH"));
    std::env::remove_var("E2B_API_KEY");

    let reg = DefensiveToolRegistry::new();
    let id = Arc::new(IdentityManager::new());
    let app = Arc::new(ApprovalManager::default());
    let audit = Arc::new(SecurityAuditLogger::new(dir.path().join("audit.jsonl")));
    let policy = Arc::new(SecurityPolicyEngine::new(id, app, Arc::clone(&audit)));
    let mcp = MCPManager::new(&cfg_path, reg.clone(), policy, audit);

    // Failed server connection isolates failure to ERROR state without crashing SON runtime
    let err = mcp.connect_server("broken_stdio").await;
    assert!(err.is_err());
    let statuses = mcp.list_statuses();
    assert_eq!(statuses.len(), 1);
    assert_eq!(statuses[0].state, ServerLifecycleState::Error);
    mcp.disconnect_server("broken_stdio").await;
    let statuses2 = mcp.list_statuses();
    assert_eq!(statuses2[0].state, ServerLifecycleState::Disconnected);

    // Verify schema sanitization & namespacing
    assert_eq!(
        parse_namespaced_tool_name(&make_namespaced_tool_name("Calc", "Add Numbers")),
        Some(("calc".to_string(), "add_numbers".to_string()))
    );
    let ok_schema = serde_json::json!({
        "type": "object",
        "properties": {
            "x": { "type": "integer", "description": "Number" }
        },
        "required": ["x"]
    });
    let (params, req) = validate_mcp_input_schema(&ok_schema).unwrap();
    assert!(params.contains_key("x"));
    assert_eq!(req, vec!["x".to_string()]);

    // Verify Streamable HTTP invalid scheme rejection & closed-port crash isolation
    let bad_http = MCPServerConfig {
        id: "bad_http".to_string(),
        name: "Invalid HTTP Scheme".to_string(),
        transport: TransportType::StreamableHttp,
        enabled: true,
        command: None,
        args: vec![],
        working_directory: None,
        environment_refs: vec![],
        url: Some("file:///etc/passwd".to_string()),
        credential_ref: None,
        startup_timeout: 2.0,
        request_timeout: 5.0,
        max_reconnect_attempts: 1,
        reconnect_backoff_base: 1.5,
        risk_overrides: HashMap::new(),
    };
    assert!(bad_http.validate().is_err());

    let mut cfg_mgr2 = MCPConfigManager::load(&cfg_path);
    cfg_mgr2
        .upsert(MCPServerConfig {
            id: "unreachable_http".to_string(),
            name: "Unreachable Streamable HTTP".to_string(),
            transport: TransportType::StreamableHttp,
            enabled: true,
            command: None,
            args: vec![],
            working_directory: None,
            environment_refs: vec![],
            url: Some("http://127.0.0.1:59999/mcp".to_string()),
            credential_ref: None,
            startup_timeout: 1.0,
            request_timeout: 2.0,
            max_reconnect_attempts: 2,
            reconnect_backoff_base: 1.5,
            risk_overrides: HashMap::new(),
        })
        .unwrap();
    cfg_mgr2.save().unwrap();
    let mcp2 = MCPManager::new(
        &cfg_path,
        reg,
        Arc::new(SecurityPolicyEngine::new(
            Arc::new(IdentityManager::new()),
            Arc::new(ApprovalManager::default()),
            Arc::new(SecurityAuditLogger::new(dir.path().join("audit2.jsonl"))),
        )),
        Arc::new(SecurityAuditLogger::new(dir.path().join("audit3.jsonl"))),
    );
    assert!(mcp2.connect_server("unreachable_http").await.is_err());
    let http_st = mcp2
        .list_statuses()
        .into_iter()
        .find(|s| s.server_id == "unreachable_http")
        .unwrap();
    assert_eq!(http_st.state, ServerLifecycleState::Error);
    assert_eq!(http_st.reconnection_count, 1);
}
