//! Hardware-aware structured workflow planner (`WorkflowPlanner`).
//!
//! # Role in SON
//! Translates a natural-language objective plus distilled `WorkflowPlanningContext` into a
//! structured `WorkflowPlan` DAG using strictly local inference (Ollama) or deterministic offline
//! diagnostic templates—never silently falling back to cloud APIs.
//!
//! # Data Flow
//! 1. `select_local_model` checks `GpuManager` VRAM usage against the 95% hardware ceiling and
//!    picks an installed non-embedding/non-whisper chat model from Ollama.
//! 2. `generate_plan` builds a constrained prompt listing enabled tools from
//!    `DefensiveToolRegistry`, runs `ollama.chat` under timeout and `CancellationToken`, extracts
//!    the `{...}` JSON plan, and stamps `schema_version` and `planner_model`.
//! 3. When Ollama is offline or errors on supported diagnostic prompts, `try_deterministic_plan`
//!    synthesizes a safe local inspection plan.
//!
//! # Invariants
//! - Planner output is untrusted until normalized and checked by `PlanValidator::validate`.
//! - `extract_json_object` tracks string/escape state so braces inside JSON string values never
//!   truncate the extracted plan prematurely.

use crate::error::WorkflowError;
use crate::memory_bridge::WorkflowPlanningContext;
use crate::model::{
    CompletionCondition, WorkflowPlan, WorkflowStepSpec, CURRENT_PLAN_SCHEMA_VERSION,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use son_models::{model_tag_matches, ChatMessage, ChatRequest, GpuManager, OllamaClient};
use son_tools::DefensiveToolRegistry;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Configuration controlling local planner model selection, timeouts, and context size.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowPlannerConfig {
    pub default_model: String,
    pub preferred_models: Vec<String>,
    pub planner_timeout_secs: f64,
    pub context_window: usize,
    pub temperature: f32,
}

impl Default for WorkflowPlannerConfig {
    fn default() -> Self {
        Self {
            default_model: "Qwen3:8b".to_string(),
            preferred_models: vec![
                "Qwen3:8b".to_string(),
                "mimo-v2.6".to_string(),
                "qwen3.5:4b".to_string(),
            ],
            planner_timeout_secs: 45.0,
            context_window: 4096,
            temperature: 0.1,
        }
    }
}

/// Output returned by `WorkflowPlanner::generate_plan`, including latency and fallback metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanGenerationResult {
    pub plan: WorkflowPlan,
    pub model_used: String,
    pub used_deterministic_fallback: bool,
    pub planner_latency_ms: f64,
}

/// Hardware-aware structured workflow planner using local Ollama inference with strict
/// JSON output and deterministic offline task handling (never silently calling cloud APIs).
#[derive(Debug, Clone)]
pub struct WorkflowPlanner {
    config: WorkflowPlannerConfig,
}

impl Default for WorkflowPlanner {
    fn default() -> Self {
        Self::new(WorkflowPlannerConfig::default())
    }
}

impl WorkflowPlanner {
    pub fn new(config: WorkflowPlannerConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &WorkflowPlannerConfig {
        &self.config
    }

    /// Choose ONE locally installed model respecting the RTX 4060 8 GB VRAM ceiling.
    pub async fn select_local_model(
        &self,
        ollama: &OllamaClient,
        gpu: &GpuManager,
        requested_model: Option<&str>,
    ) -> Result<String, WorkflowError> {
        let gpu_snap = gpu.snapshot();
        if !gpu_snap.within_95pct_ceiling {
            return Err(WorkflowError::PlanningFailed(format!(
                "VRAM usage ({:.1}%) exceeds 95% hardware ceiling on {}.",
                gpu_snap.vram_used_percent, gpu_snap.device_name
            )));
        }

        if !ollama.is_healthy().await {
            return Err(WorkflowError::PlanningFailed(
                "Local Ollama server is unavailable.".to_string(),
            ));
        }

        let installed = ollama
            .list_models()
            .await
            .map_err(|e| WorkflowError::PlanningFailed(e.to_string()))?;

        if let Some(req) = requested_model {
            if let Some(matched) = installed.iter().find(|m| model_tag_matches(m, req)) {
                return Ok(matched.clone());
            }
        }
        if let Some(matched) = installed
            .iter()
            .find(|m| model_tag_matches(m, &self.config.default_model))
        {
            return Ok(matched.clone());
        }
        for candidate in &self.config.preferred_models {
            if let Some(matched) = installed.iter().find(|m| model_tag_matches(m, candidate)) {
                return Ok(matched.clone());
            }
        }
        installed
            .into_iter()
            .find(|m| !m.contains("embed") && !m.contains("whisper"))
            .ok_or_else(|| {
                WorkflowError::PlanningFailed(
                    "No suitable local chat/planner model is installed in Ollama.".to_string(),
                )
            })
    }

    /// Generate a structured `WorkflowPlan` for `objective` using either:
    /// 1) Deterministic local task synthesis when matched or Ollama is unavailable, OR
    /// 2) Local Ollama JSON planning with timeout + cancellation + zero cloud fallback.
    #[allow(clippy::too_many_arguments)]
    pub async fn generate_plan(
        &self,
        objective: &str,
        context: &WorkflowPlanningContext,
        registry: &DefensiveToolRegistry,
        ollama: &OllamaClient,
        gpu: &GpuManager,
        preferred_model: Option<&str>,
        previous_failure: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<PlanGenerationResult, WorkflowError> {
        let started = std::time::Instant::now();

        // Check deterministic plan first for explicitly structured offline/repeatable tasks
        // ONLY when Ollama is unavailable OR when objective matches deterministic harmless workflows
        // and no previous revision requested creative replanning.
        let ollama_ok = ollama.is_healthy().await;
        if previous_failure.is_none() && !ollama_ok {
            if let Some(plan) = try_deterministic_plan(objective, registry) {
                return Ok(PlanGenerationResult {
                    plan,
                    model_used: "deterministic_offline".to_string(),
                    used_deterministic_fallback: true,
                    planner_latency_ms: started.elapsed().as_secs_f64() * 1000.0,
                });
            }
        }

        if !ollama_ok {
            return Err(WorkflowError::PlanningFailed(
                "Local Ollama inference is unavailable and this objective does not match a deterministic offline workflow template. Cloud fallback is disabled."
                    .to_string(),
            ));
        }

        let model = self
            .select_local_model(ollama, gpu, preferred_model)
            .await?;
        let prompt = build_planner_prompt(objective, context, registry, previous_failure);
        let req = ChatRequest {
            model: model.clone(),
            messages: vec![
                ChatMessage::system(
                    "You are SON V4's structured workflow planner. Respond ONLY with valid JSON matching schema_version \"1.0\". \
                     Never invent tools that are not listed in AVAILABLE_TOOLS. Never emit raw shell commands unless using a registered tool.",
                ),
                ChatMessage::user(prompt),
            ],
            tools: Vec::new(),
            temperature: self.config.temperature,
            num_ctx: self.config.context_window,
            think: Some(false),
        };

        let timeout = Duration::from_secs_f64(self.config.planner_timeout_secs.clamp(5.0, 180.0));
        let chat_fut = ollama.chat(&req);
        let response = tokio::select! {
            _ = cancel.cancelled() => {
                return Err(WorkflowError::PlanningFailed("Workflow planning cancelled by user/shutdown.".to_string()));
            }
            res = tokio::time::timeout(timeout, chat_fut) => {
                match res {
                    Ok(Ok(r)) => r,
                    Ok(Err(e)) => {
                        if let Some(det) = try_deterministic_plan(objective, registry) {
                            return Ok(PlanGenerationResult {
                                plan: det,
                                model_used: "deterministic_offline".to_string(),
                                used_deterministic_fallback: true,
                                planner_latency_ms: started.elapsed().as_secs_f64() * 1000.0,
                            });
                        }
                        return Err(WorkflowError::PlanningFailed(format!("Ollama planning error: {e}")));
                    }
                    Err(_) => {
                        return Err(WorkflowError::PlanningFailed(format!(
                            "Planner timed out after {:.1}s using model '{model}'.",
                            timeout.as_secs_f64()
                        )));
                    }
                }
            }
        };

        let json_str = extract_json_object(&response.message.content).ok_or_else(|| {
            WorkflowError::PlanningFailed(
                "Model response did not contain a valid JSON plan object.".to_string(),
            )
        })?;

        let mut plan: WorkflowPlan = serde_json::from_str(&json_str).map_err(|e| {
            WorkflowError::PlanningFailed(format!("Malformed planner JSON schema: {e}"))
        })?;
        if plan.schema_version.is_empty() {
            plan.schema_version = CURRENT_PLAN_SCHEMA_VERSION.to_string();
        }
        plan.planner_model = model.clone();

        Ok(PlanGenerationResult {
            plan,
            model_used: model,
            used_deterministic_fallback: false,
            planner_latency_ms: started.elapsed().as_secs_f64() * 1000.0,
        })
    }
}

// Serialize up to 35 enabled tool schemas plus distilled context into a single JSON-only prompt.
fn build_planner_prompt(
    objective: &str,
    context: &WorkflowPlanningContext,
    registry: &DefensiveToolRegistry,
    previous_failure: Option<&str>,
) -> String {
    let tools: Vec<_> = registry
        .list_definitions()
        .into_iter()
        .filter(|d| d.enabled)
        .take(35)
        .map(|d| {
            let params: Vec<String> = d
                .parameters
                .iter()
                .map(|(k, v)| format!("{k}:{}", v.param_type))
                .collect();
            json!({
                "name": d.name,
                "description": d.description,
                "risk": d.risk_tier.as_str(),
                "params": params,
                "required": d.required,
            })
        })
        .collect();

    let tools_json = serde_json::to_string_pretty(&tools).unwrap_or_else(|_| "[]".to_string());
    let ctx_json = serde_json::to_string(context).unwrap_or_else(|_| "{}".to_string());
    let revision_note = previous_failure
        .map(|f| format!("\nPREVIOUS_FAILURE_TO_FIX:\n{f}\n"))
        .unwrap_or_default();

    format!(
        "OBJECTIVE:\n{objective}\n{revision_note}\nRELEVANT_CONTEXT:\n{ctx_json}\n\nAVAILABLE_TOOLS:\n{tools_json}\n\n\
        Return strictly a single JSON object matching this exact shape:\n\
        {{\"schema_version\":\"1.0\",\"summary\":\"...\",\"steps\":[{{\"step_id\":\"step_1\",\"title\":\"...\",\"description\":\"...\",\"tool_name\":\"exact_tool_name\",\"arguments\":{{}},\"dependencies\":[],\"expected_result\":\"...\",\"risk_tier\":\"low\",\"requires_approval\":false,\"retry_eligible\":true,\"idempotent\":true,\"max_retries\":1,\"timeout_seconds\":15.0,\"required\":true,\"completion_condition\":{{\"type\":\"non_empty_output\"}}}}]}}"
    )
}

/// Robustly extract a top-level `{...}` JSON object even if the model wraps it in markdown fences.
pub fn extract_json_object(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let stripped = if let Some(rest) = trimmed.strip_prefix("```json") {
        rest.trim_end_matches("```").trim()
    } else if let Some(rest) = trimmed.strip_prefix("```") {
        rest.trim_end_matches("```").trim()
    } else {
        trimmed
    };

    if stripped.starts_with('{') && stripped.ends_with('}') {
        return Some(stripped.to_string());
    }

    // Strip optional markdown code fences and scan balanced braces while respecting JSON strings/escapes.
    let start = stripped.find('{')?;
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    for (idx, ch) in stripped[start..].char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(stripped[start..=start + idx].to_string());
                }
            }
            _ => {}
        }
    }
    None
}

/// Deterministic offline planner supporting well-known safe diagnostics and local
/// inspect -> read -> summarize workflows without calling an LLM or cloud service.
pub fn try_deterministic_plan(
    objective: &str,
    registry: &DefensiveToolRegistry,
) -> Option<WorkflowPlan> {
    let lower = objective.to_lowercase();
    let has = |name: &str| registry.get_definition(name).is_some_and(|d| d.enabled);

    // Deterministic harmless multi-step diagnostic workflow:
    // Inspect system + open windows (or files) safely in parallel/sequence.
    if (lower.contains("system") && lower.contains("window"))
        || lower.contains("workspace health check")
        || lower.contains("diagnostic workflow")
    {
        let mut steps = Vec::new();
        if has("get_system_info") {
            steps.push(WorkflowStepSpec {
                step_id: "step_sys".to_string(),
                title: "Inspect system telemetry".to_string(),
                description: "Read CPU, RAM, and Windows host status".to_string(),
                tool_name: "get_system_info".to_string(),
                arguments: json!({}),
                dependencies: vec![],
                expected_result: "Host hardware status JSON".to_string(),
                risk_tier: "low".to_string(),
                requires_approval: false,
                retry_eligible: true,
                idempotent: true,
                max_retries: 2,
                timeout_seconds: 15.0,
                required: true,
                completion_condition: CompletionCondition::NonEmptyOutput,
            });
        }
        if has("list_open_windows") {
            steps.push(WorkflowStepSpec {
                step_id: "step_windows".to_string(),
                title: "Inspect open windows".to_string(),
                description: "Enumerate active top-level Windows desktop applications".to_string(),
                tool_name: "list_open_windows".to_string(),
                arguments: json!({}),
                dependencies: vec![],
                expected_result: "Active windows list".to_string(),
                risk_tier: "low".to_string(),
                requires_approval: false,
                retry_eligible: true,
                idempotent: true,
                max_retries: 1,
                timeout_seconds: 15.0,
                required: true,
                completion_condition: CompletionCondition::ToolSuccess,
            });
        }
        if has("git_status") {
            let deps = if steps.is_empty() {
                vec![]
            } else {
                vec![steps[0].step_id.clone()]
            };
            steps.push(WorkflowStepSpec {
                step_id: "step_git".to_string(),
                title: "Check repository status".to_string(),
                description: "Verify local repository working tree status cleanly".to_string(),
                tool_name: "git_status".to_string(),
                arguments: json!({}),
                dependencies: deps,
                expected_result: "Git status summary".to_string(),
                risk_tier: "low".to_string(),
                requires_approval: false,
                retry_eligible: true,
                idempotent: true,
                max_retries: 1,
                timeout_seconds: 15.0,
                required: false,
                completion_condition: CompletionCondition::ToolSuccess,
            });
        }
        if !steps.is_empty() {
            return Some(WorkflowPlan {
                schema_version: CURRENT_PLAN_SCHEMA_VERSION.to_string(),
                planner_model: "deterministic_offline".to_string(),
                summary: "Deterministic local system & window inspection workflow".to_string(),
                steps,
            });
        }
    }

    if (lower.contains("system info") || lower.contains("hardware status"))
        && has("get_system_info")
    {
        return Some(WorkflowPlan {
            schema_version: CURRENT_PLAN_SCHEMA_VERSION.to_string(),
            planner_model: "deterministic_offline".to_string(),
            summary: "Check system and hardware telemetry".to_string(),
            steps: vec![WorkflowStepSpec {
                step_id: "step_1".to_string(),
                title: "Read system telemetry".to_string(),
                description: "Gather host CPU and RAM telemetry".to_string(),
                tool_name: "get_system_info".to_string(),
                arguments: json!({}),
                dependencies: vec![],
                expected_result: "Hardware telemetry".to_string(),
                risk_tier: "low".to_string(),
                requires_approval: false,
                retry_eligible: true,
                idempotent: true,
                max_retries: 1,
                timeout_seconds: 15.0,
                required: true,
                completion_condition: CompletionCondition::NonEmptyOutput,
            }],
        });
    }

    None
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn extracts_fenced_json_cleanly() {
        let raw = "Sure, here is your plan:\n```json\n{\"schema_version\":\"1.0\",\"summary\":\"hi\",\"steps\":[]}\n```";
        let extracted = extract_json_object(raw).expect("json");
        assert!(extracted.starts_with("{\"schema_version\":\"1.0\""));
    }
}
