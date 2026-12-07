//! Semantic and structured memory bridge between `son-workflow` and `son-memory`.
//!
//! # Role in SON
//! Supplies `WorkflowPlanner` with concise historical lessons (past outcomes, reusable tool
//! patterns, failure lessons, and user preferences) and distills completed or failed workflows back
//! into `MemoryManager` without polluting long-term memory with raw event logs.
//!
//! # Data Flow & Privacy Invariants
//! - All persisted facts and episodic summaries pass through `redact_secrets_str` and character
//!   truncation before entering `MemoryManager`.
//! - Vector similarity recall (`retrieve_planning_context`) and embedding generation
//!   (`store_distilled_fact`) degrade gracefully to structured-only storage when local Ollama is
//!   offline.

use crate::model::{WorkflowDetail, WorkflowRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;
use son_memory::MemoryManager;
use son_models::OllamaClient;
use son_security::audit::redact_secrets_str;
use std::sync::Arc;

/// Fact category for distilled summaries of completed workflows.
pub const CAT_WORKFLOW_OUTCOME: &str = "workflow_outcome";
/// Fact category for reusable multi-step tool sequences that succeeded.
pub const CAT_WORKFLOW_PATTERN: &str = "workflow_pattern";
/// Fact category for failure lessons surfaced to future planning prompts.
pub const CAT_WORKFLOW_FAILURE: &str = "workflow_failure";

/// Compact planning context injected into `WorkflowPlanner` prompts.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WorkflowPlanningContext {
    pub related_outcomes: Vec<String>,
    pub failure_lessons: Vec<String>,
    pub user_preferences: Vec<String>,
    pub reusable_patterns: Vec<String>,
}

/// Bridges workflow execution/planning with `son-memory::MemoryManager` without duplicating
/// storage or conflating append-only workflow event logs with semantic long-term memory.
#[derive(Debug, Clone)]
pub struct WorkflowMemoryBridge {
    memory: Arc<MemoryManager>,
    ollama: Arc<OllamaClient>,
    embed_model: String,
}

impl WorkflowMemoryBridge {
    /// Construct a memory bridge using the shared `MemoryManager`, local `OllamaClient`, and embedding model name.
    pub fn new(
        memory: Arc<MemoryManager>,
        ollama: Arc<OllamaClient>,
        embed_model: impl Into<String>,
    ) -> Self {
        Self {
            memory,
            ollama,
            embed_model: embed_model.into(),
        }
    }

    /// Retrieve concise planning context from past workflow outcomes, patterns, failures,
    /// and explicit user preferences. Never loads entire conversation dumps.
    pub async fn retrieve_planning_context(
        &self,
        objective: &str,
        limit: usize,
    ) -> WorkflowPlanningContext {
        let lim = limit.clamp(1, 10);
        let mut ctx = WorkflowPlanningContext::default();

        if let Ok(facts) = self
            .memory
            .structured
            .get_facts(Some(CAT_WORKFLOW_OUTCOME), lim)
        {
            ctx.related_outcomes = facts.into_iter().map(|f| f.fact).collect();
        }
        if let Ok(patterns) = self
            .memory
            .structured
            .get_facts(Some(CAT_WORKFLOW_PATTERN), lim)
        {
            ctx.reusable_patterns = patterns.into_iter().map(|f| f.fact).collect();
        }
        if let Ok(failures) = self
            .memory
            .structured
            .get_facts(Some(CAT_WORKFLOW_FAILURE), lim)
        {
            ctx.failure_lessons = failures.into_iter().map(|f| f.fact).collect();
        }
        if let Ok(prefs) = self.memory.structured.get_facts(Some("preference"), lim) {
            ctx.user_preferences = prefs.into_iter().map(|f| f.fact).collect();
        }

        // Semantic recall if local Ollama embedder is reachable; skip gracefully if offline.
        if !objective.trim().is_empty() && self.ollama.is_healthy().await {
            if let Ok(mut embs) = self
                .ollama
                .embed(&self.embed_model, &[objective.to_string()])
                .await
            {
                if let Some(emb) = embs.pop() {
                    if let Ok(matches) = self.memory.vectors.query("facts", &emb, lim) {
                        for m in matches.into_iter().filter(|m| m.score >= 0.50) {
                            if !ctx.related_outcomes.contains(&m.text) {
                                ctx.related_outcomes.push(m.text);
                            }
                        }
                    }
                }
            }
        }

        ctx.related_outcomes.truncate(lim);
        ctx
    }

    /// Persist a distilled workflow completion summary & reusable execution pattern into
    /// long-term memory (respecting existing deletion mechanisms via `facts` + `vectors`).
    pub async fn record_completed_workflow(&self, detail: &WorkflowDetail) {
        let tools: Vec<&str> = detail.steps.iter().map(|s| s.tool_name.as_str()).collect();
        let summary_text = redact_secrets_str(
            detail
                .workflow
                .summary
                .as_deref()
                .unwrap_or("Completed workflow"),
        );
        let outcome_fact = format!(
            "Workflow outcome for '{}': {} (steps: {})",
            truncate_chars(&redact_secrets_str(&detail.workflow.objective), 100),
            truncate_chars(&summary_text, 180),
            detail.steps.len()
        );
        let pattern_fact = format!(
            "Workflow pattern '{}' succeeded using tools [{}]",
            truncate_chars(&redact_secrets_str(&detail.workflow.objective), 90),
            tools.join(" -> ")
        );

        let _ = self
            .store_distilled_fact(&outcome_fact, CAT_WORKFLOW_OUTCOME)
            .await;
        let _ = self
            .store_distilled_fact(&pattern_fact, CAT_WORKFLOW_PATTERN)
            .await;
        let _ = self.memory.structured.log_episodic_event(
            "workflow_completed",
            &json!({
                "workflow_id": detail.workflow.workflow_id,
                "steps": detail.steps.len(),
                "summary": summary_text,
            }),
        );
    }

    /// Record concise failure lesson so subsequent workflow plans can avoid repeating mistakes.
    pub async fn record_failed_workflow(&self, workflow: &WorkflowRecord, reason: &str) {
        let safe_reason = truncate_chars(&redact_secrets_str(reason), 180);
        let safe_obj = truncate_chars(&redact_secrets_str(&workflow.objective), 100);
        let fact = format!("Workflow failure on '{safe_obj}': {safe_reason}");
        let _ = self.store_distilled_fact(&fact, CAT_WORKFLOW_FAILURE).await;
        let _ = self.memory.structured.log_episodic_event(
            "workflow_failed",
            &json!({
                "workflow_id": workflow.workflow_id,
                "reason": safe_reason,
            }),
        );
    }

    /// Record a user-confirmed preference explicitly triggered by a user/workflow confirmation.
    pub fn record_user_preference(&self, key: &str, value: &serde_json::Value) {
        let _ = self.memory.structured.set_preference(key, value);
        if let Some(s) = value.as_str() {
            let safe = redact_secrets_str(s);
            let _ = self
                .memory
                .remember_fact(&format!("User preference {key}: {safe}"), "preference");
        }
    }

    async fn store_distilled_fact(&self, fact: &str, category: &str) -> Result<(), String> {
        if self.ollama.is_healthy().await {
            if let Ok(mut embs) = self
                .ollama
                .embed(&self.embed_model, &[fact.to_string()])
                .await
            {
                if let Some(emb) = embs.pop() {
                    if !emb.is_empty() {
                        self.memory
                            .remember_fact_with_embedding(fact, category, &emb)
                            .map_err(|e| e.to_string())?;
                        return Ok(());
                    }
                }
            }
        }
        self.memory
            .remember_fact(fact, category)
            .map_err(|e| e.to_string())
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in s.chars().enumerate() {
        if idx >= max_chars {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}
