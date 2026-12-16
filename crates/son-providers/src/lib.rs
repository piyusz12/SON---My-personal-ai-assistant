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
pub mod sse;
pub mod types;
pub mod usage;

pub use adapters::{
    build_adapter, secret_key_for_provider, AnthropicAdapter, GeminiAdapter, OllamaProviderAdapter,
    OpenAiCompatibleAdapter,
};
pub use provider::{AIProvider, BoxProviderFuture, ProviderError};
pub use router::{ProviderRouter, ProviderSummary, ProvidersCatalog};
pub use sse::{SseEvent, SseParser};
pub use types::{
    CloudPrivacyPreview, ModelCapabilities, ProviderConfig, ProviderHealthReport, ProviderKind,
    ProviderModelInfo, StreamDelta, StreamEvent, TaskRole, TokenUsage, UnifiedChatMessage,
    UnifiedChatRequest, UnifiedChatResponse, UnifiedToolCall,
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

    #[tokio::test]
    async fn tier_b_mock_http_streams_openai_anthropic_gemini_tools_utf8_and_cancel() {
        use axum::body::Body;
        use axum::extract::Path as AxumPath;
        use axum::http::header;
        use axum::response::Response;

        fn chunked_sse_response(rx: tokio::sync::mpsc::Receiver<Vec<u8>>) -> Response {
            let stream = futures_util::stream::unfold(rx, |mut r| async move {
                r.recv()
                    .await
                    .map(|bytes| (Ok::<Vec<u8>, std::io::Error>(bytes), r))
            });
            Response::builder()
                .status(200)
                .header(header::CONTENT_TYPE, "text/event-stream")
                .body(Body::from_stream(stream))
                .unwrap()
        }

        #[derive(Clone, Default)]
        struct StreamMockState {
            gemini_query_had_key: Arc<AtomicUsize>,
            gemini_header_ok: Arc<AtomicUsize>,
        }

        async fn openai_stream(Json(body): Json<Value>) -> Response {
            assert_eq!(body.get("stream"), Some(&json!(true)));
            let prompt = body
                .pointer("/messages/0/content")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let (tx, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(16);
            if prompt.contains("cancel_me") {
                tokio::spawn(async move {
                    let _ = tx
                        .send(b"data: {\"id\":\"1\",\"model\":\"gpt-4o-mini\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Part1 \"}}]}\n\n".to_vec())
                        .await;
                    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                });
            } else if prompt.contains("malformed") {
                tokio::spawn(async move {
                    let _ = tx.send(b"data: {not-valid-json\n\n".to_vec()).await;
                });
            } else if prompt.contains("with_tool") {
                tokio::spawn(async move {
                    let c1 = b"data: {\"model\":\"gpt-4o-mini\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_abc\",\"type\":\"function\",\"function\":{\"name\":\"get_weat\",\"arguments\":\"\"}}]}}]}\r\n\r\n";
                    let c2 = b"data: {\"model\":\"gpt-4o-mini\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"name\":\"her\",\"arguments\":\"{\\\"city\\\":\\\"De\"}}]}}]}\n\n";
                    let c3 = b"data: {\"model\":\"gpt-4o-mini\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"lhi\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n";
                    let c4 = b"data: {\"model\":\"gpt-4o-mini\",\"choices\":[],\"usage\":{\"prompt_tokens\":14,\"completion_tokens\":9}}\n\ndata: [DONE]\n\n";
                    let _ = tx.send(c1.to_vec()).await;
                    let _ = tx.send(c2.to_vec()).await;
                    let _ = tx.send(c3.to_vec()).await;
                    let _ = tx.send(c4.to_vec()).await;
                });
            } else {
                tokio::spawn(async move {
                    let _ = tx.send(b": keep-alive\r\ndata: {\"model\":\"gpt-4o-mini\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello \"}}]}\r\n\r\n".to_vec()).await;
                    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
                    // Split a 4-byte UTF-8 emoji (`🚀` = F0 9F 9A 80) across two chunks!
                    let _ = tx.send(b"data: {\"model\":\"gpt-4o-mini\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"\xF0\x9F".to_vec()).await;
                    let _ = tx.send(b"\x9A\x80\"}}]}\r\n\r\n".to_vec()).await;
                    let _ = tx
                        .send(b"data: {\"model\":\"gpt-4o-mini\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":7,\"completion_tokens\":3}}\n\ndata: [DONE]\n\n".to_vec())
                        .await;
                });
            }
            chunked_sse_response(rx)
        }

        async fn anthropic_stream() -> Response {
            let (tx, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(16);
            tokio::spawn(async move {
                let events = concat!(
                    "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"model\":\"claude-mock\",\"usage\":{\"input_tokens\":11}}}\n\n",
                    "event: ping\ndata: {\"type\":\"ping\"}\n\n",
                    "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
                    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi \"}}\n\n",
                    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Son!\"}}\n\n",
                    "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                    "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"tu_1\",\"name\":\"calc\",\"input\":{}}}\n\n",
                    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"x\\\":4\"}}\n\n",
                    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"2}\"}}\n\n",
                    "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
                    "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":8}}\n\n",
                    "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
                );
                let _ = tx.send(events.as_bytes().to_vec()).await;
            });
            chunked_sse_response(rx)
        }

        async fn gemini_stream(
            State(st): State<StreamMockState>,
            AxumPath(tail): AxumPath<String>,
            headers: HeaderMap,
            req: axum::extract::Request,
        ) -> Response {
            assert!(tail.ends_with(":streamGenerateContent"));
            if req.uri().query().unwrap_or("").contains("key=") {
                st.gemini_query_had_key.fetch_add(1, Ordering::SeqCst);
            }
            if headers.get("x-goog-api-key").is_some() {
                st.gemini_header_ok.fetch_add(1, Ordering::SeqCst);
            }
            let (tx, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(16);
            tokio::spawn(async move {
                let c1 =
                    "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Gem\"}]}}]}\n\n";
                let c2 = "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"ini\"},{\"functionCall\":{\"name\":\"lookup\",\"args\":{\"q\":\"v5\"}}}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":5,\"candidatesTokenCount\":4}}\n\n";
                let _ = tx.send(c1.as_bytes().to_vec()).await;
                let _ = tx.send(c2.as_bytes().to_vec()).await;
            });
            chunked_sse_response(rx)
        }

        let st = StreamMockState::default();
        let app = Router::new()
            .route("/v1/chat/completions", post(openai_stream))
            .route("/v1/messages", post(anthropic_stream))
            .route("/v1beta/models/{tail}", post(gemini_stream))
            .with_state(st.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let base = format!("http://{addr}");

        let td = tempfile::tempdir().unwrap();
        let vault = Arc::new(DpapiSecretVault::open(
            td.path().join("vault.dpapi"),
            "prof_stream",
        ));
        let router = ProviderRouter::open(td.path(), Arc::clone(&vault));
        let privacy_open = PrivacySettings {
            allow_cloud_conversations: true,
            confirm_before_cloud: false,
            redact_sensitive_context: false,
            ..Default::default()
        };

        // Setup OpenAI, Anthropic, Gemini providers against mock HTTP
        router
            .upsert_provider(
                ProviderConfig {
                    provider_id: "mock_openai".to_string(),
                    kind: ProviderKind::OpenAi,
                    display_name: "Mock OpenAI".to_string(),
                    base_url: Some(format!("{base}/v1")),
                    enabled: true,
                    default_model: "gpt-4o-mini".to_string(),
                    ..Default::default()
                },
                Some("sk-test"),
            )
            .unwrap();
        router
            .upsert_provider(
                ProviderConfig {
                    provider_id: "mock_anthropic".to_string(),
                    kind: ProviderKind::Anthropic,
                    display_name: "Mock Anthropic".to_string(),
                    base_url: Some(format!("{base}/v1")),
                    enabled: true,
                    default_model: "claude-mock".to_string(),
                    ..Default::default()
                },
                Some("sk-ant-test"),
            )
            .unwrap();
        router
            .upsert_provider(
                ProviderConfig {
                    provider_id: "mock_gemini".to_string(),
                    kind: ProviderKind::Gemini,
                    display_name: "Mock Gemini".to_string(),
                    base_url: Some(format!("{base}/v1beta")),
                    enabled: true,
                    default_model: "gemini-2.5-flash".to_string(),
                    ..Default::default()
                },
                Some("gem-test"),
            )
            .unwrap();

        let mk_req = |prompt: &str| UnifiedChatRequest {
            task_role: TaskRole::DefaultChat,
            model: String::new(),
            messages: vec![UnifiedChatMessage {
                role: "user".to_string(),
                content: prompt.to_string(),
                images_base64: Vec::new(),
                tool_call_id: None,
                tool_calls: Vec::new(),
            }],
            tools: Vec::new(),
            structured_schema: None,
            temperature: Some(0.1),
            max_tokens: Some(128),
            has_file_attachments: false,
            has_image_attachments: false,
            uses_profile_memory: false,
            cloud_confirmed: true,
        };

        // 1. OpenAI incremental delivery (first chunk observed BEFORE 60ms second chunk) + split UTF-8 + cost/usage
        let (tx, mut rx) = tokio::sync::mpsc::channel::<StreamEvent>(32);
        let cancel = CancellationToken::new();
        let started = std::time::Instant::now();
        let router_ref = &router;
        let req1 = mk_req("hello split utf8");
        let exec_fut = router_ref.stream_execute(
            &req1,
            OperatingMode::Hybrid,
            &privacy_open,
            Some("mock_openai"),
            tx,
            &cancel,
        );
        let recv_fut = async move {
            let mut events = Vec::new();
            let mut first_delta_ms = None;
            while let Some(ev) = rx.recv().await {
                if matches!(ev, StreamEvent::TextDelta { .. }) && first_delta_ms.is_none() {
                    first_delta_ms = Some(started.elapsed().as_secs_f64() * 1000.0);
                }
                events.push(ev);
            }
            (events, first_delta_ms)
        };
        let (resp1_res, (events1, first_delta_ms)) = tokio::join!(exec_fut, recv_fut);
        let resp1 = resp1_res.unwrap();
        assert_eq!(resp1.content, "Hello 🚀");
        assert!(first_delta_ms.unwrap() < resp1.duration_ms);
        assert_eq!(resp1.usage.input_tokens, Some(7));
        assert_eq!(resp1.usage.output_tokens, Some(3));
        assert!(events1
            .iter()
            .any(|e| matches!(e, StreamEvent::TextDelta { text } if text.contains("🚀"))));

        // 2. OpenAI streamed tool call argument assembly
        let (tx_t, mut rx_t) = tokio::sync::mpsc::channel(32);
        let r_tool = router
            .stream_execute(
                &mk_req("with_tool"),
                OperatingMode::Hybrid,
                &privacy_open,
                Some("mock_openai"),
                tx_t,
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(r_tool.tool_calls.len(), 1);
        assert_eq!(r_tool.tool_calls[0].name, "get_weather");
        assert_eq!(r_tool.tool_calls[0].arguments, json!({ "city": "Delhi" }));
        let mut tool_events = Vec::new();
        while let Ok(ev) = rx_t.try_recv() {
            tool_events.push(ev);
        }
        assert!(tool_events
            .iter()
            .any(|e| matches!(e, StreamEvent::ToolCallStart { id, .. } if id == "call_abc")));
        assert!(tool_events.iter().any(|e| matches!(
            e,
            StreamEvent::ToolCallComplete {
                name,
                arguments,
                ..
            } if name == "get_weather" && *arguments == json!({ "city": "Delhi" })
        )));

        // 3. Cancellation mid-stream aborts well before 10s server sleep!
        let (tx_c, mut rx_c) = tokio::sync::mpsc::channel(32);
        let c_tok = CancellationToken::new();
        let c_clone = c_tok.clone();
        let cancel_req = mk_req("cancel_me");
        tokio::spawn(async move {
            while let Some(ev) = rx_c.recv().await {
                if matches!(ev, StreamEvent::TextDelta { .. }) {
                    c_clone.cancel();
                    break;
                }
            }
        });
        let cancel_start = std::time::Instant::now();
        let cancel_err = router
            .stream_execute(
                &cancel_req,
                OperatingMode::Hybrid,
                &privacy_open,
                Some("mock_openai"),
                tx_c,
                &c_tok,
            )
            .await
            .unwrap_err();
        assert!(matches!(cancel_err, ProviderError::Cancelled(_)));
        assert!(cancel_start.elapsed() < std::time::Duration::from_secs(2));

        // 4. Malformed SSE frame fails cleanly
        let (tx_m, _rx_m) = tokio::sync::mpsc::channel(16);
        let mal_err = router
            .stream_execute(
                &mk_req("malformed"),
                OperatingMode::Hybrid,
                &privacy_open,
                Some("mock_openai"),
                tx_m,
                &CancellationToken::new(),
            )
            .await
            .unwrap_err();
        assert!(matches!(
            mal_err,
            ProviderError::ApiError { status: 502, .. }
        ));

        // 5. Anthropic SSE text + tool_use streaming
        let (tx_a, _rx_a) = tokio::sync::mpsc::channel(32);
        let r_ant = router
            .stream_execute(
                &mk_req("hi claude"),
                OperatingMode::Hybrid,
                &privacy_open,
                Some("mock_anthropic"),
                tx_a,
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(r_ant.content, "Hi Son!");
        assert_eq!(r_ant.usage.input_tokens, Some(11));
        assert_eq!(r_ant.usage.output_tokens, Some(8));
        assert_eq!(r_ant.tool_calls[0].name, "calc");
        assert_eq!(r_ant.tool_calls[0].arguments, json!({ "x": 42 }));

        // 6. Gemini SSE streaming (header-only auth, text + functionCall)
        let (tx_g, _rx_g) = tokio::sync::mpsc::channel(32);
        let r_gem = router
            .stream_execute(
                &mk_req("hi gemini"),
                OperatingMode::Hybrid,
                &privacy_open,
                Some("mock_gemini"),
                tx_g,
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(r_gem.content, "Gemini");
        assert_eq!(r_gem.tool_calls[0].name, "lookup");
        assert_eq!(r_gem.tool_calls[0].arguments, json!({ "q": "v5" }));
        assert_eq!(st.gemini_query_had_key.load(Ordering::SeqCst), 0);
        assert_eq!(st.gemini_header_ok.load(Ordering::SeqCst), 1);

        // 7. LocalOnly blocks cloud streaming with 0 outbound calls
        let (tx_l, _rx_l) = tokio::sync::mpsc::channel(16);
        let local_err = router
            .stream_execute(
                &mk_req("blocked"),
                OperatingMode::LocalOnly,
                &privacy_open,
                Some("mock_openai"),
                tx_l,
                &CancellationToken::new(),
            )
            .await
            .unwrap_err();
        assert!(matches!(
            local_err,
            ProviderError::BlockedByLocalOnlyMode(_)
        ));

        // 8. Cloud redaction preserves >512 chars length, newlines, and valid JSON structure!
        let long_prefix = "Line 1: safe architecture note.\n".repeat(40); // > 1200 chars!
        let raw_prompt = format!("{long_prefix}Authorization: Bearer super_secret_tok_abc123\napi_key=\"sk-prod-1234567890abcdef\"");
        let redacted = son_telemetry::scrub_context_untruncated(&raw_prompt);
        assert!(
            redacted.len() > 1000,
            "cloud context must not truncate at 512 chars"
        );
        assert!(redacted.contains('\n'));
        assert!(!redacted.contains("super_secret_tok_abc123"));
        assert!(!redacted.contains("sk-prod-1234567890abcdef"));

        let tool_json = json!({
            "repo": "son/v51",
            "api_key": "sk-live-secret-999999999999",
            "nested": { "token": "ghp_nestedsecrettoken123456", "count": 42 }
        });
        let redacted_json = son_telemetry::scrub_json_value(&tool_json);
        assert_eq!(redacted_json["repo"], json!("son/v51"));
        assert_eq!(redacted_json["api_key"], json!("[REDACTED]"));
        assert_eq!(redacted_json["nested"]["token"], json!("[REDACTED]"));
        assert_eq!(redacted_json["nested"]["count"], json!(42));
    }

    #[tokio::test]
    async fn tier_b_budgets_honest_pricing_and_circuit_breaker_recovery() {
        async fn cb_handler(
            State(st): State<MockState>,
            Json(body): Json<Value>,
        ) -> (StatusCode, Json<Value>) {
            st.calls.fetch_add(1, Ordering::SeqCst);
            let model = body
                .get("model")
                .and_then(|v| v.as_str())
                .unwrap_or("gpt-4o-mini");
            if st.fail_requests.load(Ordering::SeqCst) > 0 {
                st.fail_requests.fetch_sub(1, Ordering::SeqCst);
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({ "error": { "message": "injected 503 outage" } })),
                );
            }
            if model == "no-usage-model" {
                return (
                    StatusCode::OK,
                    Json(json!({
                        "model": "no-usage-model",
                        "choices": [{ "index": 0, "message": { "role": "assistant", "content": "ok no usage" } }]
                    })),
                );
            }
            (
                StatusCode::OK,
                Json(json!({
                    "model": model,
                    "choices": [{ "index": 0, "message": { "role": "assistant", "content": "priced ok" } }],
                    "usage": { "prompt_tokens": 1000, "completion_tokens": 500 }
                })),
            )
        }

        let st = MockState::default();
        let app = Router::new()
            .route("/v1/chat/completions", post(cb_handler))
            .with_state(st.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let base = format!("http://{addr}/v1");

        let td = tempfile::tempdir().unwrap();
        let vault = Arc::new(DpapiSecretVault::open(td.path().join("v.dpapi"), "prof_b"));
        let router = ProviderRouter::open(td.path(), Arc::clone(&vault));
        let privacy_open = PrivacySettings {
            allow_cloud_conversations: true,
            confirm_before_cloud: false,
            redact_sensitive_context: false,
            ..Default::default()
        };

        router
            .upsert_provider(
                ProviderConfig {
                    provider_id: "capped_cloud".to_string(),
                    kind: ProviderKind::OpenAi,
                    display_name: "Capped OpenAI".to_string(),
                    base_url: Some(base.clone()),
                    enabled: true,
                    default_model: "gpt-4o-mini".to_string(),
                    per_request_max_tokens: Some(128),
                    session_budget_usd: Some(0.0001),
                    ..Default::default()
                },
                Some("sk-budget-test"),
            )
            .unwrap();

        let mk_req = |model: &str, max_toks: Option<u32>| UnifiedChatRequest {
            task_role: TaskRole::DefaultChat,
            model: model.to_string(),
            messages: vec![UnifiedChatMessage {
                role: "user".to_string(),
                content: "hi".to_string(),
                images_base64: Vec::new(),
                tool_call_id: None,
                tool_calls: Vec::new(),
            }],
            tools: Vec::new(),
            structured_schema: None,
            temperature: None,
            max_tokens: max_toks,
            has_file_attachments: false,
            has_image_attachments: false,
            uses_profile_memory: false,
            cloud_confirmed: true,
        };

        // 1. Per-request max_tokens ceiling blocks BEFORE network call
        let too_big = router
            .execute(
                &mk_req("gpt-4o-mini", Some(500)),
                OperatingMode::Hybrid,
                &privacy_open,
                Some("capped_cloud"),
                &CancellationToken::new(),
            )
            .await
            .unwrap_err();
        assert!(matches!(too_big, ProviderError::BudgetExceeded { .. }));
        assert_eq!(st.calls.load(Ordering::SeqCst), 0);

        // 2. Call #1 succeeds and pushes session cost >= $0.0001 (1000*0.15 + 500*0.60)/1M = $0.00045
        let ok1 = router
            .execute(
                &mk_req("gpt-4o-mini", Some(64)),
                OperatingMode::Hybrid,
                &privacy_open,
                Some("capped_cloud"),
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        assert!(ok1.estimated_cost_usd.unwrap() > 0.0001);
        let ses_err = router
            .execute(
                &mk_req("gpt-4o-mini", Some(64)),
                OperatingMode::Hybrid,
                &privacy_open,
                Some("capped_cloud"),
                &CancellationToken::new(),
            )
            .await
            .unwrap_err();
        assert!(matches!(ses_err, ProviderError::BudgetExceeded { .. }));
        assert_eq!(st.calls.load(Ordering::SeqCst), 1);

        // 3. Honest missing usage / unknown model pricing (never fabricated!)
        router
            .upsert_provider(
                ProviderConfig {
                    provider_id: "cb_cloud".to_string(),
                    kind: ProviderKind::OpenAi,
                    display_name: "Circuit Test OpenAI".to_string(),
                    base_url: Some(base),
                    enabled: true,
                    default_model: "no-usage-model".to_string(),
                    ..Default::default()
                },
                Some("sk-cb-test"),
            )
            .unwrap();
        let no_usage = router
            .execute(
                &mk_req("no-usage-model", Some(32)),
                OperatingMode::Hybrid,
                &privacy_open,
                Some("cb_cloud"),
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        assert!(!no_usage.usage.usage_available);
        assert!(no_usage.estimated_cost_usd.is_none());

        // 4. Circuit breaker opens after 3 consecutive 503s -> 4th call blocked with 0 HTTP calls!
        st.fail_requests.store(3, Ordering::SeqCst);
        let calls_before = st.calls.load(Ordering::SeqCst);
        for _ in 0..3 {
            let err = router
                .execute(
                    &mk_req("no-usage-model", Some(32)),
                    OperatingMode::Hybrid,
                    &privacy_open,
                    Some("cb_cloud"),
                    &CancellationToken::new(),
                )
                .await
                .unwrap_err();
            assert!(matches!(err, ProviderError::ApiError { status: 503, .. }));
        }
        assert_eq!(st.calls.load(Ordering::SeqCst), calls_before + 3);
        let opened = router
            .execute(
                &mk_req("no-usage-model", Some(32)),
                OperatingMode::Hybrid,
                &privacy_open,
                Some("cb_cloud"),
                &CancellationToken::new(),
            )
            .await
            .unwrap_err();
        assert!(matches!(opened, ProviderError::CircuitOpen(_)));
        assert_eq!(st.calls.load(Ordering::SeqCst), calls_before + 3);
    }

    #[test]
    fn rejects_plaintext_http_for_remote_cloud_provider_urls() {
        let dir = tempfile::tempdir().unwrap();
        let vault = DpapiSecretVault::open(dir.path().join("vault.dpapi"), "prof_default");
        vault.set_secret("provider:openai_remote:api_key", "sk-test-123456").unwrap();
        let remote_http = ProviderConfig {
            provider_id: "openai_remote".to_string(),
            kind: ProviderKind::OpenAi,
            display_name: "OpenAI".to_string(),
            base_url: Some("http://api.untrusted-example.invalid/v1".to_string()),
            enabled: true,
            is_primary: true,
            priority: 1,
            default_model: "gpt-4o-mini".to_string(),
            ..Default::default()
        };
        let res = build_adapter(&remote_http, Some(&vault));
        assert!(matches!(
            res,
            Err(ref e) if e.to_string().contains("https://")
        ));
    }
}
