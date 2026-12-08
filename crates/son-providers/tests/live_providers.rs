//! Tier C — Opt-in Live Provider Integration Tests (`SON V5.1 Phase 3`).
#![allow(clippy::expect_used, clippy::unwrap_used)]
//!
//! Strictly separated from Unit (Tier A) and Mock HTTP `axum` (Tier B) tests.
//! Missing API credentials or offline endpoints print an explicit `SKIPPED:` notice
//! cleanly and are never reported as verified vendor integration passes.

use son_providers::{
    build_adapter, secret_key_for_provider, AIProvider, ProviderConfig, ProviderKind, StreamEvent,
    TaskRole, UnifiedChatMessage, UnifiedChatRequest,
};
use son_windows::DpapiSecretVault;
use std::env;
use std::sync::Arc;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

fn live_prompt(text: &str) -> UnifiedChatRequest {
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
        temperature: Some(0.0),
        max_tokens: Some(48),
        has_file_attachments: false,
        has_image_attachments: false,
        uses_profile_memory: false,
        cloud_confirmed: true,
    }
}

fn make_live_adapter(
    provider_id: &str,
    kind: ProviderKind,
    base_url: Option<String>,
    default_model: &str,
    api_key: Option<&str>,
) -> (tempfile::TempDir, Arc<dyn AIProvider>) {
    let dir = tempfile::tempdir().expect("tempdir");
    let vault = DpapiSecretVault::open(dir.path().join("vault.dpapi"), "live_tier_c");
    if let Some(k) = api_key {
        vault
            .set_secret(&secret_key_for_provider(provider_id), k)
            .expect("store key");
    }
    let cfg = ProviderConfig {
        provider_id: provider_id.to_string(),
        kind,
        display_name: provider_id.to_string(),
        base_url,
        enabled: true,
        default_model: default_model.to_string(),
        ..Default::default()
    };
    let adapter = build_adapter(&cfg, Some(&vault)).expect("build_adapter");
    (dir, adapter)
}

#[tokio::test]
async fn live_tier_c_openai_smoke_if_configured() {
    let Ok(key) = env::var("SON_TEST_OPENAI_API_KEY") else {
        println!(
            "SKIPPED: live_tier_c_openai_smoke_if_configured (SON_TEST_OPENAI_API_KEY not set)"
        );
        return;
    };
    if key.trim().is_empty() {
        println!("SKIPPED: live_tier_c_openai_smoke_if_configured (empty SON_TEST_OPENAI_API_KEY)");
        return;
    }
    let model = env::var("SON_TEST_OPENAI_MODEL").unwrap_or_else(|_| "gpt-4o-mini".to_string());
    let (_td, adapter) = make_live_adapter(
        "live_openai",
        ProviderKind::OpenAi,
        None,
        &model,
        Some(key.trim()),
    );
    let cancel = CancellationToken::new();
    let models = adapter
        .list_models(&cancel)
        .await
        .expect("OpenAI list_models");
    assert!(!models.is_empty());

    let (tx, mut rx) = mpsc::channel(32);
    let mut req = live_prompt("Reply with the single word: OK");
    req.model = model;
    let resp = adapter
        .stream_events(&req, tx, &cancel)
        .await
        .expect("OpenAI stream");
    let mut delta_count = 0usize;
    while let Some(ev) = rx.recv().await {
        if matches!(ev, StreamEvent::TextDelta { .. }) {
            delta_count += 1;
        }
    }
    assert!(delta_count >= 1);
    assert!(!resp.content.trim().is_empty());
    println!(
        "LIVE_PASS openai model={} deltas={} in_tok={:?} out_tok={:?}",
        resp.model, delta_count, resp.usage.input_tokens, resp.usage.output_tokens
    );
}

#[tokio::test]
async fn live_tier_c_anthropic_smoke_if_configured() {
    let Ok(key) = env::var("SON_TEST_ANTHROPIC_API_KEY") else {
        println!("SKIPPED: live_tier_c_anthropic_smoke_if_configured (SON_TEST_ANTHROPIC_API_KEY not set)");
        return;
    };
    if key.trim().is_empty() {
        println!(
            "SKIPPED: live_tier_c_anthropic_smoke_if_configured (empty SON_TEST_ANTHROPIC_API_KEY)"
        );
        return;
    }
    let model = env::var("SON_TEST_ANTHROPIC_MODEL")
        .unwrap_or_else(|_| "claude-3-5-haiku-latest".to_string());
    let (_td, adapter) = make_live_adapter(
        "live_anthropic",
        ProviderKind::Anthropic,
        None,
        &model,
        Some(key.trim()),
    );
    let cancel = CancellationToken::new();
    let (tx, mut rx) = mpsc::channel(32);
    let mut req = live_prompt("Reply with one word: OK");
    req.model = model;
    let resp = adapter
        .stream_events(&req, tx, &cancel)
        .await
        .expect("Anthropic stream");
    let mut delta_count = 0usize;
    while let Some(ev) = rx.recv().await {
        if matches!(ev, StreamEvent::TextDelta { .. }) {
            delta_count += 1;
        }
    }
    assert!(delta_count >= 1);
    assert!(!resp.content.trim().is_empty());
    println!(
        "LIVE_PASS anthropic model={} deltas={}",
        resp.model, delta_count
    );
}

#[tokio::test]
async fn live_tier_c_gemini_smoke_if_configured() {
    let Ok(key) = env::var("SON_TEST_GEMINI_API_KEY") else {
        println!(
            "SKIPPED: live_tier_c_gemini_smoke_if_configured (SON_TEST_GEMINI_API_KEY not set)"
        );
        return;
    };
    if key.trim().is_empty() {
        println!("SKIPPED: live_tier_c_gemini_smoke_if_configured (empty SON_TEST_GEMINI_API_KEY)");
        return;
    }
    let model =
        env::var("SON_TEST_GEMINI_MODEL").unwrap_or_else(|_| "gemini-2.0-flash".to_string());
    let (_td, adapter) = make_live_adapter(
        "live_gemini",
        ProviderKind::Gemini,
        None,
        &model,
        Some(key.trim()),
    );
    let cancel = CancellationToken::new();
    let (tx, mut rx) = mpsc::channel(32);
    let mut req = live_prompt("Reply with one word: OK");
    req.model = model;
    let resp = adapter
        .stream_events(&req, tx, &cancel)
        .await
        .expect("Gemini stream");
    let mut delta_count = 0usize;
    while let Some(ev) = rx.recv().await {
        if matches!(ev, StreamEvent::TextDelta { .. }) {
            delta_count += 1;
        }
    }
    assert!(delta_count >= 1);
    assert!(!resp.content.trim().is_empty());
    println!(
        "LIVE_PASS gemini model={} deltas={}",
        resp.model, delta_count
    );
}

#[tokio::test]
async fn live_tier_c_local_ollama_streaming_smoke_if_running() {
    let base_url =
        env::var("SON_TEST_OLLAMA_URL").unwrap_or_else(|_| "http://127.0.0.1:11434".to_string());
    let (_td, adapter) = make_live_adapter(
        "live_ollama",
        ProviderKind::Ollama,
        Some(base_url.clone()),
        "llama3.2:latest",
        None,
    );
    let cancel = CancellationToken::new();
    let Ok(models) = adapter.list_models(&cancel).await else {
        println!("SKIPPED: live_tier_c_local_ollama_streaming_smoke_if_running (Ollama offline at {base_url})");
        return;
    };
    let Some(first_chat) = models
        .iter()
        .find(|m| !m.id.to_ascii_lowercase().contains("embed"))
        .or_else(|| models.first())
    else {
        println!(
            "SKIPPED: live_tier_c_local_ollama_streaming_smoke_if_running (0 models installed)"
        );
        return;
    };

    let mut req = live_prompt("Reply with the single word READY.");
    req.model = first_chat.id.clone();
    let (tx, mut rx) = mpsc::channel(64);
    let mut first_token_ms: Option<f64> = None;
    let started = std::time::Instant::now();
    let exec_fut = adapter.stream_events(&req, tx, &cancel);
    let rx_fut = async {
        let mut deltas = 0usize;
        while let Some(ev) = rx.recv().await {
            if matches!(ev, StreamEvent::TextDelta { .. }) {
                if first_token_ms.is_none() {
                    first_token_ms = Some(started.elapsed().as_secs_f64() * 1000.0);
                }
                deltas += 1;
            }
        }
        deltas
    };
    let (resp_res, deltas) = tokio::join!(exec_fut, rx_fut);
    let resp = resp_res.expect("Local Ollama stream_events failed");
    assert!(deltas >= 1);
    assert!(!resp.content.trim().is_empty());
    println!(
        "LIVE_PASS ollama model={} ttft_ms={:.1} total_ms={:.1} deltas={}",
        resp.model,
        first_token_ms.unwrap_or(resp.duration_ms),
        resp.duration_ms,
        deltas
    );
}
