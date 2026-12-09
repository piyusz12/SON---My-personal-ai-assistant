//! SON V6.0 Unified Modular Agent Engine (`son-core::agent_engine`).
//!
//! Decomposes agent reasoning and action execution into explicit, testable stages:
//! 1. `AgentIntentResolver` (+ `detect_clarification_need`)
//! 2. `AgentContextBuilder` (+ `work_context`, `project_context`, memory, skills)
//! 3. `AgentPlanner` (`AgentPlan`, `AgentStep`, dependencies, idempotency, verification rules)
//! 4. `PolicyMediator` (enforces `AgentMode` & `SecurityPolicyEngine` boundaries)
//! 5. `ToolOrchestrator` (+ `AgentLoopLimits` & `AgentLoopGuard`)
//! 6. `ToolObserver`
//! 7. `OutcomeVerifier` (post-action disk/state/response verification)
//! 8. `RecoveryManager`
//! 9. `ResponseComposer`
//!
//! Invariant: The model proposes tool calls and plans; Rust owns state, limits,
//! security boundaries, verification, and durable auditing.

use crate::contracts::{ActionResult, InterfaceRequest};
use crate::intent_router::{IntentClassification, IntentRouter, IntentType};
use crate::skills::SkillsManager;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use son_execution::{ExecutionResult, ExecutionStatus};
use son_memory::MemoryContextBundle;
use son_profiles::{AgentMode, ProfileRecord, PromptBuilder};
use son_providers::{TaskRole, TokenUsage};
use son_security::audit::{AuditEventInput, SecurityAuditLogger};
use son_tools::DefensiveToolRegistry;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

// ============================================================================
// 1. Loop Controls, Budgets & Termination Reasons
// ============================================================================

/// Explicit resource and safety bounds governing one `AgentEngine` execution run.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AgentLoopLimits {
    pub max_iterations: usize,
    pub wall_clock_deadline_secs: u64,
    pub token_budget: Option<u64>,
    pub monetary_budget_usd: Option<f64>,
    pub max_tool_calls: usize,
    pub max_retries_per_step: usize,
    pub default_step_timeout_secs: u64,
}

impl Default for AgentLoopLimits {
    fn default() -> Self {
        Self {
            max_iterations: 8,
            wall_clock_deadline_secs: 180,
            token_budget: None,
            monetary_budget_usd: None,
            max_tool_calls: 24,
            max_retries_per_step: 2,
            default_step_timeout_secs: 45,
        }
    }
}

impl AgentLoopLimits {
    /// Construct conservative limits suitable for desktop coworker tasks.
    pub fn clamped(mut self) -> Self {
        self.max_iterations = self.max_iterations.clamp(1, 16);
        self.wall_clock_deadline_secs = self.wall_clock_deadline_secs.clamp(5, 3600);
        self.max_tool_calls = self.max_tool_calls.clamp(1, 64);
        self.max_retries_per_step = self.max_retries_per_step.clamp(0, 5);
        self.default_step_timeout_secs = self.default_step_timeout_secs.clamp(5, 600);
        self
    }

    /// Derive limits honoring optional request metadata overrides within safe server caps.
    pub fn from_request_metadata(req: &InterfaceRequest, default_turns: usize) -> Self {
        let mut limits = Self {
            max_iterations: default_turns.clamp(1, 12),
            ..Self::default()
        };
        if let Some(v) = req.metadata.get("max_tool_turns").and_then(|v| v.as_u64()) {
            limits.max_iterations = (v as usize).clamp(1, 16);
        }
        if let Some(v) = req.metadata.get("wall_clock_deadline_secs").and_then(|v| v.as_u64()) {
            limits.wall_clock_deadline_secs = v.clamp(5, 3600);
        }
        if let Some(v) = req.metadata.get("token_budget").and_then(|v| v.as_u64()) {
            limits.token_budget = Some(v.max(1));
        }
        if let Some(v) = req.metadata.get("monetary_budget_usd").and_then(|v| v.as_f64()) {
            if v.is_finite() && v > 0.0 {
                limits.monetary_budget_usd = Some(v);
            }
        }
        if let Some(v) = req.metadata.get("max_tool_calls").and_then(|v| v.as_u64()) {
            limits.max_tool_calls = (v as usize).clamp(1, 64);
        }
        limits.clamped()
    }
}

/// Deterministic explanation for why the agent execution loop exited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopTerminationReason {
    Completed,
    ClarificationRequired,
    ApprovalRequired,
    PolicyDenied,
    MaxIterationsReached,
    WallClockDeadlineExceeded,
    TokenBudgetExceeded,
    MonetaryBudgetExceeded,
    MaxToolCallsReached,
    MaxRetriesExceeded,
    CancelledByOperator,
    ProviderError,
}

impl LoopTerminationReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::ClarificationRequired => "clarification_required",
            Self::ApprovalRequired => "approval_required",
            Self::PolicyDenied => "policy_denied",
            Self::MaxIterationsReached => "max_iterations_reached",
            Self::WallClockDeadlineExceeded => "wall_clock_deadline_exceeded",
            Self::TokenBudgetExceeded => "token_budget_exceeded",
            Self::MonetaryBudgetExceeded => "monetary_budget_exceeded",
            Self::MaxToolCallsReached => "max_tool_calls_reached",
            Self::MaxRetriesExceeded => "max_retries_exceeded",
            Self::CancelledByOperator => "cancelled_by_operator",
            Self::ProviderError => "provider_error",
        }
    }

    pub fn user_notice(self) -> &'static str {
        match self {
            Self::Completed => "Task completed.",
            Self::ClarificationRequired => "Clarification needed before taking action.",
            Self::ApprovalRequired => "Explicit operator approval required.",
            Self::PolicyDenied => "Blocked by active security or agent-mode policy.",
            Self::MaxIterationsReached => "Stopped after reaching the maximum reasoning iteration limit.",
            Self::WallClockDeadlineExceeded => "Stopped because the task wall-clock deadline expired.",
            Self::TokenBudgetExceeded => "Stopped because the configured token budget was reached.",
            Self::MonetaryBudgetExceeded => "Stopped because the configured monetary spend budget was reached.",
            Self::MaxToolCallsReached => "Stopped after reaching the maximum tool invocation limit.",
            Self::MaxRetriesExceeded => "Stopped after exhausting step retry attempts.",
            Self::CancelledByOperator => "Generation cancelled by operator.",
            Self::ProviderError => "Stopped due to an AI provider failure.",
        }
    }
}

/// Live accounting state enforcing `AgentLoopLimits` on every turn and tool call.
#[derive(Debug, Clone)]
pub struct AgentLoopGuard {
    pub limits: AgentLoopLimits,
    started_at: Instant,
    pub iterations_used: usize,
    pub tool_calls_used: usize,
    pub total_tokens_used: u64,
    pub total_cost_usd: f64,
    pub termination_reason: LoopTerminationReason,
}

impl AgentLoopGuard {
    pub fn new(limits: AgentLoopLimits) -> Self {
        Self {
            limits: limits.clamped(),
            started_at: Instant::now(),
            iterations_used: 0,
            tool_calls_used: 0,
            total_tokens_used: 0,
            total_cost_usd: 0.0,
            termination_reason: LoopTerminationReason::Completed,
        }
    }

    #[cfg(test)]
    pub fn with_elapsed(mut self, elapsed: Duration) -> Self {
        self.started_at = Instant::now()
            .checked_sub(elapsed)
            .unwrap_or_else(Instant::now);
        self
    }

    /// Check iteration, deadline, token/cost budget, and cancellation BEFORE starting another LLM turn.
    pub fn begin_iteration(
        &mut self,
        cancel: &CancellationToken,
    ) -> Result<usize, LoopTerminationReason> {
        if cancel.is_cancelled() {
            self.termination_reason = LoopTerminationReason::CancelledByOperator;
            return Err(LoopTerminationReason::CancelledByOperator);
        }
        if self.started_at.elapsed() >= Duration::from_secs(self.limits.wall_clock_deadline_secs) {
            self.termination_reason = LoopTerminationReason::WallClockDeadlineExceeded;
            return Err(LoopTerminationReason::WallClockDeadlineExceeded);
        }
        if let Some(budget) = self.limits.token_budget {
            if self.total_tokens_used >= budget {
                self.termination_reason = LoopTerminationReason::TokenBudgetExceeded;
                return Err(LoopTerminationReason::TokenBudgetExceeded);
            }
        }
        if let Some(cost_cap) = self.limits.monetary_budget_usd {
            if self.total_cost_usd >= cost_cap {
                self.termination_reason = LoopTerminationReason::MonetaryBudgetExceeded;
                return Err(LoopTerminationReason::MonetaryBudgetExceeded);
            }
        }
        if self.iterations_used >= self.limits.max_iterations {
            self.termination_reason = LoopTerminationReason::MaxIterationsReached;
            return Err(LoopTerminationReason::MaxIterationsReached);
        }
        self.iterations_used += 1;
        Ok(self.iterations_used)
    }

    /// Record token & spend usage from a model turn and fail if budget is now exhausted.
    pub fn record_usage(
        &mut self,
        usage: &TokenUsage,
        estimated_cost_usd: Option<f64>,
    ) -> Result<(), LoopTerminationReason> {
        let turn_tokens = usage.input_tokens.unwrap_or(0) + usage.output_tokens.unwrap_or(0);
        self.total_tokens_used = self.total_tokens_used.saturating_add(turn_tokens);
        if let Some(cost) = estimated_cost_usd {
            if cost.is_finite() && cost > 0.0 {
                self.total_cost_usd += cost;
            }
        }
        if let Some(budget) = self.limits.token_budget {
            if self.total_tokens_used > budget {
                self.termination_reason = LoopTerminationReason::TokenBudgetExceeded;
                return Err(LoopTerminationReason::TokenBudgetExceeded);
            }
        }
        if let Some(cost_cap) = self.limits.monetary_budget_usd {
            if self.total_cost_usd > cost_cap {
                self.termination_reason = LoopTerminationReason::MonetaryBudgetExceeded;
                return Err(LoopTerminationReason::MonetaryBudgetExceeded);
            }
        }
        Ok(())
    }

    /// Reserve one tool-call slot; returns `MaxToolCallsReached` once `max_tool_calls` is exceeded.
    pub fn reserve_tool_call(
        &mut self,
        cancel: &CancellationToken,
    ) -> Result<(), LoopTerminationReason> {
        if cancel.is_cancelled() {
            self.termination_reason = LoopTerminationReason::CancelledByOperator;
            return Err(LoopTerminationReason::CancelledByOperator);
        }
        if self.started_at.elapsed() >= Duration::from_secs(self.limits.wall_clock_deadline_secs) {
            self.termination_reason = LoopTerminationReason::WallClockDeadlineExceeded;
            return Err(LoopTerminationReason::WallClockDeadlineExceeded);
        }
        if self.tool_calls_used >= self.limits.max_tool_calls {
            self.termination_reason = LoopTerminationReason::MaxToolCallsReached;
            return Err(LoopTerminationReason::MaxToolCallsReached);
        }
        self.tool_calls_used += 1;
        Ok(())
    }

    pub fn elapsed_ms(&self) -> f64 {
        (self.started_at.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0
    }
}

// ============================================================================
// 2. Stage 1 — Intent Resolution & Clarification Ambiguity Detection
// ============================================================================

/// Structured clarification prompt raised when a high-impact or ambiguous request omits required targets.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClarificationRequest {
    pub reason: String,
    pub missing_fields: Vec<String>,
    pub questions: Vec<String>,
}

/// Output of `AgentIntentResolver`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedIntent {
    pub classification: IntentClassification,
    pub task_role: TaskRole,
    pub agent_mode: AgentMode,
    pub needs_tools: bool,
    pub is_destructive_or_external: bool,
    pub clarification: Option<ClarificationRequest>,
}

/// Stage 1 component: classifies user intent, selects `TaskRole`, and catches underspecified high-risk requests.
#[derive(Debug, Default)]
pub struct AgentIntentResolver;

impl AgentIntentResolver {
    pub fn resolve(
        req: &InterfaceRequest,
        agent_mode: AgentMode,
        profile: &ProfileRecord,
    ) -> ResolvedIntent {
        let classification = IntentRouter::classify(&req.message);
        let lower = req.message.to_ascii_lowercase();
        let task_role = infer_task_role(&lower, &classification, agent_mode);
        let is_destructive_or_external = looks_high_impact(&lower);

        let skip_clarification = req
            .metadata
            .get("skip_clarification")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            || req.metadata.contains_key("clarification_answer");

        let clarification = if skip_clarification || agent_mode == AgentMode::Ask {
            None
        } else {
            Self::detect_clarification_need(&req.message, profile)
        };

        let needs_tools =
            agent_mode != AgentMode::Ask && classification.intent != IntentType::Chat;

        ResolvedIntent {
            classification,
            task_role,
            agent_mode,
            needs_tools,
            is_destructive_or_external,
            clarification,
        }
    }

    /// Detect genuinely ambiguous / high-risk delegation prompts before side-effect execution.
    pub fn detect_clarification_need(
        prompt: &str,
        _profile: &ProfileRecord,
    ) -> Option<ClarificationRequest> {
        let trimmed = prompt.trim();
        if trimmed.is_empty() {
            return Some(ClarificationRequest {
                reason: "Request text is empty.".to_string(),
                missing_fields: vec!["task_goal".to_string()],
                questions: vec!["What would you like me to help you with?".to_string()],
            });
        }
        let lower = trimmed.to_ascii_lowercase();

        // Do not ask clarifying questions on self-contained informational/read prompts or path-anchored requests.
        let has_windows_or_unix_path = trimmed.contains(":\\")
            || trimmed.contains(":/")
            || trimmed.contains("\\\\")
            || trimmed.starts_with('/')
            || trimmed.contains("c:/")
            || trimmed.contains("c:\\");
        let has_email_or_handle = trimmed.contains('@');
        let has_url = lower.contains("http://") || lower.contains("https://");

        // Case 1: Destructive file cleanup / deletion without an explicit path or target folder.
        let is_file_cleanup = (lower.contains("clean up")
            || lower.contains("cleanup")
            || lower.contains("delete")
            || lower.contains("remove")
            || lower.contains("wipe")
            || lower.contains("purge"))
            && (lower.contains("file")
                || lower.contains("folder")
                || lower.contains("directory")
                || lower.contains("disk")
                || lower.contains("desktop")
                || lower.contains("downloads"));
        let mentions_named_folder = lower.contains("desktop")
            || lower.contains("downloads")
            || lower.contains("documents")
            || lower.contains("temp");
        if is_file_cleanup && !has_windows_or_unix_path && !mentions_named_folder {
            return Some(ClarificationRequest {
                reason: "File deletion or cleanup requested without specifying which folder or criteria to target.".to_string(),
                missing_fields: vec!["target_directory".to_string(), "deletion_criteria".to_string()],
                questions: vec![
                    "Which exact folder path should I inspect?".to_string(),
                    "Should I list matching files for review first or move old files rather than deleting permanently?".to_string(),
                ],
            });
        }

        // Case 2: Sending emails / messages without recipient + content/subject.
        let is_send_comm = (lower.starts_with("send ")
            || lower.contains(" send an email")
            || lower.contains(" send email")
            || lower.contains(" email ")
            || lower.contains(" message ")
            || lower.contains(" slack "))
            && (lower.contains("email")
                || lower.contains("mail")
                || lower.contains("message")
                || lower.contains("dm"));
        let has_explicit_body = lower.contains("saying")
            || lower.contains("with body")
            || lower.contains("subject")
            || trimmed.contains('"')
            || trimmed.contains(':');
        if is_send_comm && (!has_email_or_handle || !has_explicit_body) && trimmed.len() < 90 {
            let mut missing = Vec::new();
            let mut questions = Vec::new();
            if !has_email_or_handle {
                missing.push("recipient_address".to_string());
                questions.push(
                    "Who is the exact recipient (email address, contact name, or channel)?"
                        .to_string(),
                );
            }
            if !has_explicit_body {
                missing.push("message_content".to_string());
                questions.push(
                    "What subject or key message content should be included?".to_string(),
                );
            }
            if !questions.is_empty() {
                return Some(ClarificationRequest {
                    reason: "External communication lacks full recipient or content details."
                        .to_string(),
                    missing_fields: missing,
                    questions,
                });
            }
        }

        // Case 3: Purely referential pronoun actions without context ("do that", "deploy it", "run it", "schedule that meeting").
        let referential_phrases = [
            "do it",
            "do that",
            "run it",
            "deploy it",
            "send it",
            "update the repo",
            "schedule that meeting",
            "clean up everything",
        ];
        if !has_url
            && !has_windows_or_unix_path
            && trimmed.split_whitespace().count() <= 5
            && referential_phrases.iter().any(|p| lower == *p || lower.starts_with(p))
        {
            return Some(ClarificationRequest {
                reason: "The request refers to an unspecified target or action.".to_string(),
                missing_fields: vec!["specific_target".to_string()],
                questions: vec![
                    "Which specific target, repository, file, or action do you mean?".to_string(),
                ],
            });
        }

        None
    }
}

fn infer_task_role(
    lower: &str,
    classification: &IntentClassification,
    agent_mode: AgentMode,
) -> TaskRole {
    if lower.contains("image") || lower.contains("screenshot") || lower.contains("vision") {
        return TaskRole::Vision;
    }
    if lower.contains("summarize") || lower.contains("summary") || lower.contains("tl;dr") {
        return TaskRole::Summarization;
    }
    if lower.contains("plan") || lower.contains("roadmap") || lower.contains("architecture") {
        return TaskRole::Planning;
    }
    if agent_mode == AgentMode::Developer
        || lower.contains("code")
        || lower.contains("rust")
        || lower.contains("python")
        || lower.contains("bug")
        || lower.contains("refactor")
    {
        return TaskRole::Coding;
    }
    match classification.intent {
        IntentType::Complex => TaskRole::Planning,
        IntentType::Command | IntentType::Chat => TaskRole::DefaultChat,
    }
}

fn looks_high_impact(lower: &str) -> bool {
    const HIGH_IMPACT_TOKENS: &[&str] = &[
        "delete", "remove", "wipe", "purge", "send", "email", "post", "publish", "deploy",
        "push", "execute", "install", "uninstall", "kill", "terminate", "transfer",
    ];
    HIGH_IMPACT_TOKENS.iter().any(|t| lower.contains(t))
}

// ============================================================================
// 3. Stage 2 — Context Builder (Profile, Work/Project Context, Memory, Skills)
// ============================================================================

/// Inputs injected from active runtime subsystems into `AgentContextBuilder`.
#[derive(Debug, Clone, Default)]
pub struct AgentContextInput<'a> {
    pub memory_bundle: Option<&'a MemoryContextBundle>,
    pub vector_memories: &'a [String],
    pub side_conversation_turns: &'a [(String, String)],
    pub active_goals_summary: Option<&'a str>,
    pub skill_instructions: &'a [String],
    pub conversation_summary: Option<&'a str>,
    pub max_context_chars: usize,
}

/// Assembled grounded prompt packet ready for planning and model inference.
#[derive(Debug, Clone)]
pub struct AgentContextPacket {
    pub profile_id: String,
    pub assistant_name: String,
    pub system_prompt: String,
    pub context_summary: String,
    pub uses_profile_memory: bool,
    pub token_estimate: usize,
}

/// Stage 2 component: assembles bounded, injection-hardened profile/work/memory context.
#[derive(Debug, Default)]
pub struct AgentContextBuilder;

impl AgentContextBuilder {
    pub fn build(profile: &ProfileRecord, input: AgentContextInput<'_>) -> AgentContextPacket {
        let cap = if input.max_context_chars == 0 {
            10_000
        } else {
            input.max_context_chars.clamp(1024, 32_000)
        };

        let mut sections: Vec<String> = Vec::new();
        let mut uses_profile_memory = false;

        if !profile.work_context.trim().is_empty() {
            sections.push(format!("User Work Context: {}", profile.work_context.trim()));
        }
        if !profile.project_context.trim().is_empty() {
            sections.push(format!(
                "Active Project Context: {}",
                profile.project_context.trim()
            ));
        }
        if !profile.favorite_apps.is_empty() {
            sections.push(format!("Preferred Apps: {}", profile.favorite_apps.join(", ")));
        }
        if !profile.favorite_services.is_empty() {
            sections.push(format!(
                "Preferred Services: {}",
                profile.favorite_services.join(", ")
            ));
        }
        if let Some(goals) = input.active_goals_summary.filter(|g| !g.trim().is_empty()) {
            sections.push(format!("Active Goals & Milestones:\n{}", goals.trim()));
        }
        if let Some(sum) = input.conversation_summary.filter(|s| !s.trim().is_empty()) {
            uses_profile_memory = true;
            sections.push(format!("Conversation Summary:\n{}", sum.trim()));
        }
        if let Some(bundle) = input.memory_bundle {
            if !bundle.facts.is_empty() {
                uses_profile_memory = true;
                let formatted_facts: Vec<String> = bundle
                    .facts
                    .iter()
                    .take(15)
                    .map(|f| format!("- [{}] {}", f.category, f.fact))
                    .collect();
                sections.push(format!(
                    "Personal Memory & Facts:\n{}",
                    formatted_facts.join("\n")
                ));
            }
            if !bundle.recent_turns.is_empty() && input.side_conversation_turns.is_empty() {
                uses_profile_memory = true;
                let turns: Vec<String> = bundle
                    .recent_turns
                    .iter()
                    .rev()
                    .take(6)
                    .rev()
                    .map(|t| format!("{}: {}", t.role, t.content))
                    .collect();
                sections.push(format!("Recent Shared Turns:\n{}", turns.join("\n")));
            }
        }
        if !input.side_conversation_turns.is_empty() {
            uses_profile_memory = true;
            let turns: Vec<String> = input
                .side_conversation_turns
                .iter()
                .rev()
                .take(8)
                .rev()
                .map(|(u, a)| format!("User: {u}\nAssistant: {a}"))
                .collect();
            sections.push(format!(
                "Current Side-Conversation History:\n{}",
                turns.join("\n")
            ));
        }
        if !input.vector_memories.is_empty() {
            uses_profile_memory = true;
            sections.push(format!(
                "Semantic Recall:\n- {}",
                input.vector_memories.join("\n- ")
            ));
        }
        if !input.skill_instructions.is_empty() {
            sections.push(format!(
                "Active Profile Skills (strictly subordinate to Layer 1 & Layer 2):\n- {}",
                input.skill_instructions.join("\n- ")
            ));
        }

        let mut context_summary = sections.join("\n\n");
        if context_summary.len() > cap {
            let end = context_summary
                .char_indices()
                .take_while(|(idx, _)| *idx < cap)
                .last()
                .map_or(0, |(idx, c)| idx + c.len_utf8());
            context_summary.truncate(end);
            context_summary.push_str("\n...[context truncated to budget]");
        }

        let platform_policy = "Operate as SON, an accurate, verifiable, local-first personal AI coworker. Respect profile isolation, security approvals, and report only verified tool results and observed facts.";
        let system_prompt = PromptBuilder::build_system_prompt(
            platform_policy,
            &profile.owner_display_name,
            &profile.identity,
            &profile.personality,
            &profile.communication,
            (!context_summary.is_empty()).then_some(context_summary.as_str()),
        );
        let token_estimate = (system_prompt.len() / 4).max(1);

        AgentContextPacket {
            profile_id: profile.profile_id.clone(),
            assistant_name: profile.identity.name.clone(),
            system_prompt,
            context_summary,
            uses_profile_memory,
            token_estimate,
        }
    }

    /// Convenience helper resolving matching profile skills for `prompt` cleanly.
    pub fn matching_skill_instructions(skills: &SkillsManager, prompt: &str) -> Vec<String> {
        skills.active_prompt_instructions(prompt)
    }
}

// ============================================================================
// 4. Stage 3 — Explicit Structured Agent Planner
// ============================================================================

/// Kind of work performed by an `AgentStep`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepType {
    InformationGathering,
    Clarification,
    ToolExecution,
    ConnectorAction,
    BrowserAction,
    ArtifactCreation,
    Verification,
    Synthesis,
}

/// Side-effect classification guiding retry & recovery safety.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdempotencyClass {
    IdempotentRead,
    IdempotentWrite,
    NonIdempotentExternal,
}

/// Verification expectation evaluated by `OutcomeVerifier` after step execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompletionVerificationRule {
    None,
    NonEmptyOutput,
    FileExistsNonEmpty,
    ConnectorResponseId,
    BrowserStateMatch,
}

/// Execution lifecycle state for an `AgentStep`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStepStatus {
    Pending,
    InProgress,
    Completed,
    Verified,
    Failed,
    Skipped,
}

/// Retry bounds attached to a planned step.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct StepRetryPolicy {
    pub max_retries: usize,
    pub backoff_ms: u64,
}

impl Default for StepRetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 1,
            backoff_ms: 250,
        }
    }
}

/// One typed, inspectable step inside an `AgentPlan`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentStep {
    pub step_id: String,
    pub index: usize,
    pub title: String,
    pub step_type: StepType,
    pub tool_hint: Option<String>,
    pub dependencies: Vec<String>,
    pub expected_outcome: String,
    pub idempotency: IdempotencyClass,
    pub timeout_secs: u64,
    pub retry_policy: StepRetryPolicy,
    pub verification_rule: CompletionVerificationRule,
    pub status: PlanStepStatus,
    pub verification_note: Option<String>,
}

/// Complete structured plan tracked throughout execution.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentPlan {
    pub plan_id: String,
    pub goal: String,
    pub steps: Vec<AgentStep>,
    pub created_at: String,
}

impl AgentPlan {
    pub fn mark_step(
        &mut self,
        step_id: &str,
        status: PlanStepStatus,
        note: Option<String>,
    ) {
        if let Some(step) = self.steps.iter_mut().find(|s| s.step_id == step_id) {
            step.status = status;
            step.verification_note = note;
        }
    }

    /// Return the next pending step whose declared dependencies are all Completed or Verified.
    pub fn next_runnable_step(&self) -> Option<&AgentStep> {
        let done_ids: BTreeSet<&str> = self
            .steps
            .iter()
            .filter(|s| matches!(s.status, PlanStepStatus::Completed | PlanStepStatus::Verified))
            .map(|s| s.step_id.as_str())
            .collect();

        self.steps.iter().find(|s| {
            s.status == PlanStepStatus::Pending
                && s.dependencies.iter().all(|d| done_ids.contains(d.as_str()))
        })
    }

    pub fn verified_count(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| s.status == PlanStepStatus::Verified)
            .count()
    }

    pub fn failed_count(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| s.status == PlanStepStatus::Failed)
            .count()
    }
}

/// Stage 3 component: creates inspectable structured plans prior to tool execution.
#[derive(Debug, Default)]
pub struct AgentPlanner;

impl AgentPlanner {
    pub fn build_initial_plan(
        goal: &str,
        intent: &ResolvedIntent,
        limits: &AgentLoopLimits,
    ) -> AgentPlan {
        let plan_id = format!("plan_{}", Uuid::new_v4().simple());
        let created_at = chrono::Utc::now().to_rfc3339();
        let lower = goal.to_ascii_lowercase();

        if intent.clarification.is_some() {
            return AgentPlan {
                plan_id,
                goal: goal.to_string(),
                created_at,
                steps: vec![AgentStep {
                    step_id: "step_clarify".to_string(),
                    index: 1,
                    title: "Request missing task parameters".to_string(),
                    step_type: StepType::Clarification,
                    tool_hint: None,
                    dependencies: Vec::new(),
                    expected_outcome: "Clear operator clarification collected before action."
                        .to_string(),
                    idempotency: IdempotencyClass::IdempotentRead,
                    timeout_secs: limits.default_step_timeout_secs,
                    retry_policy: StepRetryPolicy {
                        max_retries: 0,
                        backoff_ms: 0,
                    },
                    verification_rule: CompletionVerificationRule::NonEmptyOutput,
                    status: PlanStepStatus::Pending,
                    verification_note: None,
                }],
            };
        }

        if let Some(tool) = intent.classification.direct_tool.as_ref() {
            let (step_type, idempotency, verification_rule) =
                classify_tool_contract(tool);
            return AgentPlan {
                plan_id,
                goal: goal.to_string(),
                created_at,
                steps: vec![
                    AgentStep {
                        step_id: "step_1".to_string(),
                        index: 1,
                        title: format!("Execute `{tool}`"),
                        step_type,
                        tool_hint: Some(tool.clone()),
                        dependencies: Vec::new(),
                        expected_outcome: format!("Tool `{tool}` returns a verified result."),
                        idempotency,
                        timeout_secs: limits.default_step_timeout_secs,
                        retry_policy: StepRetryPolicy {
                            max_retries: if idempotency == IdempotencyClass::NonIdempotentExternal {
                                0
                            } else {
                                limits.max_retries_per_step.min(1)
                            },
                            backoff_ms: 250,
                        },
                        verification_rule,
                        status: PlanStepStatus::Pending,
                        verification_note: None,
                    },
                    AgentStep {
                        step_id: "step_verify".to_string(),
                        index: 2,
                        title: "Verify post-conditions and report outcome".to_string(),
                        step_type: StepType::Verification,
                        tool_hint: None,
                        dependencies: vec!["step_1".to_string()],
                        expected_outcome: "All expected side effects verified on disk/state."
                            .to_string(),
                        idempotency: IdempotencyClass::IdempotentRead,
                        timeout_secs: limits.default_step_timeout_secs,
                        retry_policy: StepRetryPolicy::default(),
                        verification_rule: CompletionVerificationRule::NonEmptyOutput,
                        status: PlanStepStatus::Pending,
                        verification_note: None,
                    },
                ],
            };
        }

        let mut steps = Vec::new();
        steps.push(AgentStep {
            step_id: "step_gather".to_string(),
            index: 1,
            title: "Inspect active context and gather needed state".to_string(),
            step_type: StepType::InformationGathering,
            tool_hint: None,
            dependencies: Vec::new(),
            expected_outcome: "Relevant facts, files, or external state collected.".to_string(),
            idempotency: IdempotencyClass::IdempotentRead,
            timeout_secs: limits.default_step_timeout_secs,
            retry_policy: StepRetryPolicy::default(),
            verification_rule: CompletionVerificationRule::NonEmptyOutput,
            status: PlanStepStatus::Pending,
            verification_note: None,
        });

        let needs_artifact = lower.contains("create")
            || lower.contains("write")
            || lower.contains("report")
            || lower.contains("draft")
            || lower.contains("export");
        let needs_browser = lower.contains("browser")
            || lower.contains("website")
            || lower.contains("page")
            || lower.contains("http");

        if intent.needs_tools || needs_artifact || needs_browser {
            let (step_type, verification_rule, title) = if needs_artifact {
                (
                    StepType::ArtifactCreation,
                    CompletionVerificationRule::FileExistsNonEmpty,
                    "Generate and persist requested output",
                )
            } else if needs_browser {
                (
                    StepType::BrowserAction,
                    CompletionVerificationRule::BrowserStateMatch,
                    "Navigate and verify live web state",
                )
            } else {
                (
                    StepType::ToolExecution,
                    CompletionVerificationRule::NonEmptyOutput,
                    "Execute permitted tools for goal",
                )
            };
            steps.push(AgentStep {
                step_id: "step_execute".to_string(),
                index: steps.len() + 1,
                title: title.to_string(),
                step_type,
                tool_hint: None,
                dependencies: vec!["step_gather".to_string()],
                expected_outcome: "Action executes cleanly under SecurityPolicyEngine.".to_string(),
                idempotency: IdempotencyClass::IdempotentWrite,
                timeout_secs: limits.default_step_timeout_secs,
                retry_policy: StepRetryPolicy {
                    max_retries: limits.max_retries_per_step.min(2),
                    backoff_ms: 300,
                },
                verification_rule,
                status: PlanStepStatus::Pending,
                verification_note: None,
            });
        }

        let last_dep = steps
            .last()
            .map(|s| vec![s.step_id.clone()])
            .unwrap_or_default();
        steps.push(AgentStep {
            step_id: "step_synthesize".to_string(),
            index: steps.len() + 1,
            title: "Verify results and synthesize concise report".to_string(),
            step_type: StepType::Synthesis,
            tool_hint: None,
            dependencies: last_dep,
            expected_outcome: "Accurate, evidence-backed response delivered to operator."
                .to_string(),
            idempotency: IdempotencyClass::IdempotentRead,
            timeout_secs: limits.default_step_timeout_secs,
            retry_policy: StepRetryPolicy::default(),
            verification_rule: CompletionVerificationRule::NonEmptyOutput,
            status: PlanStepStatus::Pending,
            verification_note: None,
        });

        AgentPlan {
            plan_id,
            goal: goal.to_string(),
            steps,
            created_at,
        }
    }
}

/// Infer default step classification & verification rules from canonical tool names.
pub fn classify_tool_contract(
    tool_name: &str,
) -> (StepType, IdempotencyClass, CompletionVerificationRule) {
    let lower = tool_name.to_ascii_lowercase();
    if lower.starts_with("browser.") || lower.starts_with("browser_") {
        return (
            StepType::BrowserAction,
            IdempotencyClass::NonIdempotentExternal,
            CompletionVerificationRule::BrowserStateMatch,
        );
    }
    if lower.starts_with("conn.") {
        let is_read = lower.contains("list_")
            || lower.contains("get_")
            || lower.contains("read_")
            || lower.contains("search_");
        return (
            StepType::ConnectorAction,
            if is_read {
                IdempotencyClass::IdempotentRead
            } else {
                IdempotencyClass::NonIdempotentExternal
            },
            if is_read {
                CompletionVerificationRule::NonEmptyOutput
            } else {
                CompletionVerificationRule::ConnectorResponseId
            },
        );
    }
    if lower.contains("write")
        || lower.contains("create_file")
        || lower.contains("edit_file")
        || lower.contains("export")
        || lower.contains("report")
        || lower.contains("pdf")
        || lower.contains("docx")
        || lower.contains("xlsx")
    {
        return (
            StepType::ArtifactCreation,
            IdempotencyClass::IdempotentWrite,
            CompletionVerificationRule::FileExistsNonEmpty,
        );
    }
    (
        StepType::ToolExecution,
        IdempotencyClass::IdempotentRead,
        CompletionVerificationRule::NonEmptyOutput,
    )
}

// ============================================================================
// 5. Stage 4 — Policy Mediator (Scoped Mode & Registry Guard)
// ============================================================================

/// Outcome of mediating a proposed tool invocation BEFORE calling `ExecutionRouter`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyMediationDecision {
    Allowed,
    Denied { reason: String },
}

/// Stage 4 component: ensures LLM proposals cannot escalate past `AgentMode` or unregistered tools.
#[derive(Debug, Default)]
pub struct PolicyMediator;

impl PolicyMediator {
    pub fn mediate_tool_call(
        tool_name: &str,
        agent_mode: AgentMode,
        registry: &DefensiveToolRegistry,
    ) -> PolicyMediationDecision {
        let Some(def) = registry.get_definition(tool_name) else {
            return PolicyMediationDecision::Denied {
                reason: format!("Unknown or unregistered tool '{tool_name}'."),
            };
        };
        if !def.enabled {
            return PolicyMediationDecision::Denied {
                reason: format!("Tool '{tool_name}' is currently disabled."),
            };
        }

        // Enforce strict read-only boundary in Ask and Research modes even if an LLM hallucinates a write call.
        match agent_mode {
            AgentMode::Ask => PolicyMediationDecision::Denied {
                reason: format!(
                    "Tool execution ('{tool_name}') is disabled in Ask mode."
                ),
            },
            AgentMode::Research => {
                let lower = tool_name.to_ascii_lowercase();
                let is_browser_read = matches!(
                    lower.as_str(),
                    "browser.launch"
                        | "browser.open_tab"
                        | "browser.navigate"
                        | "browser.inspect_page"
                        | "browser.extract_text"
                        | "browser.read_text"
                        | "browser.screenshot"
                        | "browser.list_tabs"
                        | "browser_open"
                        | "browser_navigate"
                        | "browser_read"
                );
                let is_readonly_conn = lower.starts_with("conn.")
                    && def.risk_tier == son_security::policy::RiskTier::Low
                    && !lower.contains("create_")
                    && !lower.contains("send_")
                    && !lower.contains("post_")
                    && !lower.contains("upload_")
                    && !lower.contains("delete_")
                    && !lower.contains("update_");
                let allowed = lower.starts_with("web_")
                    || lower == "fetch_webpage"
                    || is_browser_read
                    || lower.starts_with("read_")
                    || lower.starts_with("get_")
                    || lower.starts_with("list_")
                    || lower.starts_with("search_")
                    || matches!(
                        lower.as_str(),
                        "recall_facts" | "semantic_search" | "system_info" | "check_weather"
                    )
                    || is_readonly_conn;
                if allowed {
                    PolicyMediationDecision::Allowed
                } else {
                    PolicyMediationDecision::Denied {
                        reason: format!(
                            "Tool '{tool_name}' exceeds Research mode read-only scope."
                        ),
                    }
                }
            }
            AgentMode::Task
            | AgentMode::ComputerUse
            | AgentMode::Automation
            | AgentMode::Developer => PolicyMediationDecision::Allowed,
        }
    }
}

// ============================================================================
// 6. Stage 6 — Tool Observer
// ============================================================================

/// Structured observation parsed out of a raw `ExecutionResult`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObservedToolOutcome {
    pub tool_name: String,
    pub succeeded: bool,
    pub pending_approval: bool,
    pub timed_out: bool,
    pub output_json: Option<Value>,
    pub raw_output_text: String,
    pub error: Option<String>,
    pub discovered_paths: Vec<String>,
    pub discovered_external_id: Option<String>,
}

/// Stage 6 component: converts `ExecutionResult` + tool args into structured facts & candidate verification targets.
#[derive(Debug, Default)]
pub struct ToolObserver;

impl ToolObserver {
    pub fn observe(args: &Value, res: &ExecutionResult) -> ObservedToolOutcome {
        let raw_output_text = res
            .output
            .as_ref()
            .map(|v| serde_json::to_string(v).unwrap_or_default())
            .unwrap_or_default();

        let mut discovered_paths = Vec::new();
        for key in [
            "path",
            "file_path",
            "output_path",
            "destination",
            "screenshot_path",
            "artifact_path",
        ] {
            if let Some(p) = res.output.as_ref().and_then(|v| v.get(key)).and_then(|v| v.as_str())
            {
                if !p.trim().is_empty() {
                    discovered_paths.push(p.trim().to_string());
                }
            } else if let Some(p) = args.get(key).and_then(|v| v.as_str()) {
                if !p.trim().is_empty() {
                    discovered_paths.push(p.trim().to_string());
                }
            }
        }

        let discovered_external_id = ["id", "message_id", "event_id", "issue_number", "pr_number", "page_id", "ts", "url"]
            .iter()
            .find_map(|key| {
                res.output
                    .as_ref()
                    .and_then(|v| v.get(key))
                    .and_then(|v| {
                        v.as_str()
                            .map(ToOwned::to_owned)
                            .or_else(|| v.as_i64().map(|n| n.to_string()))
                    })
                    .filter(|s| !s.trim().is_empty())
            });

        ObservedToolOutcome {
            tool_name: res.tool_name.clone(),
            succeeded: res.status == ExecutionStatus::Success,
            pending_approval: res.status == ExecutionStatus::PendingApproval,
            timed_out: res.status == ExecutionStatus::Timeout,
            output_json: res.output.clone(),
            raw_output_text,
            error: res.error.clone(),
            discovered_paths,
            discovered_external_id,
        }
    }
}

// ============================================================================
// 7. Stage 7 — Post-Action Outcome Verifier
// ============================================================================

/// Result returned by `OutcomeVerifier::verify`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OutcomeVerificationResult {
    pub tool_name: String,
    pub rule: CompletionVerificationRule,
    pub verified: bool,
    pub reason: String,
}

/// Stage 7 component: verifies post-conditions on disk/state/response before declaring success.
#[derive(Debug, Default)]
pub struct OutcomeVerifier;

impl OutcomeVerifier {
    pub fn verify(
        rule: CompletionVerificationRule,
        obs: &ObservedToolOutcome,
    ) -> OutcomeVerificationResult {
        if obs.pending_approval {
            return OutcomeVerificationResult {
                tool_name: obs.tool_name.clone(),
                rule,
                verified: false,
                reason: "Awaiting operator approval before execution can complete.".to_string(),
            };
        }
        if !obs.succeeded {
            return OutcomeVerificationResult {
                tool_name: obs.tool_name.clone(),
                rule,
                verified: false,
                reason: obs
                    .error
                    .clone()
                    .unwrap_or_else(|| "Tool execution reported failure.".to_string()),
            };
        }

        match rule {
            CompletionVerificationRule::None => OutcomeVerificationResult {
                tool_name: obs.tool_name.clone(),
                rule,
                verified: true,
                reason: "No post-condition required.".to_string(),
            },
            CompletionVerificationRule::NonEmptyOutput => {
                let ok = !obs.raw_output_text.trim().is_empty() && obs.raw_output_text.trim() != "null";
                OutcomeVerificationResult {
                    tool_name: obs.tool_name.clone(),
                    rule,
                    verified: ok,
                    reason: if ok {
                        "Observed non-empty tool output.".to_string()
                    } else {
                        "Tool reported success without observable output.".to_string()
                    },
                }
            }
            CompletionVerificationRule::FileExistsNonEmpty => {
                if obs.discovered_paths.is_empty() {
                    return OutcomeVerificationResult {
                        tool_name: obs.tool_name.clone(),
                        rule,
                        verified: false,
                        reason: "Artifact/file write succeeded without reporting a verifiable file path."
                            .to_string(),
                    };
                }
                for p in &obs.discovered_paths {
                    match std::fs::metadata(Path::new(p)) {
                        Ok(meta) if meta.is_file() && meta.len() > 0 => {}
                        Ok(meta) if meta.is_file() => {
                            return OutcomeVerificationResult {
                                tool_name: obs.tool_name.clone(),
                                rule,
                                verified: false,
                                reason: format!("Output file '{p}' exists but is empty (0 bytes)."),
                            };
                        }
                        Ok(_) => {
                            return OutcomeVerificationResult {
                                tool_name: obs.tool_name.clone(),
                                rule,
                                verified: false,
                                reason: format!("Expected output file '{p}' is not a regular file."),
                            };
                        }
                        Err(e) => {
                            return OutcomeVerificationResult {
                                tool_name: obs.tool_name.clone(),
                                rule,
                                verified: false,
                                reason: format!("Output file '{p}' could not be verified on disk: {e}"),
                            };
                        }
                    }
                }
                OutcomeVerificationResult {
                    tool_name: obs.tool_name.clone(),
                    rule,
                    verified: true,
                    reason: format!(
                        "Verified {} non-empty artifact file(s) on disk.",
                        obs.discovered_paths.len()
                    ),
                }
            }
            CompletionVerificationRule::ConnectorResponseId => {
                if let Some(id) = obs.discovered_external_id.as_ref() {
                    OutcomeVerificationResult {
                        tool_name: obs.tool_name.clone(),
                        rule,
                        verified: true,
                        reason: format!("Verified external connector response identifier '{id}'."),
                    }
                } else {
                    OutcomeVerificationResult {
                        tool_name: obs.tool_name.clone(),
                        rule,
                        verified: false,
                        reason: "External connector mutation returned success without confirmation ID or resource URL."
                            .to_string(),
                    }
                }
            }
            CompletionVerificationRule::BrowserStateMatch => {
                // If a screenshot artifact path was reported, verify that it exists and is non-empty.
                for p in &obs.discovered_paths {
                    match std::fs::metadata(Path::new(p)) {
                        Ok(meta) if meta.is_file() && meta.len() > 0 => {}
                        _ => {
                            return OutcomeVerificationResult {
                                tool_name: obs.tool_name.clone(),
                                rule,
                                verified: false,
                                reason: format!("Browser artifact '{p}' missing or empty."),
                            };
                        }
                    }
                }
                let ok = !obs.raw_output_text.trim().is_empty() && obs.raw_output_text.trim() != "null";
                OutcomeVerificationResult {
                    tool_name: obs.tool_name.clone(),
                    rule,
                    verified: ok,
                    reason: if ok {
                        "Verified browser state response.".to_string()
                    } else {
                        "Browser action returned empty state.".to_string()
                    },
                }
            }
        }
    }
}

// ============================================================================
// 8. Stage 8 — Bounded Recovery Manager
// ============================================================================

/// Recovery directive chosen when a tool call or verification fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryAction {
    RetrySameStep { delay_ms: u64, reason: String },
    ReportUnverifiedFailure { reason: String },
    StopLoop { reason: LoopTerminationReason },
}

/// Stage 8 component: ensures unsafe external calls are never blindly retried while transient reads recover cleanly.
#[derive(Debug, Default)]
pub struct RecoveryManager;

impl RecoveryManager {
    pub fn decide(
        step_idempotency: IdempotencyClass,
        attempt: usize,
        max_retries: usize,
        obs: &ObservedToolOutcome,
        verification: &OutcomeVerificationResult,
    ) -> RecoveryAction {
        if obs.pending_approval {
            return RecoveryAction::StopLoop {
                reason: LoopTerminationReason::ApprovalRequired,
            };
        }
        let is_transient = obs.timed_out
            || obs
                .error
                .as_deref()
                .is_some_and(|e| {
                    let l = e.to_ascii_lowercase();
                    l.contains("timeout")
                        || l.contains("timed out")
                        || l.contains("temporarily")
                        || l.contains("connection reset")
                });

        if is_transient
            && step_idempotency != IdempotencyClass::NonIdempotentExternal
            && attempt < max_retries
        {
            let delay_ms = 250_u64.saturating_mul((attempt + 1) as u64);
            return RecoveryAction::RetrySameStep {
                delay_ms,
                reason: obs
                    .error
                    .clone()
                    .unwrap_or_else(|| "Transient execution failure".to_string()),
            };
        }

        if !obs.succeeded || !verification.verified {
            return RecoveryAction::ReportUnverifiedFailure {
                reason: verification.reason.clone(),
            };
        }

        RecoveryAction::ReportUnverifiedFailure {
            reason: "Unhandled recovery condition.".to_string(),
        }
    }
}

// ============================================================================
// 9. Stage 9 — Response Composer & Structured Audit Summary
// ============================================================================

/// Compact telemetry summary embedded into `InterfaceResponse::execution_metadata["agent_engine"]`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentExecutionSummary {
    pub plan_id: String,
    pub task_role: String,
    pub termination_reason: LoopTerminationReason,
    pub iterations_used: usize,
    pub tool_calls_used: usize,
    pub total_tokens_used: u64,
    pub total_cost_usd: f64,
    pub verified_outcomes: usize,
    pub failed_verifications: usize,
    pub verification_notes: Vec<String>,
    pub plan_steps: Vec<AgentStep>,
}

/// Stage 9 component: guarantees failed post-condition verifications are transparently surfaced to the operator.
#[derive(Debug, Default)]
pub struct ResponseComposer;

impl ResponseComposer {
    pub fn compose_final_text(
        raw_model_text: &str,
        tool_results: &[ActionResult],
        verifications: &[OutcomeVerificationResult],
        termination_reason: LoopTerminationReason,
    ) -> String {
        let failed_verifications: Vec<&OutcomeVerificationResult> =
            verifications.iter().filter(|v| !v.verified).collect();

        let mut base = if !raw_model_text.trim().is_empty() {
            raw_model_text.trim().to_string()
        } else if !tool_results.is_empty() {
            let lines: Vec<String> = tool_results
                .iter()
                .map(|t| {
                    let status = if t.success { "succeeded" } else { "failed" };
                    let preview = if t.output.len() > 200 {
                        let end = t
                            .output
                            .char_indices()
                            .take_while(|(i, _)| *i < 200)
                            .last()
                            .map_or(0, |(i, c)| i + c.len_utf8());
                        format!("{}...", &t.output[..end])
                    } else {
                        t.output.clone()
                    };
                    format!("- {} ({}): {}", t.tool_name, status, preview)
                })
                .collect();
            format!("Executed steps:\n{}", lines.join("\n"))
        } else {
            termination_reason.user_notice().to_string()
        };

        if !failed_verifications.is_empty() {
            let notes: Vec<String> = failed_verifications
                .iter()
                .map(|v| format!("- `{}`: {}", v.tool_name, v.reason))
                .collect();
            base.push_str(&format!(
                "\n\nVerification warning (some expected post-conditions were not confirmed):\n{}",
                notes.join("\n")
            ));
        }

        if !matches!(termination_reason, LoopTerminationReason::Completed) {
            base.push_str(&format!("\n\nLoop status: {}", termination_reason.user_notice()));
        }

        base
    }

    pub fn build_summary(
        plan: &AgentPlan,
        task_role: TaskRole,
        guard: &AgentLoopGuard,
        verifications: &[OutcomeVerificationResult],
        audit: Option<&SecurityAuditLogger>,
        profile_id: &str,
        request_id: &str,
    ) -> AgentExecutionSummary {
        let verified_outcomes = verifications.iter().filter(|v| v.verified).count();
        let failed_verifications = verifications.iter().filter(|v| !v.verified).count();
        let verification_notes: Vec<String> = verifications
            .iter()
            .map(|v| {
                format!(
                    "{}: {} ({})",
                    v.tool_name,
                    if v.verified { "verified" } else { "unverified" },
                    v.reason
                )
            })
            .collect();

        if let Some(logger) = audit {
            let mut details = BTreeMap::new();
            details.insert("plan_id".to_string(), Value::String(plan.plan_id.clone()));
            details.insert(
                "termination_reason".to_string(),
                Value::String(guard.termination_reason.as_str().to_string()),
            );
            details.insert(
                "iterations_used".to_string(),
                serde_json::json!(guard.iterations_used),
            );
            details.insert(
                "tool_calls_used".to_string(),
                serde_json::json!(guard.tool_calls_used),
            );
            details.insert(
                "total_tokens_used".to_string(),
                serde_json::json!(guard.total_tokens_used),
            );
            details.insert(
                "total_cost_usd".to_string(),
                serde_json::json!(guard.total_cost_usd),
            );
            details.insert(
                "verified_outcomes".to_string(),
                serde_json::json!(verified_outcomes),
            );
            details.insert(
                "failed_verifications".to_string(),
                serde_json::json!(failed_verifications),
            );
            let _ = logger.log_event(AuditEventInput {
                event_type: "agent_engine_run",
                actor: profile_id,
                session_id: profile_id,
                request_id: Some(request_id),
                tool_name: Some("agent_engine"),
                arguments: None,
                risk_level: Some("low"),
                approval_id: None,
                status: guard.termination_reason.as_str(),
                details,
            });
        }

        AgentExecutionSummary {
            plan_id: plan.plan_id.clone(),
            task_role: task_role.as_str().to_string(),
            termination_reason: guard.termination_reason,
            iterations_used: guard.iterations_used,
            tool_calls_used: guard.tool_calls_used,
            total_tokens_used: guard.total_tokens_used,
            total_cost_usd: guard.total_cost_usd,
            verified_outcomes,
            failed_verifications,
            verification_notes,
            plan_steps: plan.steps.clone(),
        }
    }
}

// ============================================================================
// 10. Comprehensive M2 Unit Tests
// ============================================================================

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use serde_json::json;
    use son_execution::TierLevel;
    use son_security::policy::RiskTier;
    use son_tools::{ToolCategory, ToolDefinition};
    use tempfile::tempdir;

    fn sample_profile() -> ProfileRecord {
        ProfileRecord {
            work_context: "Principal Systems Engineer working on SON".to_string(),
            project_context: "Rust + WPF Coworker V6.0 milestone".to_string(),
            favorite_apps: vec!["VS Code".to_string(), "Windows Terminal".to_string()],
            ..Default::default()
        }
    }

    #[test]
    fn clarification_detects_ambiguous_delete_and_send_email_prompts() {
        let profile = sample_profile();

        let delete_ambig =
            AgentIntentResolver::detect_clarification_need("clean up my files", &profile)
                .expect("ambiguous delete should trigger clarification");
        assert!(delete_ambig
            .missing_fields
            .contains(&"target_directory".to_string()));

        let send_ambig = AgentIntentResolver::detect_clarification_need(
            "send an email to John about it",
            &profile,
        )
        .expect("missing email recipient & body should ask");
        assert!(send_ambig
            .missing_fields
            .contains(&"recipient_address".to_string()));

        let clear_read = AgentIntentResolver::detect_clarification_need(
            "Read C:\\AI\\SON\\README.md and summarize it",
            &profile,
        );
        assert!(
            clear_read.is_none(),
            "self-contained path-anchored read should not trigger clarification"
        );
    }

    #[test]
    fn context_builder_injects_work_and_project_context() {
        let profile = sample_profile();
        let pkt = AgentContextBuilder::build(
            &profile,
            AgentContextInput {
                active_goals_summary: Some("Goal G1: Ship M2 Agent Engine (in_progress)"),
                ..Default::default()
            },
        );
        assert!(pkt.system_prompt.contains("Principal Systems Engineer"));
        assert!(pkt.system_prompt.contains("Rust + WPF Coworker V6.0 milestone"));
        assert!(pkt.system_prompt.contains("Goal G1"));
    }

    #[test]
    fn planner_builds_dependency_ordered_steps() {
        let profile = sample_profile();
        let req =
            InterfaceRequest::new("primary_user", "desktop", "Create a weekly status report")
                .unwrap();
        let resolved = AgentIntentResolver::resolve(&req, AgentMode::Task, &profile);
        let plan = AgentPlanner::build_initial_plan(
            &req.message,
            &resolved,
            &AgentLoopLimits::default(),
        );
        assert!(plan.steps.len() >= 2);
        let first = plan.next_runnable_step().unwrap().step_id.clone();
        assert_eq!(first, "step_gather");
    }

    #[test]
    fn loop_guard_enforces_iterations_deadline_tokens_cost_and_cancel() {
        let cancel = CancellationToken::new();

        // 1. Iteration limit
        let mut g = AgentLoopGuard::new(AgentLoopLimits {
            max_iterations: 2,
            ..Default::default()
        });
        assert_eq!(g.begin_iteration(&cancel), Ok(1));
        assert_eq!(g.begin_iteration(&cancel), Ok(2));
        assert_eq!(
            g.begin_iteration(&cancel),
            Err(LoopTerminationReason::MaxIterationsReached)
        );

        // 2. Deadline exceeded
        let mut expired = AgentLoopGuard::new(AgentLoopLimits {
            wall_clock_deadline_secs: 5,
            ..Default::default()
        })
        .with_elapsed(Duration::from_secs(6));
        assert_eq!(
            expired.begin_iteration(&cancel),
            Err(LoopTerminationReason::WallClockDeadlineExceeded)
        );

        // 3. Token & monetary budgets
        let mut budgeted = AgentLoopGuard::new(AgentLoopLimits {
            token_budget: Some(100),
            monetary_budget_usd: Some(0.05),
            ..Default::default()
        });
        let over_tokens = budgeted.record_usage(
            &TokenUsage {
                usage_available: true,
                input_tokens: Some(80),
                output_tokens: Some(40),
                cached_tokens: None,
            },
            Some(0.01),
        );
        assert_eq!(over_tokens, Err(LoopTerminationReason::TokenBudgetExceeded));

        let mut cost_guard = AgentLoopGuard::new(AgentLoopLimits {
            monetary_budget_usd: Some(0.05),
            ..Default::default()
        });
        let over_cost = cost_guard.record_usage(&TokenUsage::default(), Some(0.06));
        assert_eq!(over_cost, Err(LoopTerminationReason::MonetaryBudgetExceeded));

        // 4. Operator cancellation
        let cancel2 = CancellationToken::new();
        cancel2.cancel();
        let mut cancelled = AgentLoopGuard::new(AgentLoopLimits::default());
        assert_eq!(
            cancelled.begin_iteration(&cancel2),
            Err(LoopTerminationReason::CancelledByOperator)
        );
    }

    #[test]
    fn policy_mediator_blocks_mutations_in_ask_and_research_modes() {
        let reg = DefensiveToolRegistry::new();
        reg.register(
            ToolDefinition {
                name: "fs_write".to_string(),
                description: "Write file".to_string(),
                category: ToolCategory::General,
                execution_tier: "native_rust".to_string(),
                risk_tier: RiskTier::Medium,
                timeout_seconds: 10.0,
                requires_approval: false,
                parameters: std::collections::HashMap::new(),
                required: vec![],
                enabled: true,
                is_mcp: false,
                mcp_server: None,
            },
            None,
        );

        assert!(matches!(
            PolicyMediator::mediate_tool_call("fs_write", AgentMode::Ask, &reg),
            PolicyMediationDecision::Denied { .. }
        ));
        assert!(matches!(
            PolicyMediator::mediate_tool_call("fs_write", AgentMode::Research, &reg),
            PolicyMediationDecision::Denied { .. }
        ));
        assert_eq!(
            PolicyMediator::mediate_tool_call("fs_write", AgentMode::Task, &reg),
            PolicyMediationDecision::Allowed
        );
    }

    #[test]
    fn outcome_verifier_checks_non_empty_files_and_connector_ids() {
        let dir = tempdir().unwrap();
        let ok_file = dir.path().join("report.md");
        std::fs::write(&ok_file, "# Weekly Report\nCompleted.\n").unwrap();
        let empty_file = dir.path().join("empty.md");
        std::fs::write(&empty_file, "").unwrap();
        let missing_file = dir.path().join("missing.md");

        let make_obs = |tool: &str, out: Value| -> ObservedToolOutcome {
            let res = ExecutionResult {
                status: ExecutionStatus::Success,
                tool_name: tool.to_string(),
                tier_used: Some(TierLevel::Tier1Native),
                output: Some(out),
                error: None,
                approval_id: None,
                duration_ms: 1.0,
                verified: true,
            };
            ToolObserver::observe(&json!({}), &res)
        };

        let v_ok = OutcomeVerifier::verify(
            CompletionVerificationRule::FileExistsNonEmpty,
            &make_obs("write_file", json!({ "path": ok_file.to_string_lossy() })),
        );
        assert!(v_ok.verified);

        let v_empty = OutcomeVerifier::verify(
            CompletionVerificationRule::FileExistsNonEmpty,
            &make_obs("write_file", json!({ "path": empty_file.to_string_lossy() })),
        );
        assert!(!v_empty.verified);

        let v_missing = OutcomeVerifier::verify(
            CompletionVerificationRule::FileExistsNonEmpty,
            &make_obs("write_file", json!({ "path": missing_file.to_string_lossy() })),
        );
        assert!(!v_missing.verified);

        let v_conn_ok = OutcomeVerifier::verify(
            CompletionVerificationRule::ConnectorResponseId,
            &make_obs("conn.github.create_issue", json!({ "issue_number": 42 })),
        );
        assert!(v_conn_ok.verified);

        let v_conn_missing = OutcomeVerifier::verify(
            CompletionVerificationRule::ConnectorResponseId,
            &make_obs("conn.github.create_issue", json!({ "ok": true })),
        );
        assert!(!v_conn_missing.verified);
    }

    #[test]
    fn recovery_manager_retries_transient_reads_but_never_non_idempotent_external() {
        let timeout_obs = ObservedToolOutcome {
            tool_name: "web_search".to_string(),
            succeeded: false,
            pending_approval: false,
            timed_out: true,
            output_json: None,
            raw_output_text: String::new(),
            error: Some("request timed out".to_string()),
            discovered_paths: Vec::new(),
            discovered_external_id: None,
        };
        let verif = OutcomeVerifier::verify(CompletionVerificationRule::NonEmptyOutput, &timeout_obs);

        assert!(matches!(
            RecoveryManager::decide(
                IdempotencyClass::IdempotentRead,
                0,
                2,
                &timeout_obs,
                &verif,
            ),
            RecoveryAction::RetrySameStep { .. }
        ));
        assert!(matches!(
            RecoveryManager::decide(
                IdempotencyClass::NonIdempotentExternal,
                0,
                2,
                &timeout_obs,
                &verif,
            ),
            RecoveryAction::ReportUnverifiedFailure { .. }
        ));
    }
}
