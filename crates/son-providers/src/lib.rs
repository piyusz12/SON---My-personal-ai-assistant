//! Provider-agnostic multi-backend AI inference abstraction layer (`SON V5.0 Phases 3, 5, 12`).
//!
//! Supported backends:
//! - Local Ollama (`ProviderKind::Ollama`)
//! - Local OpenAI-compatible runtimes such as LM Studio / vLLM / llama.cpp (`ProviderKind::OpenAiCompatibleLocal`)
//! - OpenAI (`ProviderKind::OpenAi`)
//! - Anthropic Messages API (`ProviderKind::Anthropic`)
//! - Google Gemini REST API (`ProviderKind::Gemini`)
//! - Arbitrary OpenAI-compatible cloud/local endpoints (`ProviderKind::GenericOpenAiCompatible`)
//!
//! All API keys live strictly in Windows DPAPI (`son-windows::DpapiSecretVault`), never in JSON
//! settings, IPC status logs, or prompt payloads.

pub mod adapters;
pub mod provider;
pub mod router;
pub mod types;
pub mod usage;

pub use adapters::{
    build_adapter, secret_key_for_provider, AnthropicAdapter, GeminiAdapter, OllamaProviderAdapter,
    OpenAiCompatibleAdapter,
};
pub use provider::{AIProvider, BoxProviderFuture, ProviderError};
pub use router::{ProviderRouter, ProviderSummary, ProvidersCatalog};
pub use types::{
    CloudPrivacyPreview, ModelCapabilities, ProviderConfig, ProviderHealthReport, ProviderKind,
    ProviderModelInfo, StreamDelta, TaskRole, TokenUsage, UnifiedChatMessage, UnifiedChatRequest,
    UnifiedChatResponse, UnifiedToolCall,
};
pub use usage::{
    compute_verified_cost_usd, reference_model_pricing, ProviderUsageStats, UsageLedgerSnapshot,
    UsageTracker, PRICING_CATALOG_UPDATED_AT,
};

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use axum::{
        extract::State,
        http::{HeaderMap, StatusCode},
        routing::{get, post},
        Json, Router,
    };
    use serde_json::{json, Value};
    use son_profiles::{OperatingMode, PrivacySettings};
    use son_windows::DpapiSecretVault;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::net::TcpListener;
    use tokio_util::sync::CancellationToken;

    #[derive(Clone, Default)]
    struct MockState {
        calls: Arc<AtomicUsize>,
        last_body: Arc<parking_lot::Mutex<Option<Value>>>,
        last_headers: Arc<parking_lot::Mutex<BTreeMap<String, String>>>,
        fail_requests: Arc<AtomicUsize>,
        omit_usage: Arc<AtomicUsize>,
    }

    async fn spawn_mock_server(state: MockState) -> String {
        let app = Router::new()
            // OpenAI-compatible endpoints
            .route(
                "/v1/models",
                get(|State(_st): State<MockState>| async move {
                    Json(json!({
                        "data": [
                            { "id": "gpt-4o-mini" },
                            { "id": "local-qwen-7b" }
                        ]
                    }))
                }),
            )
            .route(
                "/v1/chat/completions",
                post(
                    |State(st): State<MockState>, headers: HeaderMap, Json(body): Json<Value>| async move {
                        st.calls.fetch_add(1, Ordering::SeqCst);
                        *st.last_body.lock() = Some(body.clone());
                        let mut hdrs = BTreeMap::new();
                        for (k, v) in &headers {
                            if let Ok(s) = v.to_str() {
                                hdrs.insert(k.as_str().to_ascii_lowercase(), s.to_string());
                            }
                        }
                        *st.last_headers.lock() = hdrs;
                        if st.fail_requests.load(Ordering::SeqCst) > 0 {
                            return (
                                StatusCode::SERVICE_UNAVAILABLE,
                                Json(json!({ "error": "upstream down" })),
                            );
                        }
                        let model = body
                            .get("model")
                            .and_then(|v| v.as_str())
                            .unwrap_or("gpt-4o-mini");
                        let mut resp = json!({
                            "model": model,
                            "choices": [{
                                "message": {
                                    "role": "assistant",
                                    "content": format!("openai-ok:{model}")
                                }
                            }]
                        });
                        if st.omit_usage.load(Ordering::SeqCst) == 0 {
                            resp["usage"] = json!({
                                "prompt_tokens": 1000,
                                "completion_tokens": 500
                            });
                        }
                        (StatusCode::OK, Json(resp))
                    },
                ),
            )
            // Anthropic endpoint
            .route(
                "/anthropic/messages",
                post(
                    |State(st): State<MockState>, headers: HeaderMap, Json(body): Json<Value>| async move {
                        st.calls.fetch_add(1, Ordering::SeqCst);
                        *st.last_body.lock() = Some(body.clone());
                        let mut hdrs = BTreeMap::new();
                        for (k, v) in &headers {
                            if let Ok(s) = v.to_str() {
                                hdrs.insert(k.as_str().to_ascii_lowercase(), s.to_string());
                            }
                        }
                        *st.last_headers.lock() = hdrs;
                        (
                            StatusCode::OK,
                            Json(json!({
                                "model": body.get("model").and_then(|v| v.as_str()).unwrap_or("claude-3-5-haiku"),
                                "content": [{ "type": "text", "text": "anthropic-ok" }],
                                "usage": { "input_tokens": 100, "output_tokens": 50 }
                            })),
                        )
                    },
                ),
            )
            // Gemini endpoint
            .route(
                "/gemini/models/{model_action}",
                post(
                    |State(st): State<MockState>, headers: HeaderMap, Json(body): Json<Value>| async move {
                        st.calls.fetch_add(1, Ordering::SeqCst);
                        *st.last_body.lock() = Some(body);
                        let mut hdrs = BTreeMap::new();
                        for (k, v) in &headers {
                            if let Ok(s) = v.to_str() {
                                hdrs.insert(k.as_str().to_ascii_lowercase(), s.to_string());
                            }
                        }
                        *st.last_headers.lock() = hdrs;
                        (
                            StatusCode::OK,
                            Json(json!({
                                "candidates": [{
                                    "content": { "parts": [{ "text": "gemini-ok" }] }
                                }],
                                "usageMetadata": {
                                    "promptTokenCount": 40,
                                    "candidatesTokenCount": 20
                                }
                            })),
                        )
                    },
                ),
            )
            .with_state(state);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        format!("http://{addr}")
    }

    fn base_req(text: &str) -> UnifiedChatRequest {
        UnifiedChatRequest {
            task_role: TaskRole::DefaultChat,
            model: String::new(),
            messages: vec![UnifiedChatMessage {
                role: "user".to_string(),
                content: text.to_string(),
                images_base64: Vec::new(),
                tool_call_id: None,
                tool_calls: Vec::new(),
            }],
            tools: Vec::new(),
            structured_schema: None,
            temperature: Some(0.2),
            max_tokens: Some(128),
            has_file_attachments: false,
            has_image_attachments: false,
            uses_profile_memory: false,
            cloud_confirmed: false,
        }
    }

    #[tokio::test]
    async fn providers_dpapi_privacy_routing_fallback_and_budget_enforcement() {
        let dir = tempfile::tempdir().unwrap();
        let profile_root = dir.path();
        let vault = Arc::new(DpapiSecretVault::open(
            profile_root.join("vault.json"),
            "prof_test",
        ));
        let router = ProviderRouter::open(profile_root, Arc::clone(&vault));
        let state = MockState::default();
        let base = spawn_mock_server(state.clone()).await;
        let cancel = CancellationToken::new();

        // 1. Configure Cloud OpenAI, Anthropic, Gemini, and Local OpenAI-Compatible providers
        router
            .upsert_provider(
                ProviderConfig {
                    provider_id: "openai_cloud".to_string(),
                    kind: ProviderKind::OpenAi,
                    display_name: "OpenAI".to_string(),
                    base_url: Some(format!("{base}/v1")),
                    enabled: true,
                    is_primary: true,
                    priority: 1,
                    default_model: "gpt-4o-mini".to_string(),
                    ..Default::default()
                },
                Some("sk-test-openai-secret-123456"),
            )
            .unwrap();

        router
            .upsert_provider(
                ProviderConfig {
                    provider_id: "anthropic_cloud".to_string(),
                    kind: ProviderKind::Anthropic,
                    display_name: "Anthropic".to_string(),
                    base_url: Some(format!("{base}/anthropic")),
                    enabled: true,
                    is_primary: false,
                    priority: 2,
                    default_model: "claude-3-5-haiku".to_string(),
                    ..Default::default()
                },
                Some("sk-ant-secret-987654"),
            )
            .unwrap();

        router
            .upsert_provider(
                ProviderConfig {
                    provider_id: "gemini_cloud".to_string(),
                    kind: ProviderKind::Gemini,
                    display_name: "Gemini".to_string(),
                    base_url: Some(format!("{base}/gemini")),
                    enabled: true,
                    is_primary: false,
                    priority: 3,
                    default_model: "gemini-2.5-flash".to_string(),
                    ..Default::default()
                },
                Some("AIzaSyTestSecretKey"),
            )
            .unwrap();

        // Verify secrets NEVER leaked into providers.json
        let catalog_raw =
            std::fs::read_to_string(profile_root.join("providers/providers.json")).unwrap();
        assert!(!catalog_raw.contains("sk-test-openai-secret-123456"));
        assert!(!catalog_raw.contains("sk-ant-secret-987654"));
        assert!(!catalog_raw.contains("AIzaSyTestSecretKey"));

        // 2. LocalOnly Mode MUST block cloud inference with ZERO outbound HTTP requests
        let privacy_open = PrivacySettings {
            memory_enabled: true,
            allow_cloud_conversations: true,
            allow_cloud_files: false,
            allow_cloud_images: false,
            allow_cloud_memory: false,
            redact_sensitive_context: true,
            confirm_before_cloud: false,
            share_usage_telemetry: false,
        };
        let blocked = router
            .execute(
                &base_req("hello"),
                OperatingMode::LocalOnly,
                &privacy_open,
                Some("openai_cloud"),
                &cancel,
            )
            .await
            .unwrap_err();
        assert!(matches!(blocked, ProviderError::BlockedByLocalOnlyMode(_)));
        assert_eq!(state.calls.load(Ordering::SeqCst), 0);

        // 3. Privacy Confirmation Gate triggers BEFORE HTTP send when confirm_before_cloud=true
        let mut privacy_confirm = privacy_open.clone();
        privacy_confirm.confirm_before_cloud = true;
        let need_confirm = router
            .execute(
                &base_req("hello"),
                OperatingMode::CloudPowered,
                &privacy_confirm,
                Some("openai_cloud"),
                &cancel,
            )
            .await
            .unwrap_err();
        assert!(matches!(
            need_confirm,
            ProviderError::CloudConfirmationRequired { .. }
        ));
        assert_eq!(state.calls.load(Ordering::SeqCst), 0);

        // 4. Privacy File Attachment Policy blocks unallowed file sends with ZERO HTTP requests
        let mut file_req = base_req("read secret.pdf");
        file_req.has_file_attachments = true;
        file_req.cloud_confirmed = true;
        let file_blocked = router
            .execute(
                &file_req,
                OperatingMode::CloudPowered,
                &privacy_confirm,
                Some("openai_cloud"),
                &cancel,
            )
            .await
            .unwrap_err();
        assert!(matches!(
            file_blocked,
            ProviderError::BlockedByPrivacyPolicy { .. }
        ));
        assert_eq!(state.calls.load(Ordering::SeqCst), 0);

        // 5. Confirmed Cloud Execution succeeds + applies PII redaction + verified pricing
        let mut req_ok = base_req("My key is sk-proj-1234567890abcdef1234567890 please help");
        req_ok.cloud_confirmed = true;
        let resp = router
            .execute(
                &req_ok,
                OperatingMode::CloudPowered,
                &privacy_confirm,
                Some("openai_cloud"),
                &cancel,
            )
            .await
            .unwrap();
        assert_eq!(resp.provider_id, "openai_cloud");
        assert!(!resp.is_local);
        assert_eq!(resp.usage.input_tokens, Some(1000));
        assert_eq!(resp.usage.output_tokens, Some(500));
        assert!(resp.estimated_cost_usd.unwrap() > 0.0);
        assert_eq!(
            resp.pricing_updated_at.as_deref(),
            Some(PRICING_CATALOG_UPDATED_AT)
        );
        let sent_body = state.last_body.lock().clone().unwrap();
        let sent_txt = sent_body
            .pointer("/messages/0/content")
            .unwrap()
            .as_str()
            .unwrap();
        assert!(!sent_txt.contains("sk-proj-1234567890abcdef1234567890"));

        // 6. Test Anthropic & Gemini header-based auth & token parsing
        let mut anthropic_req = base_req("hi claude");
        anthropic_req.cloud_confirmed = true;
        let ant_resp = router
            .execute(
                &anthropic_req,
                OperatingMode::CloudPowered,
                &privacy_open,
                Some("anthropic_cloud"),
                &cancel,
            )
            .await
            .unwrap();
        assert_eq!(ant_resp.content, "anthropic-ok");
        assert_eq!(
            state
                .last_headers
                .lock()
                .get("x-api-key")
                .map(String::as_str),
            Some("sk-ant-secret-987654")
        );

        let mut gemini_req = base_req("hi gemini");
        gemini_req.cloud_confirmed = true;
        let gem_resp = router
            .execute(
                &gemini_req,
                OperatingMode::CloudPowered,
                &privacy_open,
                Some("gemini_cloud"),
                &cancel,
            )
            .await
            .unwrap();
        assert_eq!(gem_resp.content, "gemini-ok");
        assert_eq!(
            state
                .last_headers
                .lock()
                .get("x-goog-api-key")
                .map(String::as_str),
            Some("AIzaSyTestSecretKey")
        );

        // 7. Honest usage & pricing: omit_usage -> usage_available=false & cost=None
        state.omit_usage.store(1, Ordering::SeqCst);
        let mut unknown_model_req = base_req("no usage test");
        unknown_model_req.model = "unlisted-model-x".to_string();
        let honest = router
            .execute(
                &unknown_model_req,
                OperatingMode::CloudPowered,
                &privacy_open,
                Some("openai_cloud"),
                &cancel,
            )
            .await
            .unwrap();
        assert!(!honest.usage.usage_available);
        assert!(honest.estimated_cost_usd.is_none());
        state.omit_usage.store(0, Ordering::SeqCst);

        // 8. Per-task Routing + Explicit Fallback ONLY when allow_explicit_fallback=true
        router
            .upsert_provider(
                ProviderConfig {
                    provider_id: "local_lmstudio".to_string(),
                    kind: ProviderKind::OpenAiCompatibleLocal,
                    display_name: "LM Studio Local".to_string(),
                    base_url: Some(format!("{base}/v1")),
                    enabled: true,
                    is_primary: false,
                    priority: 4,
                    default_model: "local-qwen-7b".to_string(),
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        // Configure an always-failing primary with explicit fallback to local_lmstudio
        router
            .upsert_provider(
                ProviderConfig {
                    provider_id: "flaky_primary".to_string(),
                    kind: ProviderKind::OpenAiCompatibleLocal,
                    display_name: "Flaky Primary".to_string(),
                    base_url: Some("http://127.0.0.1:9/v1".to_string()),
                    enabled: true,
                    is_primary: false,
                    priority: 5,
                    default_model: "bad-model".to_string(),
                    fallback_provider_id: Some("local_lmstudio".to_string()),
                    allow_explicit_fallback: true,
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        router
            .set_task_route(TaskRole::Coding, Some("flaky_primary".to_string()), None)
            .unwrap();

        let mut coding_req = base_req("write rust");
        coding_req.task_role = TaskRole::Coding;
        let fb_resp = router
            .execute(
                &coding_req,
                OperatingMode::Hybrid,
                &privacy_open,
                None,
                &cancel,
            )
            .await
            .unwrap();
        assert!(fb_resp.fallback_used);
        assert_eq!(fb_resp.provider_id, "local_lmstudio");

        // 9. Daily Token Limit Budget enforcement
        router
            .upsert_provider(
                ProviderConfig {
                    provider_id: "capped_local".to_string(),
                    kind: ProviderKind::OpenAiCompatibleLocal,
                    display_name: "Capped Local".to_string(),
                    base_url: Some(format!("{base}/v1")),
                    enabled: true,
                    is_primary: false,
                    priority: 6,
                    default_model: "local-qwen-7b".to_string(),
                    daily_token_limit: Some(100),
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        // First request pushes daily_tokens >= 100
        let _ = router
            .execute(
                &base_req("count tokens"),
                OperatingMode::LocalOnly,
                &privacy_open,
                Some("capped_local"),
                &cancel,
            )
            .await
            .unwrap();
        let before_calls = state.calls.load(Ordering::SeqCst);
        let over_budget = router
            .execute(
                &base_req("should be blocked"),
                OperatingMode::LocalOnly,
                &privacy_open,
                Some("capped_local"),
                &cancel,
            )
            .await
            .unwrap_err();
        assert!(matches!(over_budget, ProviderError::BudgetExceeded { .. }));
        assert_eq!(state.calls.load(Ordering::SeqCst), before_calls);
    }
}
