//! SON V8.0 Autonomous AI Coworker Layer (`son-core::coworker_v8`).
//!
//! Unifies without duplicating existing V6/V7 subsystems:
//! - **V8.0.9 `AutonomyLevel` (Levels 0–4) & `AutonomyGate`:** authoritative policy check with
//!   monotonic non-escalation and hard confirmation gates for high-impact actions.
//! - **V8.0.2 `ProjectPlanner`:** converts a Project + Goals + `ToolCapabilityDescriptor` catalog
//!   + discovered installed models into a validated `son_workflow::WorkflowPlan` DAG.
//! - **V8.0.3 `ProjectSupervisor`:** links `project_tasks` to durable `son-workflow` state and
//!   reconciles crash/restart state via `recover_incomplete_workflows` without blindly replaying
//!   non-idempotent actions or duplicating completed work.
//! - **V8.0.6 `VerificationEngine`:** enforces 5-stage Observe-Act-Verify (`requested` ->
//!   `attempted` -> `tool_returned_success` -> `external_state_changed` -> `objective_achieved`)
//!   reusing `research::verify_generated_artifact` + SHA-256 digests.
//! - **V8.0.7 `ProactiveDigestGenerator`:** read-only, quiet-hours-aware digest over overdue
//!   milestones, blocked tasks, and active projects (never executes side effects on triggers).

use crate::research::{verify_generated_artifact, ArtifactVerificationReport};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use son_memory::{
    GoalRecord, MemoryError, ProjectArtifactRecord, ProjectRecord, ProjectTaskRecord,
    StructuredMemory, V8TaskStatus,
};
use son_security::policy::{is_denied_operation, RiskTier};
use son_tools::ToolCapabilityDescriptor;
use son_workflow::{
    recover_incomplete_workflows, validate_and_toposort, CompletionCondition, RecoveryReport,
    StepStatus, WorkflowDetail, WorkflowPlan, WorkflowState, WorkflowStepSpec, WorkflowStore,
    CURRENT_PLAN_SCHEMA_VERSION,
};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

// ============================================================================
// V8.0.9 — Autonomy Levels 0–4 Policy & Monotonic Non-Escalation
// ============================================================================

/// Explicit V8.0 autonomy hierarchy enforced in Rust before any project or background action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AutonomyLevel {
    /// Level 0 — Observe only (zero mutations).
    Level0ObserveOnly = 0,
    /// Level 1 — Plan and recommend (zero mutating execution).
    #[default]
    Level1PlanAndRecommend = 1,
    /// Level 2 — Execute reversible low-risk local actions within approved roots.
    Level2ReversibleLocal = 2,
    /// Level 3 — Execute approved multi-step tasks (high-impact actions always gated).
    Level3ApprovedMultiStep = 3,
    /// Level 4 — Execute user-configured recurring workflows within strict limits.
    Level4ConfiguredRecurring = 4,
}

impl AutonomyLevel {
    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Level0ObserveOnly,
            1 => Self::Level1PlanAndRecommend,
            2 => Self::Level2ReversibleLocal,
            3 => Self::Level3ApprovedMultiStep,
            _ => Self::Level4ConfiguredRecurring,
        }
    }

    pub fn as_u8(self) -> u8 {
        self as u8
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Level0ObserveOnly => "Level 0 — Observe Only",
            Self::Level1PlanAndRecommend => "Level 1 — Plan & Recommend",
            Self::Level2ReversibleLocal => "Level 2 — Reversible Local",
            Self::Level3ApprovedMultiStep => "Level 3 — Approved Multi-Step",
            Self::Level4ConfiguredRecurring => "Level 4 — Configured Recurring",
        }
    }
}

/// Authoritative policy decision emitted for one proposed tool action under an `AutonomyLevel`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AutonomyDecision {
    pub level: AutonomyLevel,
    pub allowed: bool,
    pub requires_approval: bool,
    pub high_impact: bool,
    pub reason: String,
}

/// Returns true for actions that ALWAYS require explicit human confirmation regardless of level.
pub fn is_high_impact_action(tool_name: &str) -> bool {
    let lower = tool_name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "delete_path"
            | "power_control"
            | "git_push"
            | "confirm_whatsapp_draft"
            | "whatsapp_confirm"
            | "create_whatsapp_draft"
            | "send_email"
            | "publish_artifact"
            | "upload_file"
            | "purchase_item"
            | "browser.upload"
            | "browser.download"
            | "run_powershell"
            | "powershell"
            | "cmd"
            | "bash"
            | "e2b_execute"
    ) || lower.contains("send_message")
        || lower.contains("delete_")
        || lower.contains("publish")
        || lower.contains("purchase")
        || lower.contains("upload_confidential")
}

/// Returns true for strictly read-only observation/inspection tools.
pub fn is_read_only_tool(tool_name: &str) -> bool {
    let lower = tool_name.trim().to_ascii_lowercase();
    lower.starts_with("get_")
        || lower.starts_with("list_")
        || lower.starts_with("read_")
        || lower.starts_with("search_")
        || lower.starts_with("inspect_")
        || lower.starts_with("verify_")
        || lower.ends_with(".inspect_tab")
        || lower.ends_with(".inspect_window")
        || lower.ends_with(".list_windows")
        || lower.ends_with(".list_tabs")
        || lower.ends_with(".get_status")
        || lower == "git_status"
        || lower == "git_diff"
        || lower == "git_log"
        || lower == "docker_list_containers"
        || lower == "computer.capture"
}

/// Evaluates whether `tool_name` may execute under `level`, honoring hard security boundaries.
pub fn evaluate_autonomy(
    level: AutonomyLevel,
    tool_name: &str,
    risk_tier: RiskTier,
    has_explicit_approval: bool,
    is_configured_recurring: bool,
) -> AutonomyDecision {
    let lower = tool_name.trim().to_ascii_lowercase();
    let high_impact = is_high_impact_action(&lower) || risk_tier == RiskTier::High;

    if is_denied_operation(&lower) {
        return AutonomyDecision {
            level,
            allowed: false,
            requires_approval: false,
            high_impact: true,
            reason: format!("Tool '{tool_name}' is permanently denied by security policy."),
        };
    }

    if is_read_only_tool(&lower) && !high_impact {
        return AutonomyDecision {
            level,
            allowed: true,
            requires_approval: false,
            high_impact: false,
            reason: "Read-only observation is permitted across all autonomy levels.".to_string(),
        };
    }

    if high_impact {
        return AutonomyDecision {
            level,
            allowed: has_explicit_approval,
            requires_approval: !has_explicit_approval,
            high_impact: true,
            reason: if has_explicit_approval {
                "Explicit user approval verified for high-impact action.".to_string()
            } else {
                format!(
                    "High-impact action '{tool_name}' requires explicit user confirmation at every autonomy level."
                )
            },
        };
    }

    match level {
        AutonomyLevel::Level0ObserveOnly => AutonomyDecision {
            level,
            allowed: false,
            requires_approval: true,
            high_impact: false,
            reason: "Level 0 (Observe Only) prohibits mutating actions.".to_string(),
        },
        AutonomyLevel::Level1PlanAndRecommend => AutonomyDecision {
            level,
            allowed: false,
            requires_approval: true,
            high_impact: false,
            reason: "Level 1 (Plan & Recommend) prepares plans only; user approval required to act."
                .to_string(),
        },
        AutonomyLevel::Level2ReversibleLocal => {
            if risk_tier == RiskTier::Low {
                AutonomyDecision {
                    level,
                    allowed: true,
                    requires_approval: false,
                    high_impact: false,
                    reason: "Level 2 permits low-risk reversible local action.".to_string(),
                }
            } else {
                AutonomyDecision {
                    level,
                    allowed: has_explicit_approval,
                    requires_approval: !has_explicit_approval,
                    high_impact: false,
                    reason: "Level 2 requires approval for medium-risk mutations.".to_string(),
                }
            }
        }
        AutonomyLevel::Level3ApprovedMultiStep => AutonomyDecision {
            level,
            allowed: has_explicit_approval || risk_tier == RiskTier::Low,
            requires_approval: !has_explicit_approval && risk_tier != RiskTier::Low,
            high_impact: false,
            reason: if has_explicit_approval {
                "Level 3 executes approved multi-step task.".to_string()
            } else {
                "Level 3 requires task/plan approval before medium-risk mutation.".to_string()
            },
        },
        AutonomyLevel::Level4ConfiguredRecurring => {
            if is_configured_recurring {
                AutonomyDecision {
                    level,
                    allowed: true,
                    requires_approval: false,
                    high_impact: false,
                    reason: "Level 4 executes user-configured recurring non-high-impact task within limits."
                        .to_string(),
                }
            } else {
                AutonomyDecision {
                    level,
                    allowed: has_explicit_approval,
                    requires_approval: !has_explicit_approval,
                    high_impact: false,
                    reason: "Level 4 requires task to be explicitly configured as recurring or approved."
                        .to_string(),
                }
            }
        }
    }
}

/// Enforces monotonic non-escalation: the agent may NEVER raise its own autonomy level.
pub fn validate_autonomy_change(
    current: AutonomyLevel,
    requested: AutonomyLevel,
    initiated_by_agent: bool,
) -> Result<AutonomyLevel, String> {
    if initiated_by_agent && requested > current {
        return Err(format!(
            "Security Policy Violation: agent cannot self-escalate autonomy from '{}' to '{}'.",
            current.label(),
            requested.label()
        ));
    }
    Ok(requested)
}

// ============================================================================
// V8.10 — Capability-Aware Model Role Discovery (No Silent Cloud Fallback)
// ============================================================================

/// Selects an actually installed local model matching a role without hard-coding unverified tags.
pub fn select_installed_model_for_role(role: &str, installed_models: &[String]) -> Option<String> {
    let preferred: &[&str] = match role.trim().to_ascii_lowercase().as_str() {
        "coding" | "code" | "agent" => &["mimo-v2.6", "qwen2.5-coder", "qwen3"],
        "planning" | "reasoning" | "planner" => &["qwen3:8b", "qwen3", "qwen3.5:4b"],
        "vision" | "screenshot" => &["qwen3-vl:8b", "qwen3-vl", "vl"],
        "embedding" | "embed" | "rag" => &["nomic-embed-text"],
        _ => &["qwen3.5:4b", "qwen3:8b", "mimo-v2.6"],
    };
    for pref in preferred {
        if let Some(found) = installed_models
            .iter()
            .find(|m| m.to_ascii_lowercase().contains(pref))
        {
            return Some(found.clone());
        }
    }
    None
}

// ============================================================================
// V8.0.2 — Dependency-Aware Project Planner (Reuses `son_workflow::WorkflowPlan`)
// ============================================================================

/// Task specification emitted by `ProjectPlanner` before persistence into `project_tasks`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannedTaskBlueprint {
    pub step_id: String,
    pub title: String,
    pub objective: String,
    pub tool_name: String,
    pub tool_args: Value,
    pub depends_on: Vec<String>,
    pub complexity: String,
    pub estimated_resources: String,
    pub requires_approval: bool,
    pub idempotent: bool,
    pub verification_criteria: String,
    pub milestone_id: Option<String>,
}

/// Complete validated V8.0 dependency-aware project plan draft.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectPlanDraft {
    pub project_id: String,
    pub objective: String,
    pub missing_information: Vec<String>,
    pub risks: Vec<String>,
    pub approval_requirements: Vec<String>,
    pub completion_criteria: Vec<String>,
    pub complexity_estimate: String,
    pub recommended_model_roles: BTreeMap<String, Option<String>>,
    pub parallel_groups: Vec<Vec<String>>,
    pub tasks: Vec<PlannedTaskBlueprint>,
    pub workflow_plan: WorkflowPlan,
}

/// Generates a validated, cycle-free `WorkflowPlan` DAG for a project without inventing deadlines.
pub fn build_project_plan_draft(
    project: &ProjectRecord,
    goals: &[GoalRecord],
    capabilities: &[ToolCapabilityDescriptor],
    installed_models: &[String],
    autonomy: AutonomyLevel,
) -> Result<ProjectPlanDraft, String> {
    let effective_objective = if !project.objective.trim().is_empty() {
        project.objective.trim().to_string()
    } else if !project.description.trim().is_empty() {
        project.description.trim().to_string()
    } else {
        project.name.trim().to_string()
    };
    let lower_obj = effective_objective.to_ascii_lowercase();

    let mut missing = Vec::new();
    if effective_objective.is_empty() {
        missing.push("Project objective is empty; clarify the target outcome.".to_string());
    }
    let is_software = lower_obj.contains("software")
        || lower_obj.contains("code")
        || lower_obj.contains("rust")
        || lower_obj.contains("repo")
        || lower_obj.contains("bug")
        || lower_obj.contains("test");
    let is_research = lower_obj.contains("research")
        || lower_obj.contains("compare")
        || lower_obj.contains("sources")
        || lower_obj.contains("report");
    if is_software && project.workspace_path.is_none() {
        missing.push("No workspace_path configured; specify the local repository directory.".to_string());
    }

    let cap_map: BTreeMap<String, &ToolCapabilityDescriptor> = capabilities
        .iter()
        .filter(|c| c.enabled)
        .map(|c| (c.name.clone(), c))
        .collect();
    let pick_tool = |preferred: &[&str], fallback: &str| -> String {
        for cand in preferred {
            if cap_map.contains_key(*cand) {
                return (*cand).to_string();
            }
        }
        fallback.to_string()
    };

    let mut tasks = Vec::new();
    if is_research {
        let search_tool = pick_tool(&["web_search", "search_web", "get_news"], "web_search");
        let list_tool = pick_tool(&["list_directory", "list_files"], "list_directory");
        let write_tool = pick_tool(&["create_file", "write_file"], "create_file");
        tasks.push(PlannedTaskBlueprint {
            step_id: "s1_gather_sources".to_string(),
            title: "Gather reliable external sources".to_string(),
            objective: format!("Search and collect authoritative references for: {effective_objective}"),
            tool_name: search_tool,
            tool_args: json!({ "query": effective_objective }),
            depends_on: vec![],
            complexity: "low".to_string(),
            estimated_resources: "network_read_only; low_cpu".to_string(),
            requires_approval: false,
            idempotent: true,
            verification_criteria: "Non-empty list of cited public URLs and fenced untrusted snippets.".to_string(),
            milestone_id: None,
        });
        tasks.push(PlannedTaskBlueprint {
            step_id: "s2_inventory_workspace".to_string(),
            title: "Inventory existing local project documents".to_string(),
            objective: "List supporting local documents to organize alongside findings.".to_string(),
            tool_name: list_tool,
            tool_args: json!({ "path": project.workspace_path.clone().unwrap_or_else(|| ".".to_string()) }),
            depends_on: vec![],
            complexity: "low".to_string(),
            estimated_resources: "filesystem_read_only; low_cpu".to_string(),
            requires_approval: false,
            idempotent: true,
            verification_criteria: "Directory listing captured cleanly.".to_string(),
            milestone_id: None,
        });
        tasks.push(PlannedTaskBlueprint {
            step_id: "s3_draft_report".to_string(),
            title: "Prepare structured comparison report".to_string(),
            objective: "Synthesize verified sources into a structured Markdown report artifact.".to_string(),
            tool_name: write_tool,
            tool_args: json!({ "path": "research_report.md" }),
            depends_on: vec!["s1_gather_sources".to_string(), "s2_inventory_workspace".to_string()],
            complexity: "medium".to_string(),
            estimated_resources: "single_llm_model; filesystem_write".to_string(),
            requires_approval: !evaluate_autonomy(autonomy, "create_file", RiskTier::Medium, false, false).allowed,
            idempotent: true,
            verification_criteria: "Artifact file exists, is non-empty UTF-8, and cites gathered sources.".to_string(),
            milestone_id: None,
        });
    } else if is_software {
        let ws = project.workspace_path.clone().unwrap_or_else(|| ".".to_string());
        let list_tool = pick_tool(&["list_directory", "list_files"], "list_directory");
        let git_tool = pick_tool(&["git_status"], "git_status");
        let test_tool = pick_tool(&["run_shell", "get_system_info"], "get_system_info");
        tasks.push(PlannedTaskBlueprint {
            step_id: "s1_scan_repo".to_string(),
            title: "Inspect project layout".to_string(),
            objective: format!("Map repository files and modules at '{ws}'."),
            tool_name: list_tool,
            tool_args: json!({ "path": ws }),
            depends_on: vec![],
            complexity: "low".to_string(),
            estimated_resources: "filesystem_read_only; low_cpu".to_string(),
            requires_approval: false,
            idempotent: true,
            verification_criteria: "Repository structure enumerated.".to_string(),
            milestone_id: None,
        });
        tasks.push(PlannedTaskBlueprint {
            step_id: "s2_check_vcs".to_string(),
            title: "Check repository working-tree status".to_string(),
            objective: "Read git status to preserve all existing user modifications.".to_string(),
            tool_name: git_tool,
            tool_args: json!({ "repo_path": project.workspace_path.clone().unwrap_or_else(|| ".".to_string()) }),
            depends_on: vec![],
            complexity: "low".to_string(),
            estimated_resources: "git_read_only; low_cpu".to_string(),
            requires_approval: false,
            idempotent: true,
            verification_criteria: "Working-tree snapshot recorded before proposing edits.".to_string(),
            milestone_id: None,
        });
        tasks.push(PlannedTaskBlueprint {
            step_id: "s3_verify_baseline".to_string(),
            title: "Verify baseline tests and diagnostics".to_string(),
            objective: "Identify highest-priority failing checks and defects before planning edits.".to_string(),
            tool_name: test_tool.clone(),
            tool_args: json!({}),
            depends_on: vec!["s1_scan_repo".to_string(), "s2_check_vcs".to_string()],
            complexity: "medium".to_string(),
            estimated_resources: "cpu_build; bounded_memory".to_string(),
            requires_approval: !evaluate_autonomy(autonomy, &test_tool, RiskTier::Medium, false, false).allowed,
            idempotent: true,
            verification_criteria: "Diagnostic output recorded with zero unverified claims.".to_string(),
            milestone_id: None,
        });
    } else {
        let mut prev: Option<String> = None;
        for g in goals {
            for ms in &g.milestones {
                if ms.status.eq_ignore_ascii_case("completed") {
                    continue;
                }
                let sid = format!("ms_{}", tasks.len() + 1);
                let tool = pick_tool(&["get_system_info"], "get_system_info");
                let deps = prev.iter().cloned().collect::<Vec<_>>();
                tasks.push(PlannedTaskBlueprint {
                    step_id: sid.clone(),
                    title: ms.title.clone(),
                    objective: format!("Advance milestone '{}' for goal '{}'.", ms.title, g.title),
                    tool_name: tool,
                    tool_args: json!({}),
                    depends_on: deps,
                    complexity: "medium".to_string(),
                    estimated_resources: "single_llm_model; low_cpu".to_string(),
                    requires_approval: autonomy < AutonomyLevel::Level3ApprovedMultiStep,
                    idempotent: false,
                    verification_criteria: format!("Measurable evidence confirming milestone '{}'.", ms.title),
                    milestone_id: Some(ms.milestone_id.clone()),
                });
                prev = Some(sid);
            }
        }
        if tasks.is_empty() {
            tasks.push(PlannedTaskBlueprint {
                step_id: "s1_assess_project".to_string(),
                title: "Assess project scope and current state".to_string(),
                objective: format!("Collect current state for: {effective_objective}"),
                tool_name: pick_tool(&["get_system_info"], "get_system_info"),
                tool_args: json!({}),
                depends_on: vec![],
                complexity: "low".to_string(),
                estimated_resources: "read_only; low_cpu".to_string(),
                requires_approval: false,
                idempotent: true,
                verification_criteria: "Baseline state recorded.".to_string(),
                milestone_id: None,
            });
        }
    }

    let mut risks = Vec::new();
    let mut approval_requirements = Vec::new();
    let mut completion_criteria = Vec::new();
    let mut steps = Vec::with_capacity(tasks.len());
    for t in &tasks {
        if t.requires_approval {
            approval_requirements.push(format!("Step '{}' ({}) requires user approval.", t.title, t.tool_name));
        }
        if !t.idempotent {
            risks.push(format!("Step '{}' is non-idempotent; interrupted runs require reconciliation.", t.title));
        }
        completion_criteria.push(t.verification_criteria.clone());
        let risk_str = if is_high_impact_action(&t.tool_name) {
            "high"
        } else if is_read_only_tool(&t.tool_name) {
            "low"
        } else {
            "medium"
        };
        steps.push(WorkflowStepSpec {
            step_id: t.step_id.clone(),
            title: t.title.clone(),
            description: t.objective.clone(),
            tool_name: t.tool_name.clone(),
            arguments: t.tool_args.clone(),
            dependencies: t.depends_on.clone(),
            expected_result: t.verification_criteria.clone(),
            risk_tier: risk_str.to_string(),
            requires_approval: t.requires_approval,
            retry_eligible: t.idempotent,
            idempotent: t.idempotent,
            max_retries: if t.idempotent { 2 } else { 0 },
            timeout_seconds: 60.0,
            required: true,
            completion_condition: CompletionCondition::NonEmptyOutput,
        });
    }

    let mut model_roles = BTreeMap::new();
    model_roles.insert("general".to_string(), select_installed_model_for_role("general", installed_models));
    model_roles.insert("planning".to_string(), select_installed_model_for_role("planning", installed_models));
    model_roles.insert("coding".to_string(), select_installed_model_for_role("coding", installed_models));
    model_roles.insert("vision".to_string(), select_installed_model_for_role("vision", installed_models));
    model_roles.insert("embedding".to_string(), select_installed_model_for_role("embedding", installed_models));

    let planner_model = model_roles
        .get("planning")
        .and_then(|o| o.clone())
        .unwrap_or_else(|| "deterministic_v8_planner".to_string());

    let workflow_plan = WorkflowPlan {
        schema_version: CURRENT_PLAN_SCHEMA_VERSION.to_string(),
        planner_model,
        summary: format!("V8 DAG plan ({} tasks) for project '{}'", tasks.len(), project.name),
        steps,
    };

    // Reuse authoritative DAG cycle & dependency validation from `son-workflow`.
    validate_and_toposort(&workflow_plan.steps).map_err(|e| e.to_string())?;
    let parallel_groups = compute_parallel_layers(&tasks);

    let complexity_estimate = if tasks.len() >= 4 {
        "high"
    } else if tasks.len() >= 2 {
        "medium"
    } else {
        "low"
    }
    .to_string();

    Ok(ProjectPlanDraft {
        project_id: project.project_id.clone(),
        objective: effective_objective,
        missing_information: missing,
        risks,
        approval_requirements,
        completion_criteria,
        complexity_estimate,
        recommended_model_roles: model_roles,
        parallel_groups,
        tasks,
        workflow_plan,
    })
}

fn compute_parallel_layers(tasks: &[PlannedTaskBlueprint]) -> Vec<Vec<String>> {
    let mut done: BTreeSet<String> = BTreeSet::new();
    let mut remaining: Vec<&PlannedTaskBlueprint> = tasks.iter().collect();
    let mut layers = Vec::new();
    while !remaining.is_empty() {
        let ready: Vec<String> = remaining
            .iter()
            .filter(|t| t.depends_on.iter().all(|d| done.contains(d)))
            .map(|t| t.step_id.clone())
            .collect();
        if ready.is_empty() {
            break;
        }
        for id in &ready {
            done.insert(id.clone());
        }
        remaining.retain(|t| !done.contains(&t.step_id));
        layers.push(ready);
    }
    layers
}

// ============================================================================
// V8.0.6 — 5-Stage Observe-Act-Verify Result Verifier
// ============================================================================

/// Distinct verification outcome ensuring tool `SUCCESS` alone never marks a task completed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationOutcome {
    pub requested: bool,
    pub attempted: bool,
    pub tool_returned_success: bool,
    pub external_state_changed: bool,
    pub objective_achieved: bool,
    pub evidence_kind: String,
    pub sha256: Option<String>,
    pub detail: String,
    pub artifact_report: Option<ArtifactVerificationReport>,
}

impl VerificationOutcome {
    /// Strict gate: a project task may only be marked `Completed` when ALL 5 stages hold true.
    pub fn can_mark_completed(&self) -> bool {
        self.requested
            && self.attempted
            && self.tool_returned_success
            && self.external_state_changed
            && self.objective_achieved
    }
}

/// Computes SHA-256 hex digest of an existing file via streaming 64 KiB reads so large
/// artifacts never spike RAM usage on 16 GB Windows systems.
pub fn compute_file_sha256(path: &Path) -> Option<String> {
    use std::io::{BufReader, Read};
    let file = fs::File::open(path).ok()?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    Some(digest.iter().map(|b| format!("{b:02X}")).collect())
}

/// Verifies a generated file or document artifact on disk across all 5 Observe-Act-Verify stages.
pub fn verify_artifact_outcome(
    attempted: bool,
    tool_returned_success: bool,
    path: &Path,
) -> VerificationOutcome {
    let report = verify_generated_artifact(path);
    let sha = if report.exists && report.non_empty {
        compute_file_sha256(path)
    } else {
        None
    };
    let state_changed = report.exists && report.non_empty;
    let achieved = state_changed && report.structurally_valid;
    VerificationOutcome {
        requested: true,
        attempted,
        tool_returned_success,
        external_state_changed: state_changed,
        objective_achieved: achieved,
        evidence_kind: "artifact".to_string(),
        sha256: sha,
        detail: report.detail.clone(),
        artifact_report: Some(report),
    }
}

/// Verifies code/test execution evidence using real exit code and non-empty test summary.
pub fn verify_code_test_outcome(
    tool_returned_success: bool,
    exit_code: i32,
    test_summary: &str,
) -> VerificationOutcome {
    let trimmed = test_summary.trim();
    let state_changed = !trimmed.is_empty();
    let achieved = tool_returned_success && exit_code == 0 && state_changed;
    VerificationOutcome {
        requested: true,
        attempted: true,
        tool_returned_success,
        external_state_changed: state_changed,
        objective_achieved: achieved,
        evidence_kind: "code_tests".to_string(),
        sha256: None,
        detail: if achieved {
            format!("Test suite exited 0: {trimmed}")
        } else {
            format!("Verification failed (exit_code={exit_code}, summary='{trimmed}')")
        },
        artifact_report: None,
    }
}

/// Verifies browser navigation/action result using actual observed URL and DOM/title state.
pub fn verify_browser_outcome(
    tool_returned_success: bool,
    expected_url_prefix: &str,
    observed_url: &str,
    observed_title: &str,
) -> VerificationOutcome {
    let url_ok = !observed_url.trim().is_empty()
        && observed_url
            .to_ascii_lowercase()
            .starts_with(&expected_url_prefix.trim().to_ascii_lowercase());
    let state_changed = !observed_url.trim().is_empty();
    let achieved = tool_returned_success && url_ok && !observed_title.trim().is_empty();
    VerificationOutcome {
        requested: true,
        attempted: true,
        tool_returned_success,
        external_state_changed: state_changed,
        objective_achieved: achieved,
        evidence_kind: "browser_state".to_string(),
        sha256: None,
        detail: if achieved {
            format!("Observed '{observed_url}' ('{observed_title}')")
        } else {
            format!("Browser state did not satisfy '{expected_url_prefix}' (observed='{observed_url}', title='{observed_title}')")
        },
        artifact_report: None,
    }
}

/// Verifies a durable `son-workflow` execution detail across all 5 Observe-Act-Verify stages.
/// Never marks `objective_achieved` merely because a tool returned success unless every required
/// workflow step actually succeeded AND passed its completion condition check (`step.verified`).
pub fn verify_workflow_outcome(detail: &WorkflowDetail) -> VerificationOutcome {
    let required_steps: Vec<_> = detail.steps.iter().filter(|s| s.required).collect();
    if required_steps.is_empty() {
        return VerificationOutcome {
            requested: true,
            attempted: detail.workflow.started_at.is_some(),
            tool_returned_success: false,
            external_state_changed: false,
            objective_achieved: false,
            evidence_kind: "workflow_outputs".to_string(),
            sha256: None,
            detail: "Workflow contains zero required steps to verify.".to_string(),
            artifact_report: None,
        };
    }
    let attempted = detail.workflow.started_at.is_some()
        || required_steps.iter().any(|s| s.started_at.is_some() || s.retry_count > 0);
    let tool_ok = detail.workflow.state == WorkflowState::Completed
        && required_steps
            .iter()
            .all(|s| s.status == StepStatus::Succeeded);
    let all_verified = required_steps.iter().all(|s| s.verified);
    let state_changed = required_steps.iter().any(|s| {
        s.output.as_ref().is_some_and(|v| match v {
            Value::Null => false,
            Value::String(st) => !st.is_empty(),
            Value::Object(m) => !m.is_empty(),
            Value::Array(a) => !a.is_empty(),
            _ => true,
        })
    });
    let achieved = tool_ok && all_verified && state_changed;
    VerificationOutcome {
        requested: true,
        attempted,
        tool_returned_success: tool_ok,
        external_state_changed: state_changed,
        objective_achieved: achieved,
        evidence_kind: "workflow_outputs".to_string(),
        sha256: None,
        detail: if achieved {
            format!(
                "Verified {}/{} required workflow step(s) completed with non-empty verified outputs.",
                required_steps.len(),
                required_steps.len()
            )
        } else {
            format!(
                "Workflow '{}' state={:?}, tool_ok={tool_ok}, all_verified={all_verified}, state_changed={state_changed}",
                detail.workflow.workflow_id, detail.workflow.state
            )
        },
        artifact_report: None,
    }
}

/// Helper rejecting task completion unless the 5-stage `VerificationOutcome` actually passed.
pub fn commit_verified_task_completion(
    mem: &StructuredMemory,
    task_id: &str,
    outcome: &VerificationOutcome,
    actor: &str,
) -> Result<bool, String> {
    if !outcome.can_mark_completed() {
        let ver_json = serde_json::to_value(outcome).unwrap_or_else(|_| json!({}));
        let _ = mem.update_project_task_state(
            task_id,
            V8TaskStatus::Failed,
            Some(&format!("Verification did not pass: {}", outcome.detail)),
            Some(&ver_json),
            Some("verification_failed"),
            None,
            actor,
            false,
        );
        return Err(format!(
            "Task '{task_id}' cannot be marked completed without passing all 5 verification stages: {}",
            outcome.detail
        ));
    }
    let ver_json = serde_json::to_value(outcome).unwrap_or_else(|_| json!({}));
    mem.update_project_task_state(
        task_id,
        V8TaskStatus::Completed,
        Some(&outcome.detail),
        Some(&ver_json),
        None,
        None,
        actor,
        false,
    )
    .map_err(|e| e.to_string())
}

// ============================================================================
// V8.0.3 — Persistent Project Execution Supervisor & Restart Reconciliation
// ============================================================================

/// Summary returned after reconciling a project's persisted tasks & linked workflows on restart.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProjectRecoverySummary {
    pub project_id: String,
    pub workflow_recovery: RecoveryReport,
    pub preserved_completed: Vec<String>,
    pub reconciled_artifact_present: Vec<String>,
    pub blocked_non_idempotent: Vec<String>,
    pub reapproval_required: Vec<String>,
}

/// Reconciles interrupted project tasks across backend restarts WITHOUT replaying side effects.
pub fn reconcile_project_after_restart(
    mem: &StructuredMemory,
    wf_store: &WorkflowStore,
    project_id: &str,
    current_boot_id: &str,
) -> Result<ProjectRecoverySummary, MemoryError> {
    let wf_report = recover_incomplete_workflows(wf_store, current_boot_id).unwrap_or_default();
    let tasks = mem.list_project_tasks(project_id)?;
    let detail_artifacts: Vec<ProjectArtifactRecord> = mem
        .get_project_detail(project_id)?
        .map(|d| d.artifacts)
        .unwrap_or_default();

    let mut summary = ProjectRecoverySummary {
        project_id: project_id.to_string(),
        workflow_recovery: wf_report,
        ..Default::default()
    };

    for task in tasks {
        match task.status {
            V8TaskStatus::Completed => {
                summary.preserved_completed.push(task.task_id);
            }
            V8TaskStatus::Running | V8TaskStatus::Retrying => {
                // First reconcile external disk state if this task already emitted an artifact.
                let valid_art = detail_artifacts
                    .iter()
                    .find(|a| a.task_id.as_deref() == Some(task.task_id.as_str()))
                    .map(|a| verify_generated_artifact(Path::new(&a.path)))
                    .filter(|r| r.structurally_valid);

                if let Some(art_rep) = valid_art {
                    let _ = mem.update_project_task_state(
                        &task.task_id,
                        V8TaskStatus::Blocked,
                        Some(&format!(
                            "Artifact '{}' already exists and is structurally valid ({} B); review before re-running.",
                            art_rep.path, art_rep.byte_size
                        )),
                        None,
                        Some("artifact_already_present_verify_before_retry"),
                        task.workflow_id.as_deref(),
                        "system:recovery",
                        false,
                    );
                    summary.reconciled_artifact_present.push(task.task_id);
                } else if !task.idempotent {
                    let _ = mem.update_project_task_state(
                        &task.task_id,
                        V8TaskStatus::Blocked,
                        Some("Interrupted non-idempotent task held for manual inspection to prevent duplicate side effects."),
                        None,
                        Some("manual_verification_required_non_idempotent"),
                        task.workflow_id.as_deref(),
                        "system:recovery",
                        false,
                    );
                    summary.blocked_non_idempotent.push(task.task_id);
                } else {
                    let _ = mem.update_project_task_state(
                        &task.task_id,
                        V8TaskStatus::Ready,
                        Some("Interrupted idempotent task reset to Ready for safe resume."),
                        None,
                        Some("safe_idempotent_retry_ready"),
                        task.workflow_id.as_deref(),
                        "system:recovery",
                        false,
                    );
                }
            }
            V8TaskStatus::WaitingForApproval => {
                // Check if linked workflow approval expired across boot; never auto-approve!
                let expired_or_recovery = task
                    .workflow_id
                    .as_deref()
                    .and_then(|wid| wf_store.get_workflow_detail(wid).ok())
                    .is_some_and(|d| {
                        d.workflow.state == WorkflowState::RecoveryRequired
                            || d.steps
                                .iter()
                                .any(|s| s.status == StepStatus::RecoveryRequired)
                    });
                if expired_or_recovery {
                    let _ = mem.update_project_task_state(
                        &task.task_id,
                        V8TaskStatus::WaitingForApproval,
                        Some("Approval token invalidated by restart; explicit re-approval required."),
                        None,
                        Some("approval_expired_reapproval_required"),
                        task.workflow_id.as_deref(),
                        "system:recovery",
                        false,
                    );
                }
                summary.reapproval_required.push(task.task_id);
            }
            _ => {}
        }
    }

    Ok(summary)
}

/// Computes which pending tasks in a project are currently `Ready` (all dependencies `Completed`).
pub fn ready_project_tasks(tasks: &[ProjectTaskRecord]) -> Vec<ProjectTaskRecord> {
    let completed: BTreeSet<&str> = tasks
        .iter()
        .filter(|t| t.status == V8TaskStatus::Completed)
        .map(|t| t.task_id.as_str())
        .collect();
    tasks
        .iter()
        .filter(|t| {
            matches!(t.status, V8TaskStatus::Pending | V8TaskStatus::Ready)
                && t.depends_on.iter().all(|d| completed.contains(d.as_str()))
        })
        .cloned()
        .collect()
}

// ============================================================================
// V8.0.7 — Read-Only, Quiet-Hours-Aware Proactive Assistance Digest
// ============================================================================

/// User-configured settings governing read-only proactive project summaries & reminders.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ProactiveSettings {
    pub enabled: bool,
    pub quiet_hours_enabled: bool,
    pub quiet_start_hour: u8,
    pub quiet_end_hour: u8,
    pub max_items_per_digest: usize,
    pub max_runs_per_day: u32,
    pub allow_overdue_reminders: bool,
    pub allow_blocked_alerts: bool,
    pub allow_unfinished_summaries: bool,
    /// Explicitly user-authorized local Git repositories for read-only status checks (never arbitrary paths).
    pub watched_repos: Vec<String>,
}

impl Default for ProactiveSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            quiet_hours_enabled: false,
            quiet_start_hour: 22,
            quiet_end_hour: 7,
            max_items_per_digest: 15,
            max_runs_per_day: 12,
            allow_overdue_reminders: true,
            allow_blocked_alerts: true,
            allow_unfinished_summaries: true,
            watched_repos: Vec::new(),
        }
    }
}

/// Strictly read-only `git status --short` watch over explicitly user-configured repositories.
/// Rejects option-like paths, disables `core.fsmonitor`, uses `--no-optional-locks`, and bounds runtime.
pub fn collect_authorized_repo_digest_items(
    watched_repos: &[String],
    cap: usize,
) -> Vec<ProactiveDigestItem> {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let mut items = Vec::new();
    for raw in watched_repos {
        if items.len() >= cap {
            break;
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('-') {
            continue;
        }
        let Ok(repo) = fs::canonicalize(trimmed) else {
            continue;
        };
        if !repo.is_dir() || !repo.join(".git").exists() {
            continue;
        }
        let repo_str = repo.to_string_lossy();
        let clean_repo = repo_str.strip_prefix(r"\\?\").unwrap_or(&repo_str);
        let mut child = match Command::new("git")
            .args([
                "-C",
                clean_repo,
                "-c",
                "core.fsmonitor=false",
                "--no-optional-locks",
                "status",
                "--short",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(err) => {
                tracing::warn!(repo = clean_repo, error = %err, "Failed spawning read-only git digest check");
                continue;
            }
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break Some(st),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    tracing::warn!(repo = clean_repo, "Timed out running read-only git digest check");
                    break None;
                }
            }
        };
        if status.is_some_and(|s| s.success()) {
            let mut text = String::new();
            if let Some(mut stdout) = child.stdout.take() {
                use std::io::Read;
                let _ = stdout.by_ref().take(65_536).read_to_string(&mut text);
            }
            let count = text.lines().filter(|l| !l.trim().is_empty()).count();
            if count > 0 {
                items.push(ProactiveDigestItem {
                    kind: "repo_watch".to_string(),
                    project_id: None,
                    title: format!(
                        "Authorized repo changes: {}",
                        repo.file_name().and_then(|n| n.to_str()).unwrap_or(clean_repo)
                    ),
                    detail: format!("{count} modified/untracked entry(ies) detected (read-only watch)."),
                });
            }
        }
    }
    items
}

/// One read-only proactive advisory item surfaced to the user (never auto-executes actions).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProactiveDigestItem {
    pub kind: String,
    pub project_id: Option<String>,
    pub title: String,
    pub detail: String,
}

/// Generated proactive summary digest respecting quiet hours and item budgets.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProactiveDigest {
    pub generated_at: String,
    pub suppressed_by_quiet_hours: bool,
    pub disabled: bool,
    pub items: Vec<ProactiveDigestItem>,
}

/// Returns true when `hour` falls inside `[start, end)` accounting for overnight wrap (e.g. `22..7`).
pub fn is_quiet_hour(hour: u8, start: u8, end: u8) -> bool {
    let h = hour % 24;
    let s = start % 24;
    let e = end % 24;
    if s == e {
        return false;
    }
    if s < e {
        h >= s && h < e
    } else {
        h >= s || h < e
    }
}

/// Builds a strictly read-only proactive summary from persisted user projects, goals, and tasks.
pub fn build_proactive_digest(
    mem: &StructuredMemory,
    settings: &ProactiveSettings,
    current_hour_local: u8,
    now_rfc3339: &str,
) -> Result<ProactiveDigest, MemoryError> {
    if !settings.enabled {
        return Ok(ProactiveDigest {
            generated_at: now_rfc3339.to_string(),
            suppressed_by_quiet_hours: false,
            disabled: true,
            items: Vec::new(),
        });
    }
    if settings.quiet_hours_enabled
        && is_quiet_hour(
            current_hour_local,
            settings.quiet_start_hour,
            settings.quiet_end_hour,
        )
    {
        return Ok(ProactiveDigest {
            generated_at: now_rfc3339.to_string(),
            suppressed_by_quiet_hours: true,
            disabled: false,
            items: Vec::new(),
        });
    }

    let cap = settings.max_items_per_digest.max(1);
    let mut items = Vec::new();

    if settings.allow_overdue_reminders {
        let overdue = mem.list_overdue_items(now_rfc3339)?;
        for g in overdue.overdue_goals {
            if items.len() >= cap {
                break;
            }
            items.push(ProactiveDigestItem {
                kind: "overdue_goal".to_string(),
                project_id: g.project_id,
                title: g.title,
                detail: format!("Target date passed ({})", g.target_date.unwrap_or_default()),
            });
        }
        for ms in overdue.overdue_milestones {
            if items.len() >= cap {
                break;
            }
            items.push(ProactiveDigestItem {
                kind: "overdue_milestone".to_string(),
                project_id: None,
                title: ms.title,
                detail: format!("Milestone due ({})", ms.due_at.unwrap_or_default()),
            });
        }
    }

    if settings.allow_blocked_alerts || settings.allow_unfinished_summaries {
        let unfinished = mem.list_unfinished_tasks(cap)?;
        for t in unfinished {
            if items.len() >= cap {
                break;
            }
            let is_blocked = matches!(
                t.status,
                V8TaskStatus::Blocked | V8TaskStatus::WaitingForApproval | V8TaskStatus::Failed
            );
            if is_blocked && settings.allow_blocked_alerts {
                items.push(ProactiveDigestItem {
                    kind: "blocked_task".to_string(),
                    project_id: Some(t.project_id),
                    title: t.title,
                    detail: format!("Status: {} {}", t.status.as_str(), t.recovery_state.unwrap_or_default()),
                });
            } else if !is_blocked && settings.allow_unfinished_summaries {
                items.push(ProactiveDigestItem {
                    kind: "unfinished_task".to_string(),
                    project_id: Some(t.project_id),
                    title: t.title,
                    detail: format!("Status: {}", t.status.as_str()),
                });
            }
        }
    }

    if !settings.watched_repos.is_empty() && items.len() < cap {
        let remaining = cap - items.len();
        items.extend(collect_authorized_repo_digest_items(&settings.watched_repos, remaining));
    }

    Ok(ProactiveDigest {
        generated_at: now_rfc3339.to_string(),
        suppressed_by_quiet_hours: false,
        disabled: false,
        items,
    })
}
