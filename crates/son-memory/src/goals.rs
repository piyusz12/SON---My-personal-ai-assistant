//! Profile-scoped Projects, Goals, Milestones & Goal-to-Plan conversion (`son-memory::goals`).
//!
//! Backed directly by `StructuredMemory`'s WAL SQLite connection so every user profile
//! maintains strictly isolated projects, goals, milestones, progress metrics, overdue items,
//! and active coworker context summaries.

use crate::structured::{MemoryError, StructuredMemory};
use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Active or archived Project workspace record belonging to one profile.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectRecord {
    pub project_id: String,
    pub name: String,
    pub description: String,
    pub workspace_path: Option<String>,
    pub status: String,
    pub priority: i64,
    pub summary: String,
    pub tags: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub objective: String,
    #[serde(default)]
    pub deadline: Option<String>,
    #[serde(default = "default_autonomy_level")]
    pub autonomy_level: u8,
    #[serde(default = "default_approval_policy")]
    pub approval_policy: String,
    #[serde(default)]
    pub profile_id: Option<String>,
}

fn default_autonomy_level() -> u8 {
    1
}

fn default_approval_policy() -> String {
    "ask_protected".to_string()
}

/// Explicit V8.0 lifecycle states for a persisted project task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum V8TaskStatus {
    Pending,
    Ready,
    Running,
    WaitingForApproval,
    Blocked,
    Retrying,
    Completed,
    Failed,
    Cancelled,
}

impl V8TaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Ready => "ready",
            Self::Running => "running",
            Self::WaitingForApproval => "waiting_for_approval",
            Self::Blocked => "blocked",
            Self::Retrying => "retrying",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ready" => Self::Ready,
            "running" => Self::Running,
            "waiting_for_approval" => Self::WaitingForApproval,
            "blocked" => Self::Blocked,
            "retrying" => Self::Retrying,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            _ => Self::Pending,
        }
    }
}

/// V8.0 memory classification taxonomy separating preferences, project knowledge, and temporary context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryScope {
    UserPreference,
    ProfileContext,
    ProjectKnowledge,
    TaskHistory,
    ConversationHistory,
    WorkingContext,
    ExplicitSaved,
}

impl MemoryScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UserPreference => "user_preference",
            Self::ProfileContext => "profile_context",
            Self::ProjectKnowledge => "project_knowledge",
            Self::TaskHistory => "task_history",
            Self::ConversationHistory => "conversation_history",
            Self::WorkingContext => "working_context",
            Self::ExplicitSaved => "explicit_saved",
        }
    }

    pub fn parse_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "user_preference" => Self::UserPreference,
            "profile_context" => Self::ProfileContext,
            "project_knowledge" => Self::ProjectKnowledge,
            "task_history" => Self::TaskHistory,
            "conversation_history" => Self::ConversationHistory,
            "working_context" => Self::WorkingContext,
            _ => Self::ExplicitSaved,
        }
    }
}

/// Persisted dependency-aware task belonging to a project.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectTaskRecord {
    pub task_id: String,
    pub project_id: String,
    pub goal_id: Option<String>,
    pub milestone_id: Option<String>,
    pub title: String,
    pub objective: String,
    pub execution_plan_json: serde_json::Value,
    pub status: V8TaskStatus,
    pub priority: i64,
    pub complexity: String,
    pub depends_on: Vec<String>,
    pub tool_name: Option<String>,
    pub tool_args: serde_json::Value,
    pub requires_approval: bool,
    pub idempotent: bool,
    pub verification_criteria: String,
    pub verification: Option<serde_json::Value>,
    pub execution_history: Vec<serde_json::Value>,
    pub workflow_id: Option<String>,
    pub result_summary: String,
    pub recovery_state: Option<String>,
    pub attempt_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

/// Persisted artifact file verified and linked to a project (and optionally a task).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectArtifactRecord {
    pub artifact_id: String,
    pub project_id: String,
    pub task_id: Option<String>,
    pub path: String,
    pub kind: String,
    pub byte_size: i64,
    pub sha256: Option<String>,
    pub structurally_valid: bool,
    pub verification_detail: String,
    pub created_at: String,
}

/// Persisted architectural or product decision attached to a project.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectDecisionRecord {
    pub decision_id: String,
    pub project_id: String,
    pub title: String,
    pub rationale: String,
    pub decided_by: String,
    pub status: String,
    pub created_at: String,
}

/// Append-only progress audit event for a project.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectProgressEventRecord {
    pub event_id: String,
    pub project_id: String,
    pub task_id: Option<String>,
    pub event_type: String,
    pub actor: String,
    pub summary: String,
    pub metadata: serde_json::Value,
    pub created_at: String,
}

/// Scoped memory entry returned for project inspection without mixing profiles or scopes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScopedMemoryRecord {
    pub id: i64,
    pub fact: String,
    pub category: String,
    pub memory_scope: String,
    pub project_id: Option<String>,
    pub goal_id: Option<String>,
    pub confidence: f64,
    pub pinned: bool,
    pub expires_at: Option<String>,
    pub confirmation_status: String,
    pub created_at: String,
}

/// Persisted row in the V8.1 durable idempotency ledger preventing duplicate side effects.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdempotencyRecord {
    pub idempotency_key: String,
    pub project_id: String,
    pub task_id: String,
    pub tool_name: String,
    pub status: String,
    pub result_summary: String,
    pub artifact_path: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Complete hydrated view of one V8.0 project workspace.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectDetailRecord {
    pub project: ProjectRecord,
    pub goals: Vec<GoalRecord>,
    pub tasks: Vec<ProjectTaskRecord>,
    pub artifacts: Vec<ProjectArtifactRecord>,
    pub decisions: Vec<ProjectDecisionRecord>,
    pub progress_history: Vec<ProjectProgressEventRecord>,
    pub memories: Vec<ScopedMemoryRecord>,
    pub completed_tasks: usize,
    pub total_tasks: usize,
    pub task_progress_percent: f64,
}

/// Persisted Milestone row linked to a Goal (`ON DELETE CASCADE`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MilestoneRecord {
    pub milestone_id: String,
    pub goal_id: String,
    pub title: String,
    pub status: String,
    pub due_at: Option<String>,
    pub completed_at: Option<String>,
    pub created_at: String,
}

/// Persisted Goal row optionally attached to a `ProjectRecord`, including milestone rollup.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoalRecord {
    pub goal_id: String,
    pub project_id: Option<String>,
    pub title: String,
    pub description: String,
    pub status: String,
    pub priority: i64,
    pub target_date: Option<String>,
    pub progress_percent: f64,
    pub blocker_reason: Option<String>,
    pub next_action: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub milestones: Vec<MilestoneRecord>,
}

/// Generated actionable step descriptor converted from a Goal + remaining Milestones.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoalPlanStep {
    pub step_index: usize,
    pub title: String,
    pub milestone_id: Option<String>,
    pub suggested_tool: String,
    pub expected_outcome: String,
}

/// Generated Goal-to-Plan execution blueprint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoalExecutionBlueprint {
    pub goal_id: String,
    pub goal_title: String,
    pub workflow_objective: String,
    pub progress_percent: f64,
    pub steps: Vec<GoalPlanStep>,
}

/// Overdue goals & milestones returned by deadline checks.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OverdueReport {
    pub overdue_goals: Vec<GoalRecord>,
    pub overdue_milestones: Vec<MilestoneRecord>,
}

impl StructuredMemory {
    pub fn create_project(
        &self,
        name: &str,
        description: &str,
        workspace_path: Option<&str>,
        priority: i64,
        tags: &[String],
    ) -> Result<ProjectRecord, MemoryError> {
        self.create_project_v8(name, description, "", workspace_path, priority, None, 1, "ask_protected", None, tags)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_project_v8(
        &self,
        name: &str,
        description: &str,
        objective: &str,
        workspace_path: Option<&str>,
        priority: i64,
        deadline: Option<&str>,
        autonomy_level: u8,
        approval_policy: &str,
        profile_id: Option<&str>,
        tags: &[String],
    ) -> Result<ProjectRecord, MemoryError> {
        let project_id = format!("prj_{}", Uuid::new_v4().simple());
        let now = Utc::now().to_rfc3339();
        let tags_json = serde_json::to_string(tags).unwrap_or_else(|_| "[]".to_string());
        let clamped_autonomy = autonomy_level.min(4);
        let clean_policy = if approval_policy.trim().is_empty() {
            "ask_protected"
        } else {
            approval_policy.trim()
        };
        let clean_deadline = deadline.map(str::trim).filter(|s| !s.is_empty());
        let clean_profile = profile_id.map(str::trim).filter(|s| !s.is_empty());
        let clean_ws = workspace_path.map(str::trim).filter(|s| !s.is_empty());
        {
            let conn = self.lock_conn();
            conn.execute(
                "INSERT INTO projects (project_id, name, description, workspace_path, status, priority, summary, tags_json, created_at, updated_at, objective, deadline, autonomy_level, approval_policy, profile_id)
                 VALUES (?1, ?2, ?3, ?4, 'active', ?5, '', ?6, ?7, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    project_id,
                    name.trim(),
                    description.trim(),
                    clean_ws,
                    priority.clamp(1, 5),
                    tags_json,
                    now,
                    objective.trim(),
                    clean_deadline,
                    clamped_autonomy as i64,
                    clean_policy,
                    clean_profile,
                ],
            )?;
        }
        let _ = self.record_project_event(
            &project_id,
            None,
            "project_created",
            "user",
            &format!("Created project '{}'", name.trim()),
            &serde_json::json!({ "autonomy_level": clamped_autonomy, "deadline": clean_deadline }),
        );
        Ok(ProjectRecord {
            project_id,
            name: name.trim().to_string(),
            description: description.trim().to_string(),
            workspace_path: clean_ws.map(str::to_string),
            status: "active".to_string(),
            priority: priority.clamp(1, 5),
            summary: String::new(),
            tags: tags.to_vec(),
            created_at: now.clone(),
            updated_at: now,
            objective: objective.trim().to_string(),
            deadline: clean_deadline.map(str::to_string),
            autonomy_level: clamped_autonomy,
            approval_policy: clean_policy.to_string(),
            profile_id: clean_profile.map(str::to_string),
        })
    }

    pub fn get_project(&self, project_id: &str) -> Result<Option<ProjectRecord>, MemoryError> {
        let conn = self.lock_conn();
        let rec = conn
            .query_row(
                "SELECT project_id, name, description, workspace_path, status, priority, summary, tags_json, created_at, updated_at, objective, deadline, autonomy_level, approval_policy, profile_id
                 FROM projects WHERE project_id = ?1",
                params![project_id],
                map_project_row,
            )
            .optional()?;
        Ok(rec)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_project(
        &self,
        project_id: &str,
        name: Option<&str>,
        description: Option<&str>,
        objective: Option<&str>,
        workspace_path: Option<&str>,
        priority: Option<i64>,
        deadline: Option<&str>,
        summary: Option<&str>,
        autonomy_level: Option<u8>,
    ) -> Result<Option<ProjectRecord>, MemoryError> {
        let now = Utc::now().to_rfc3339();
        let changed = {
            let conn = self.lock_conn();
            let autonomy_i64 = autonomy_level.map(|v| v.min(4) as i64);
            let prio_clamped = priority.map(|p| p.clamp(1, 5));
            conn.execute(
                "UPDATE projects
                 SET name = COALESCE(?1, name),
                     description = COALESCE(?2, description),
                     objective = COALESCE(?3, objective),
                     workspace_path = COALESCE(?4, workspace_path),
                     priority = COALESCE(?5, priority),
                     deadline = COALESCE(?6, deadline),
                     summary = COALESCE(?7, summary),
                     autonomy_level = COALESCE(?8, autonomy_level),
                     updated_at = ?9
                 WHERE project_id = ?10",
                params![
                    name.map(str::trim).filter(|s| !s.is_empty()),
                    description.map(str::trim),
                    objective.map(str::trim),
                    workspace_path.map(str::trim).filter(|s| !s.is_empty()),
                    prio_clamped,
                    deadline.map(str::trim).filter(|s| !s.is_empty()),
                    summary.map(str::trim),
                    autonomy_i64,
                    now,
                    project_id,
                ],
            )?
        };
        if changed == 0 {
            return Ok(None);
        }
        let _ = self.record_project_event(
            project_id,
            None,
            "project_updated",
            "user",
            "Updated project fields",
            &serde_json::json!({ "autonomy_level": autonomy_level }),
        );
        self.get_project(project_id)
    }

    pub fn list_projects(&self, status_filter: Option<&str>) -> Result<Vec<ProjectRecord>, MemoryError> {
        let conn = self.lock_conn();
        let mut out = Vec::new();
        if let Some(st) = status_filter.filter(|s| !s.trim().is_empty()) {
            let mut stmt = conn.prepare_cached(
                "SELECT project_id, name, description, workspace_path, status, priority, summary, tags_json, created_at, updated_at, objective, deadline, autonomy_level, approval_policy, profile_id
                 FROM projects WHERE status = ?1 ORDER BY priority ASC, updated_at DESC",
            )?;
            let rows = stmt.query_map(params![st], map_project_row)?;
            for r in rows {
                out.push(r?);
            }
        } else {
            let mut stmt = conn.prepare_cached(
                "SELECT project_id, name, description, workspace_path, status, priority, summary, tags_json, created_at, updated_at, objective, deadline, autonomy_level, approval_policy, profile_id
                 FROM projects ORDER BY priority ASC, updated_at DESC",
            )?;
            let rows = stmt.query_map([], map_project_row)?;
            for r in rows {
                out.push(r?);
            }
        }
        Ok(out)
    }

    pub fn update_project_status(
        &self,
        project_id: &str,
        status: &str,
        summary: Option<&str>,
    ) -> Result<bool, MemoryError> {
        let now = Utc::now().to_rfc3339();
        let n = {
            let conn = self.lock_conn();
            conn.execute(
                "UPDATE projects
                 SET status = ?1,
                     summary = COALESCE(?2, summary),
                     updated_at = ?3
                 WHERE project_id = ?4",
                params![status.trim(), summary.map(str::trim), now, project_id],
            )?
        };
        if n > 0 {
            let _ = self.record_project_event(
                project_id,
                None,
                "project_status_changed",
                "user",
                &format!("Project status changed to '{}'", status.trim()),
                &serde_json::json!({ "status": status.trim() }),
            );
        }
        Ok(n > 0)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_project_task(
        &self,
        task_id: Option<&str>,
        project_id: &str,
        goal_id: Option<&str>,
        milestone_id: Option<&str>,
        title: &str,
        objective: &str,
        execution_plan_json: &serde_json::Value,
        status: V8TaskStatus,
        priority: i64,
        complexity: &str,
        depends_on: &[String],
        tool_name: Option<&str>,
        tool_args: &serde_json::Value,
        requires_approval: bool,
        idempotent: bool,
        verification_criteria: &str,
        workflow_id: Option<&str>,
    ) -> Result<ProjectTaskRecord, MemoryError> {
        let tid = task_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("tsk_{}", Uuid::new_v4().simple()));
        let now = Utc::now().to_rfc3339();
        let plan_str = serde_json::to_string(execution_plan_json).unwrap_or_else(|_| "{}".to_string());
        let deps_str = serde_json::to_string(depends_on).unwrap_or_else(|_| "[]".to_string());
        let args_str = serde_json::to_string(tool_args).unwrap_or_else(|_| "{}".to_string());
        {
            let conn = self.lock_conn();
            conn.execute(
                "INSERT INTO project_tasks (
                    task_id, project_id, goal_id, milestone_id, title, objective, execution_plan_json,
                    status, priority, complexity, depends_on_json, tool_name, tool_args_json,
                    requires_approval, idempotent, verification_criteria, verification_json,
                    execution_history_json, workflow_id, result_summary, recovery_state, attempt_count,
                    created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, NULL, '[]', ?17, '', NULL, 0, ?18, ?18)
                ON CONFLICT(task_id) DO UPDATE SET
                    title = excluded.title,
                    objective = excluded.objective,
                    execution_plan_json = excluded.execution_plan_json,
                    status = excluded.status,
                    priority = excluded.priority,
                    complexity = excluded.complexity,
                    depends_on_json = excluded.depends_on_json,
                    tool_name = excluded.tool_name,
                    tool_args_json = excluded.tool_args_json,
                    requires_approval = excluded.requires_approval,
                    idempotent = excluded.idempotent,
                    verification_criteria = excluded.verification_criteria,
                    workflow_id = COALESCE(excluded.workflow_id, project_tasks.workflow_id),
                    updated_at = excluded.updated_at",
                params![
                    tid,
                    project_id,
                    goal_id.filter(|s| !s.trim().is_empty()),
                    milestone_id.filter(|s| !s.trim().is_empty()),
                    title.trim(),
                    objective.trim(),
                    plan_str,
                    status.as_str(),
                    priority.clamp(1, 5),
                    complexity.trim(),
                    deps_str,
                    tool_name.map(str::trim).filter(|s| !s.is_empty()),
                    args_str,
                    i64::from(requires_approval),
                    i64::from(idempotent),
                    verification_criteria.trim(),
                    workflow_id.filter(|s| !s.trim().is_empty()),
                    now,
                ],
            )?;
        }
        Ok(ProjectTaskRecord {
            task_id: tid,
            project_id: project_id.to_string(),
            goal_id: goal_id.filter(|s| !s.trim().is_empty()).map(str::to_string),
            milestone_id: milestone_id.filter(|s| !s.trim().is_empty()).map(str::to_string),
            title: title.trim().to_string(),
            objective: objective.trim().to_string(),
            execution_plan_json: execution_plan_json.clone(),
            status,
            priority: priority.clamp(1, 5),
            complexity: complexity.trim().to_string(),
            depends_on: depends_on.to_vec(),
            tool_name: tool_name.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
            tool_args: tool_args.clone(),
            requires_approval,
            idempotent,
            verification_criteria: verification_criteria.trim().to_string(),
            verification: None,
            execution_history: Vec::new(),
            workflow_id: workflow_id.filter(|s| !s.trim().is_empty()).map(str::to_string),
            result_summary: String::new(),
            recovery_state: None,
            attempt_count: 0,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Updates task execution state, appending an entry to `execution_history_json` and recording
    /// a project progress event. Never marks a task `Completed` without passing verification metadata.
    #[allow(clippy::too_many_arguments)]
    pub fn update_project_task_state(
        &self,
        task_id: &str,
        status: V8TaskStatus,
        result_summary: Option<&str>,
        verification: Option<&serde_json::Value>,
        recovery_state: Option<&str>,
        workflow_id: Option<&str>,
        actor: &str,
        increment_attempt: bool,
    ) -> Result<bool, MemoryError> {
        let now = Utc::now().to_rfc3339();
        let row_opt: Option<(String, String, i64)> = {
            let conn = self.lock_conn();
            let found = conn
                .query_row(
                    "SELECT project_id, execution_history_json, attempt_count FROM project_tasks WHERE task_id = ?1",
                    params![task_id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)),
                )
                .optional()?;
            if let Some((ref pid, ref hist_raw, attempts)) = found {
                let mut hist: Vec<serde_json::Value> =
                    serde_json::from_str(hist_raw).unwrap_or_default();
                let next_attempts = if increment_attempt { attempts + 1 } else { attempts };
                hist.push(serde_json::json!({
                    "ts": now,
                    "status": status.as_str(),
                    "actor": actor,
                    "attempt": next_attempts,
                    "summary": result_summary.unwrap_or(""),
                }));
                let hist_str = serde_json::to_string(&hist).unwrap_or_else(|_| "[]".to_string());
                let ver_str = verification.and_then(|v| serde_json::to_string(v).ok());
                conn.execute(
                    "UPDATE project_tasks
                     SET status = ?1,
                         result_summary = COALESCE(?2, result_summary),
                         verification_json = COALESCE(?3, verification_json),
                         recovery_state = ?4,
                         workflow_id = COALESCE(?5, workflow_id),
                         execution_history_json = ?6,
                         attempt_count = ?7,
                         updated_at = ?8
                     WHERE task_id = ?9",
                    params![
                        status.as_str(),
                        result_summary,
                        ver_str,
                        recovery_state,
                        workflow_id,
                        hist_str,
                        next_attempts,
                        now,
                        task_id,
                    ],
                )?;
                Some((pid.clone(), hist_str, next_attempts))
            } else {
                None
            }
        };
        if let Some((pid, _, _)) = row_opt {
            let _ = self.record_project_event(
                &pid,
                Some(task_id),
                &format!("task_{}", status.as_str()),
                actor,
                result_summary.unwrap_or(status.as_str()),
                &serde_json::json!({ "status": status.as_str(), "workflow_id": workflow_id }),
            );
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn list_project_tasks(&self, project_id: &str) -> Result<Vec<ProjectTaskRecord>, MemoryError> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare_cached(
            "SELECT task_id, project_id, goal_id, milestone_id, title, objective, execution_plan_json,
                    status, priority, complexity, depends_on_json, tool_name, tool_args_json,
                    requires_approval, idempotent, verification_criteria, verification_json,
                    execution_history_json, workflow_id, result_summary, recovery_state, attempt_count,
                    created_at, updated_at
             FROM project_tasks WHERE project_id = ?1 ORDER BY priority ASC, created_at ASC",
        )?;
        let rows = stmt.query_map(params![project_id], map_project_task_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn get_project_task(&self, task_id: &str) -> Result<Option<ProjectTaskRecord>, MemoryError> {
        let conn = self.lock_conn();
        let rec = conn
            .query_row(
                "SELECT task_id, project_id, goal_id, milestone_id, title, objective, execution_plan_json,
                        status, priority, complexity, depends_on_json, tool_name, tool_args_json,
                        requires_approval, idempotent, verification_criteria, verification_json,
                        execution_history_json, workflow_id, result_summary, recovery_state, attempt_count,
                        created_at, updated_at
                 FROM project_tasks WHERE task_id = ?1",
                params![task_id],
                map_project_task_row,
            )
            .optional()?;
        Ok(rec)
    }

    /// Corrects an existing scoped memory row while enforcing raw-media/secret rejection and project scoping.
    pub fn update_scoped_memory(
        &self,
        id: i64,
        project_id: &str,
        fact: &str,
        scope: Option<MemoryScope>,
        pinned: Option<bool>,
    ) -> Result<bool, MemoryError> {
        let trimmed = validate_scoped_memory_text(fact, true)?;
        let scope_str = scope.map(MemoryScope::as_str);
        let pinned_i64 = pinned.map(i64::from);
        let conn = self.lock_conn();
        let n = conn.execute(
            "UPDATE facts
             SET fact = ?1,
                 memory_scope = COALESCE(?2, memory_scope),
                 pinned = COALESCE(?3, pinned)
             WHERE id = ?4 AND project_id = ?5",
            params![trimmed, scope_str, pinned_i64, id, project_id],
        )?;
        Ok(n > 0)
    }

    /// Deletes a scoped memory row strictly bound to `project_id`.
    pub fn delete_scoped_memory(&self, id: i64, project_id: &str) -> Result<bool, MemoryError> {
        let conn = self.lock_conn();
        let n = conn.execute(
            "DELETE FROM facts WHERE id = ?1 AND project_id = ?2",
            params![id, project_id],
        )?;
        Ok(n > 0)
    }

    /// Produces a bounded, factual context summary explicitly distinguishing Confirmed facts,
    /// Pending decisions, Assumptions, and Unknown information without promoting assumptions to facts.
    pub fn summarize_project_context(
        &self,
        project_id: &str,
        max_chars: usize,
    ) -> Result<String, MemoryError> {
        let Some(detail) = self.get_project_detail(project_id)? else {
            return Ok(String::new());
        };
        let mut lines = vec![format!(
            "Project: {} [status={}, autonomy=L{}, tasks={}/{}]",
            detail.project.name,
            detail.project.status,
            detail.project.autonomy_level,
            detail.completed_tasks,
            detail.total_tasks
        )];
        if !detail.project.objective.trim().is_empty() {
            lines.push(format!("Objective: {}", detail.project.objective.trim()));
        }
        if let Some(ref ws) = detail.project.workspace_path {
            lines.push(format!("Workspace: {ws}"));
        }

        // 1. Confirmed facts (explicitly confirmed or pinned durable project knowledge)
        let confirmed: Vec<_> = detail
            .memories
            .iter()
            .filter(|m| m.confirmation_status == "confirmed" && m.memory_scope != "working_context")
            .take(10)
            .collect();
        lines.push("Confirmed facts:".to_string());
        if confirmed.is_empty() {
            lines.push("- (none recorded)".to_string());
        } else {
            for m in confirmed {
                lines.push(format!("- [{}] {}", m.memory_scope, m.fact));
            }
        }

        // 2. Pending decisions (decisions awaiting approval or non-active + waiting tasks)
        let pending_decisions: Vec<_> = detail
            .decisions
            .iter()
            .filter(|d| !d.status.eq_ignore_ascii_case("active"))
            .take(5)
            .collect();
        let waiting_tasks: Vec<_> = detail
            .tasks
            .iter()
            .filter(|t| t.status == V8TaskStatus::WaitingForApproval)
            .take(5)
            .collect();
        lines.push("Pending decisions:".to_string());
        if pending_decisions.is_empty() && waiting_tasks.is_empty() {
            lines.push("- (none)".to_string());
        } else {
            for d in pending_decisions {
                lines.push(format!("- {} ({})", d.title, d.status));
            }
            for t in waiting_tasks {
                lines.push(format!("- Approval required: {}", t.title));
            }
        }

        // 3. Active recorded decisions
        if !detail.decisions.is_empty() {
            lines.push("Key decisions:".to_string());
            for d in detail.decisions.iter().filter(|d| d.status.eq_ignore_ascii_case("active")).take(5) {
                lines.push(format!("- {} ({})", d.title, d.decided_by));
            }
        }

        // 4. Assumptions (unconfirmed or working_context notes — never promoted silently to facts)
        let assumptions: Vec<_> = detail
            .memories
            .iter()
            .filter(|m| m.confirmation_status != "confirmed" || m.memory_scope == "working_context")
            .take(8)
            .collect();
        lines.push("Assumptions:".to_string());
        if assumptions.is_empty() {
            lines.push("- (none)".to_string());
        } else {
            for a in assumptions {
                lines.push(format!("- [{}] {}", a.memory_scope, a.fact));
            }
        }

        // 5. Unknown information (missing objective, workspace, deadline, or blocked tasks)
        let mut unknowns = Vec::new();
        if detail.project.objective.trim().is_empty() {
            unknowns.push("Project objective not specified.".to_string());
        }
        if detail.project.workspace_path.is_none() {
            unknowns.push("Workspace directory path not specified.".to_string());
        }
        if detail.project.deadline.is_none() {
            unknowns.push("Deadline not specified.".to_string());
        }
        for t in detail.tasks.iter().filter(|t| t.status == V8TaskStatus::Blocked).take(3) {
            unknowns.push(format!("Blocked task '{}': {}", t.title, t.recovery_state.as_deref().unwrap_or("unresolved blocker")));
        }
        lines.push("Unknown information:".to_string());
        if unknowns.is_empty() {
            lines.push("- (none)".to_string());
        } else {
            for u in unknowns {
                lines.push(format!("- {u}"));
            }
        }

        if !detail.goals.is_empty() {
            lines.push("Goals:".to_string());
            for g in detail.goals.iter().take(5) {
                lines.push(format!("- {} ({:.0}%)", g.title, g.progress_percent));
            }
        }
        let joined = lines.join("\n");
        let cap = max_chars.max(256);
        if joined.chars().count() > cap {
            Ok(joined.chars().take(cap).collect::<String>())
        } else {
            Ok(joined)
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn attach_project_artifact(
        &self,
        project_id: &str,
        task_id: Option<&str>,
        path: &str,
        kind: &str,
        byte_size: i64,
        sha256: Option<&str>,
        structurally_valid: bool,
        verification_detail: &str,
    ) -> Result<ProjectArtifactRecord, MemoryError> {
        let artifact_id = format!("art_{}", Uuid::new_v4().simple());
        let now = Utc::now().to_rfc3339();
        {
            let conn = self.lock_conn();
            conn.execute(
                "INSERT INTO project_artifacts (artifact_id, project_id, task_id, path, kind, byte_size, sha256, structurally_valid, verification_detail, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    artifact_id,
                    project_id,
                    task_id.filter(|s| !s.trim().is_empty()),
                    path.trim(),
                    kind.trim(),
                    byte_size.max(0),
                    sha256.filter(|s| !s.trim().is_empty()),
                    i64::from(structurally_valid),
                    verification_detail.trim(),
                    now,
                ],
            )?;
        }
        let _ = self.record_project_event(
            project_id,
            task_id,
            "artifact_attached",
            "system",
            &format!("Artifact '{}' (valid={structurally_valid})", path.trim()),
            &serde_json::json!({ "artifact_id": artifact_id, "byte_size": byte_size, "valid": structurally_valid }),
        );
        Ok(ProjectArtifactRecord {
            artifact_id,
            project_id: project_id.to_string(),
            task_id: task_id.filter(|s| !s.trim().is_empty()).map(str::to_string),
            path: path.trim().to_string(),
            kind: kind.trim().to_string(),
            byte_size: byte_size.max(0),
            sha256: sha256.filter(|s| !s.trim().is_empty()).map(str::to_string),
            structurally_valid,
            verification_detail: verification_detail.trim().to_string(),
            created_at: now,
        })
    }

    pub fn add_project_decision(
        &self,
        project_id: &str,
        title: &str,
        rationale: &str,
        decided_by: &str,
    ) -> Result<ProjectDecisionRecord, MemoryError> {
        let decision_id = format!("dec_{}", Uuid::new_v4().simple());
        let now = Utc::now().to_rfc3339();
        let actor = if decided_by.trim().is_empty() { "user" } else { decided_by.trim() };
        {
            let conn = self.lock_conn();
            conn.execute(
                "INSERT INTO project_decisions (decision_id, project_id, title, rationale, decided_by, status, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'active', ?6)",
                params![decision_id, project_id, title.trim(), rationale.trim(), actor, now],
            )?;
        }
        let _ = self.record_project_event(
            project_id,
            None,
            "decision_recorded",
            actor,
            title.trim(),
            &serde_json::json!({ "decision_id": decision_id }),
        );
        Ok(ProjectDecisionRecord {
            decision_id,
            project_id: project_id.to_string(),
            title: title.trim().to_string(),
            rationale: rationale.trim().to_string(),
            decided_by: actor.to_string(),
            status: "active".to_string(),
            created_at: now,
        })
    }

    pub fn record_project_event(
        &self,
        project_id: &str,
        task_id: Option<&str>,
        event_type: &str,
        actor: &str,
        summary: &str,
        metadata: &serde_json::Value,
    ) -> Result<ProjectProgressEventRecord, MemoryError> {
        let event_id = format!("pev_{}", Uuid::new_v4().simple());
        let now = Utc::now().to_rfc3339();
        let meta_str = serde_json::to_string(metadata).unwrap_or_else(|_| "{}".to_string());
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO project_progress_events (event_id, project_id, task_id, event_type, actor, summary, metadata_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                event_id,
                project_id,
                task_id.filter(|s| !s.trim().is_empty()),
                event_type.trim(),
                actor.trim(),
                summary.trim(),
                meta_str,
                now,
            ],
        )?;
        Ok(ProjectProgressEventRecord {
            event_id,
            project_id: project_id.to_string(),
            task_id: task_id.filter(|s| !s.trim().is_empty()).map(str::to_string),
            event_type: event_type.trim().to_string(),
            actor: actor.trim().to_string(),
            summary: summary.trim().to_string(),
            metadata: metadata.clone(),
            created_at: now,
        })
    }

    /// Stores a scoped project/user memory while rejecting raw media or credential-like payloads.
    #[allow(clippy::too_many_arguments)]
    pub fn store_scoped_memory(
        &self,
        fact: &str,
        category: &str,
        scope: MemoryScope,
        project_id: Option<&str>,
        goal_id: Option<&str>,
        expires_at: Option<&str>,
        pinned: bool,
    ) -> Result<(), MemoryError> {
        let trimmed = validate_scoped_memory_text(fact, false)?;
        let now = Utc::now().to_rfc3339();
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO facts (fact, category, confidence, created_at, pinned, excluded, decay_score, expires_at, origin, confirmation_status, sensitivity, project_id, goal_id, memory_scope)
             VALUES (?1, ?2, 1.0, ?3, ?4, 0, 1.0, ?5, 'user_stated', 'confirmed', 'standard', ?6, ?7, ?8)
             ON CONFLICT(fact) DO UPDATE SET
                 category = excluded.category,
                 project_id = COALESCE(excluded.project_id, facts.project_id),
                 goal_id = COALESCE(excluded.goal_id, facts.goal_id),
                 memory_scope = excluded.memory_scope,
                 expires_at = COALESCE(excluded.expires_at, facts.expires_at),
                 pinned = CASE WHEN excluded.pinned = 1 THEN 1 ELSE facts.pinned END",
            params![
                trimmed,
                category.trim(),
                now,
                i64::from(pinned),
                expires_at.map(str::trim).filter(|s| !s.is_empty()),
                project_id.map(str::trim).filter(|s| !s.is_empty()),
                goal_id.map(str::trim).filter(|s| !s.is_empty()),
                scope.as_str(),
            ],
        )?;
        Ok(())
    }

    /// Retrieves active memories strictly scoped to one project (and optional `MemoryScope`).
    pub fn list_project_memories(
        &self,
        project_id: &str,
        scope_filter: Option<MemoryScope>,
        limit: usize,
    ) -> Result<Vec<ScopedMemoryRecord>, MemoryError> {
        let now = Utc::now().to_rfc3339();
        let conn = self.lock_conn();
        let scope_str = scope_filter.map(MemoryScope::as_str);
        let mut stmt = conn.prepare_cached(
            "SELECT id, fact, category, memory_scope, project_id, goal_id, confidence, pinned, expires_at, confirmation_status, created_at
             FROM facts
             WHERE project_id = ?1
               AND excluded = 0
               AND confirmation_status != 'rejected'
               AND (?2 IS NULL OR memory_scope = ?2)
               AND (expires_at IS NULL OR expires_at > ?3)
             ORDER BY pinned DESC, id DESC
             LIMIT ?4",
        )?;
        let rows = stmt.query_map(
            params![project_id, scope_str, now, (limit.max(1) as i64).min(500)],
            |r| {
                Ok(ScopedMemoryRecord {
                    id: r.get(0)?,
                    fact: r.get(1)?,
                    category: r.get::<_, Option<String>>(2)?.unwrap_or_else(|| "general".to_string()),
                    memory_scope: r.get::<_, Option<String>>(3)?.unwrap_or_else(|| "explicit_saved".to_string()),
                    project_id: r.get(4)?,
                    goal_id: r.get(5)?,
                    confidence: r.get::<_, Option<f64>>(6)?.unwrap_or(1.0),
                    pinned: r.get::<_, i64>(7).unwrap_or(0) != 0,
                    expires_at: r.get(8)?,
                    confirmation_status: r.get::<_, Option<String>>(9)?.unwrap_or_else(|| "confirmed".to_string()),
                    created_at: r.get(10)?,
                })
            },
        )?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    /// Returns a complete hydrated snapshot of one project workspace (real DB counts only).
    pub fn get_project_detail(&self, project_id: &str) -> Result<Option<ProjectDetailRecord>, MemoryError> {
        let Some(project) = self.get_project(project_id)? else {
            return Ok(None);
        };
        let goals = self.list_goals(Some(project_id), None)?;
        let tasks = self.list_project_tasks(project_id)?;
        let memories = self.list_project_memories(project_id, None, 100)?;
        let (artifacts, decisions, progress_history) = {
            let conn = self.lock_conn();
            let mut art_stmt = conn.prepare_cached(
                "SELECT artifact_id, project_id, task_id, path, kind, byte_size, sha256, structurally_valid, verification_detail, created_at
                 FROM project_artifacts WHERE project_id = ?1 ORDER BY created_at DESC",
            )?;
            let art_rows = art_stmt.query_map(params![project_id], |r| {
                Ok(ProjectArtifactRecord {
                    artifact_id: r.get(0)?,
                    project_id: r.get(1)?,
                    task_id: r.get(2)?,
                    path: r.get(3)?,
                    kind: r.get(4)?,
                    byte_size: r.get(5)?,
                    sha256: r.get(6)?,
                    structurally_valid: r.get::<_, i64>(7).unwrap_or(0) != 0,
                    verification_detail: r.get(8)?,
                    created_at: r.get(9)?,
                })
            })?;
            let mut arts = Vec::new();
            for r in art_rows {
                arts.push(r?);
            }

            let mut dec_stmt = conn.prepare_cached(
                "SELECT decision_id, project_id, title, rationale, decided_by, status, created_at
                 FROM project_decisions WHERE project_id = ?1 ORDER BY created_at DESC",
            )?;
            let dec_rows = dec_stmt.query_map(params![project_id], |r| {
                Ok(ProjectDecisionRecord {
                    decision_id: r.get(0)?,
                    project_id: r.get(1)?,
                    title: r.get(2)?,
                    rationale: r.get(3)?,
                    decided_by: r.get(4)?,
                    status: r.get(5)?,
                    created_at: r.get(6)?,
                })
            })?;
            let mut decs = Vec::new();
            for r in dec_rows {
                decs.push(r?);
            }

            let mut ev_stmt = conn.prepare_cached(
                "SELECT event_id, project_id, task_id, event_type, actor, summary, metadata_json, created_at
                 FROM project_progress_events WHERE project_id = ?1 ORDER BY created_at DESC LIMIT 100",
            )?;
            let ev_rows = ev_stmt.query_map(params![project_id], |r| {
                let raw: String = r.get::<_, Option<String>>(6)?.unwrap_or_else(|| "{}".to_string());
                Ok(ProjectProgressEventRecord {
                    event_id: r.get(0)?,
                    project_id: r.get(1)?,
                    task_id: r.get(2)?,
                    event_type: r.get(3)?,
                    actor: r.get(4)?,
                    summary: r.get(5)?,
                    metadata: serde_json::from_str(&raw).unwrap_or_else(|_| serde_json::json!({})),
                    created_at: r.get(7)?,
                })
            })?;
            let mut evs = Vec::new();
            for r in ev_rows {
                evs.push(r?);
            }
            (arts, decs, evs)
        };
        let total_tasks = tasks.len();
        let completed_tasks = tasks
            .iter()
            .filter(|t| t.status == V8TaskStatus::Completed)
            .count();
        let task_progress_percent = if total_tasks > 0 {
            ((completed_tasks as f64 / total_tasks as f64) * 1000.0).round() / 10.0
        } else {
            0.0
        };
        Ok(Some(ProjectDetailRecord {
            project,
            goals,
            tasks,
            artifacts,
            decisions,
            progress_history,
            memories,
            completed_tasks,
            total_tasks,
            task_progress_percent,
        }))
    }

    /// Looks up a persisted idempotency record by its deterministic SHA-256 key.
    pub fn get_idempotency_record(
        &self,
        key: &str,
    ) -> Result<Option<IdempotencyRecord>, MemoryError> {
        let conn = self.lock_conn();
        let rec = conn
            .query_row(
                "SELECT idempotency_key, project_id, task_id, tool_name, status, result_summary, artifact_path, created_at, updated_at
                 FROM idempotency_ledger WHERE idempotency_key = ?1",
                params![key],
                |r| {
                    Ok(IdempotencyRecord {
                        idempotency_key: r.get(0)?,
                        project_id: r.get(1)?,
                        task_id: r.get(2)?,
                        tool_name: r.get(3)?,
                        status: r.get(4)?,
                        result_summary: r.get(5)?,
                        artifact_path: r.get(6)?,
                        created_at: r.get(7)?,
                        updated_at: r.get(8)?,
                    })
                },
            )
            .optional()?;
        Ok(rec)
    }

    /// Inserts or updates a durable idempotency ledger entry (`in_flight`, `completed`, `failed`, or `reconciled`).
    #[allow(clippy::too_many_arguments)]
    pub fn upsert_idempotency_record(
        &self,
        key: &str,
        project_id: &str,
        task_id: &str,
        tool_name: &str,
        status: &str,
        result_summary: &str,
        artifact_path: Option<&str>,
    ) -> Result<(), MemoryError> {
        let now = Utc::now().to_rfc3339();
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO idempotency_ledger (idempotency_key, project_id, task_id, tool_name, status, result_summary, artifact_path, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)
             ON CONFLICT(idempotency_key) DO UPDATE SET
                 status = excluded.status,
                 result_summary = excluded.result_summary,
                 artifact_path = COALESCE(excluded.artifact_path, idempotency_ledger.artifact_path),
                 updated_at = excluded.updated_at",
            params![
                key,
                project_id,
                task_id,
                tool_name,
                status,
                result_summary,
                artifact_path.filter(|s| !s.trim().is_empty()),
                now,
            ],
        )?;
        Ok(())
    }

    /// Lists unfinished project tasks across active projects for read-only proactive reminders.
    pub fn list_unfinished_tasks(&self, limit: usize) -> Result<Vec<ProjectTaskRecord>, MemoryError> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare_cached(
            "SELECT t.task_id, t.project_id, t.goal_id, t.milestone_id, t.title, t.objective, t.execution_plan_json,
                    t.status, t.priority, t.complexity, t.depends_on_json, t.tool_name, t.tool_args_json,
                    t.requires_approval, t.idempotent, t.verification_criteria, t.verification_json,
                    t.execution_history_json, t.workflow_id, t.result_summary, t.recovery_state, t.attempt_count,
                    t.created_at, t.updated_at
             FROM project_tasks t
             JOIN projects p ON p.project_id = t.project_id
             WHERE LOWER(p.status) = 'active'
               AND t.status NOT IN ('completed', 'cancelled')
             ORDER BY t.priority ASC, t.updated_at ASC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![(limit.max(1) as i64).min(200)], map_project_task_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn delete_project(&self, project_id: &str) -> Result<bool, MemoryError> {
        let conn = self.lock_conn();
        let n = conn.execute(
            "DELETE FROM projects WHERE project_id = ?1",
            params![project_id],
        )?;
        Ok(n > 0)
    }

    pub fn create_goal(
        &self,
        title: &str,
        description: &str,
        project_id: Option<&str>,
        priority: i64,
        target_date: Option<&str>,
        next_action: Option<&str>,
    ) -> Result<GoalRecord, MemoryError> {
        let goal_id = format!("goal_{}", Uuid::new_v4().simple());
        let now = Utc::now().to_rfc3339();
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO goals (goal_id, project_id, title, description, status, priority, target_date, progress_percent, blocker_reason, next_action, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'active', ?5, ?6, 0.0, NULL, ?7, ?8, ?8)",
            params![
                goal_id,
                project_id.filter(|s| !s.trim().is_empty()),
                title.trim(),
                description.trim(),
                priority.clamp(1, 5),
                target_date.filter(|s| !s.trim().is_empty()),
                next_action.unwrap_or("").trim(),
                now
            ],
        )?;
        Ok(GoalRecord {
            goal_id,
            project_id: project_id.filter(|s| !s.trim().is_empty()).map(str::to_string),
            title: title.trim().to_string(),
            description: description.trim().to_string(),
            status: "active".to_string(),
            priority: priority.clamp(1, 5),
            target_date: target_date.filter(|s| !s.trim().is_empty()).map(str::to_string),
            progress_percent: 0.0,
            blocker_reason: None,
            next_action: next_action.unwrap_or("").trim().to_string(),
            created_at: now.clone(),
            updated_at: now,
            milestones: Vec::new(),
        })
    }

    pub fn add_milestone(
        &self,
        goal_id: &str,
        title: &str,
        due_at: Option<&str>,
    ) -> Result<MilestoneRecord, MemoryError> {
        let milestone_id = format!("ms_{}", Uuid::new_v4().simple());
        let now = Utc::now().to_rfc3339();
        {
            let conn = self.lock_conn();
            conn.execute(
                "INSERT INTO milestones (milestone_id, goal_id, title, status, due_at, completed_at, created_at)
                 VALUES (?1, ?2, ?3, 'pending', ?4, NULL, ?5)",
                params![
                    milestone_id,
                    goal_id,
                    title.trim(),
                    due_at.filter(|s| !s.trim().is_empty()),
                    now
                ],
            )?;
        }
        let _ = self.recompute_goal_progress(goal_id)?;
        Ok(MilestoneRecord {
            milestone_id,
            goal_id: goal_id.to_string(),
            title: title.trim().to_string(),
            status: "pending".to_string(),
            due_at: due_at.filter(|s| !s.trim().is_empty()).map(str::to_string),
            completed_at: None,
            created_at: now,
        })
    }

    pub fn complete_milestone(&self, milestone_id: &str) -> Result<Option<GoalRecord>, MemoryError> {
        let now = Utc::now().to_rfc3339();
        let goal_id: Option<String> = {
            let conn = self.lock_conn();
            let gid: Option<String> = conn
                .query_row(
                    "SELECT goal_id FROM milestones WHERE milestone_id = ?1",
                    params![milestone_id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(ref g) = gid {
                conn.execute(
                    "UPDATE milestones SET status = 'completed', completed_at = ?1 WHERE milestone_id = ?2",
                    params![now, milestone_id],
                )?;
                let _ = g;
            }
            gid
        };
        if let Some(gid) = goal_id {
            let _ = self.recompute_goal_progress(&gid)?;
            return self.get_goal(&gid);
        }
        Ok(None)
    }

    pub fn recompute_goal_progress(&self, goal_id: &str) -> Result<f64, MemoryError> {
        let conn = self.lock_conn();
        let (total, done): (i64, i64) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(CASE WHEN status = 'completed' THEN 1 ELSE 0 END), 0)
             FROM milestones WHERE goal_id = ?1",
            params![goal_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let pct = if total > 0 {
            ((done as f64 / total as f64) * 100.0 * 10.0).round() / 10.0
        } else {
            0.0
        };
        let next_status = if total > 0 && done == total {
            Some("completed")
        } else {
            None
        };
        let now = Utc::now().to_rfc3339();
        if let Some(st) = next_status {
            conn.execute(
                "UPDATE goals SET progress_percent = ?1, status = ?2, updated_at = ?3 WHERE goal_id = ?4",
                params![pct, st, now, goal_id],
            )?;
        } else {
            conn.execute(
                "UPDATE goals SET progress_percent = ?1, updated_at = ?2 WHERE goal_id = ?3",
                params![pct, now, goal_id],
            )?;
        }
        Ok(pct)
    }

    pub fn update_goal_status(
        &self,
        goal_id: &str,
        status: &str,
        blocker_reason: Option<&str>,
        next_action: Option<&str>,
    ) -> Result<bool, MemoryError> {
        let now = Utc::now().to_rfc3339();
        let conn = self.lock_conn();
        let pct_override: Option<f64> = if status.eq_ignore_ascii_case("completed") {
            Some(100.0)
        } else {
            None
        };
        let n = conn.execute(
            "UPDATE goals
             SET status = ?1,
                 blocker_reason = ?2,
                 next_action = COALESCE(?3, next_action),
                 progress_percent = COALESCE(?4, progress_percent),
                 updated_at = ?5
             WHERE goal_id = ?6",
            params![
                status.trim(),
                blocker_reason.map(str::trim).filter(|s| !s.is_empty()),
                next_action.map(str::trim),
                pct_override,
                now,
                goal_id
            ],
        )?;
        Ok(n > 0)
    }

    pub fn get_goal(&self, goal_id: &str) -> Result<Option<GoalRecord>, MemoryError> {
        let conn = self.lock_conn();
        let goal_opt = conn
            .query_row(
                "SELECT goal_id, project_id, title, description, status, priority, target_date, progress_percent, blocker_reason, next_action, created_at, updated_at
                 FROM goals WHERE goal_id = ?1",
                params![goal_id],
                map_goal_row,
            )
            .optional()?;
        if let Some(mut g) = goal_opt {
            g.milestones = list_milestones_conn(&conn, &g.goal_id)?;
            Ok(Some(g))
        } else {
            Ok(None)
        }
    }

    pub fn list_goals(&self, project_id: Option<&str>, status_filter: Option<&str>) -> Result<Vec<GoalRecord>, MemoryError> {
        let conn = self.lock_conn();
        let mut ms_stmt = conn.prepare(
            "SELECT milestone_id, goal_id, title, status, due_at, completed_at, created_at
             FROM milestones ORDER BY created_at ASC",
        )?;
        let ms_rows = ms_stmt.query_map([], map_milestone_row)?;
        let mut ms_by_goal: std::collections::HashMap<String, Vec<MilestoneRecord>> =
            std::collections::HashMap::new();
        for mr in ms_rows {
            let m = mr?;
            ms_by_goal.entry(m.goal_id.clone()).or_default().push(m);
        }

        let mut goals = Vec::new();
        let mut stmt = conn.prepare(
            "SELECT goal_id, project_id, title, description, status, priority, target_date, progress_percent, blocker_reason, next_action, created_at, updated_at
             FROM goals
             WHERE (?1 IS NULL OR project_id = ?1)
               AND (?2 IS NULL OR LOWER(status) = LOWER(?2))
             ORDER BY priority ASC, updated_at DESC",
        )?;
        let pid_opt = project_id.map(str::trim).filter(|s| !s.is_empty());
        let st_opt = status_filter.map(str::trim).filter(|s| !s.is_empty());
        let rows = stmt.query_map(params![pid_opt, st_opt], map_goal_row)?;
        for r in rows {
            let mut g = r?;
            g.milestones = ms_by_goal.remove(&g.goal_id).unwrap_or_default();
            goals.push(g);
        }
        Ok(goals)
    }

    /// Detect overdue goals (`target_date < now_rfc3339` and status != 'completed') and overdue milestones.
    pub fn list_overdue_items(&self, now_rfc3339: &str) -> Result<OverdueReport, MemoryError> {
        let now_utc = parse_timestamp_utc(now_rfc3339).unwrap_or_else(chrono::Utc::now);
        let all = self.list_goals(None, None)?;
        let mut report = OverdueReport::default();
        for g in all {
            if !g.status.eq_ignore_ascii_case("completed") && !g.status.eq_ignore_ascii_case("archived") {
                if let Some(ref td) = g.target_date {
                    if parse_timestamp_utc(td).is_some_and(|dt| dt < now_utc) {
                        report.overdue_goals.push(g.clone());
                    }
                }
                for ms in g.milestones {
                    if !ms.status.eq_ignore_ascii_case("completed") {
                        if let Some(ref d) = ms.due_at {
                            if parse_timestamp_utc(d).is_some_and(|dt| dt < now_utc) {
                                report.overdue_milestones.push(ms);
                            }
                        }
                    }
                }
            }
        }
        Ok(report)
    }

    /// Convert a persisted Goal + incomplete Milestones into a concrete `GoalExecutionBlueprint`.
    pub fn goal_to_execution_plan(
        &self,
        goal_id: &str,
    ) -> Result<Option<GoalExecutionBlueprint>, MemoryError> {
        let Some(goal) = self.get_goal(goal_id)? else {
            return Ok(None);
        };
        let mut steps = Vec::new();
        for ms in &goal.milestones {
            if !ms.status.eq_ignore_ascii_case("completed") {
                steps.push(GoalPlanStep {
                    step_index: steps.len() + 1,
                    title: ms.title.clone(),
                    milestone_id: Some(ms.milestone_id.clone()),
                    suggested_tool: "agent_task".to_string(),
                    expected_outcome: format!("Complete milestone '{}'", ms.title),
                });
            }
        }
        if steps.is_empty() {
            let next_title = if goal.next_action.trim().is_empty() {
                format!("Advance goal: {}", goal.title)
            } else {
                goal.next_action.clone()
            };
            steps.push(GoalPlanStep {
                step_index: 1,
                title: next_title,
                milestone_id: None,
                suggested_tool: "agent_task".to_string(),
                expected_outcome: format!("Verified progress toward '{}'", goal.title),
            });
        }
        Ok(Some(GoalExecutionBlueprint {
            workflow_objective: format!("Goal [{}]: {}", goal.title, goal.description),
            goal_id: goal.goal_id,
            goal_title: goal.title,
            progress_percent: goal.progress_percent,
            steps,
        }))
    }

    /// Summarize active goals and projects into compact context for `AgentContextBuilder`.
    pub fn active_goals_summary(&self, limit: usize) -> Result<String, MemoryError> {
        let goals = self.list_goals(None, Some("active"))?;
        if goals.is_empty() {
            return Ok(String::new());
        }
        let lines: Vec<String> = goals
            .into_iter()
            .take(limit.max(1))
            .map(|g| {
                let target = g.target_date.as_deref().unwrap_or("unscheduled");
                let blocker = g
                    .blocker_reason
                    .as_deref()
                    .map(|b| format!(" [blocker: {b}]"))
                    .unwrap_or_default();
                format!(
                    "- {} ({:.0}% complete, target: {}){}",
                    g.title, g.progress_percent, target, blocker
                )
            })
            .collect();
        Ok(lines.join("\n"))
    }
}

fn list_milestones_conn(
    conn: &rusqlite::Connection,
    goal_id: &str,
) -> Result<Vec<MilestoneRecord>, MemoryError> {
    let mut stmt = conn.prepare_cached(
        "SELECT milestone_id, goal_id, title, status, due_at, completed_at, created_at
         FROM milestones WHERE goal_id = ?1 ORDER BY created_at ASC",
    )?;
    let rows = stmt.query_map(params![goal_id], map_milestone_row)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

fn map_milestone_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MilestoneRecord> {
    Ok(MilestoneRecord {
        milestone_id: r.get(0)?,
        goal_id: r.get(1)?,
        title: r.get(2)?,
        status: r.get(3)?,
        due_at: r.get(4)?,
        completed_at: r.get(5)?,
        created_at: r.get(6)?,
    })
}

fn map_project_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectRecord> {
    let tags_raw: String = r
        .get::<_, Option<String>>(7)?
        .unwrap_or_else(|| "[]".to_string());
    Ok(ProjectRecord {
        project_id: r.get(0)?,
        name: r.get(1)?,
        description: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
        workspace_path: r.get(3)?,
        status: r.get(4)?,
        priority: r.get(5)?,
        summary: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
        tags: serde_json::from_str(&tags_raw).unwrap_or_default(),
        created_at: r.get(8)?,
        updated_at: r.get(9)?,
        objective: r.get::<_, Option<String>>(10)?.unwrap_or_default(),
        deadline: r.get(11)?,
        autonomy_level: r.get::<_, Option<i64>>(12)?.unwrap_or(1).clamp(0, 4) as u8,
        approval_policy: r
            .get::<_, Option<String>>(13)?
            .unwrap_or_else(default_approval_policy),
        profile_id: r.get(14)?,
    })
}

fn map_project_task_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectTaskRecord> {
    let plan_raw: String = r.get::<_, Option<String>>(6)?.unwrap_or_else(|| "{}".to_string());
    let status_raw: String = r.get(7)?;
    let deps_raw: String = r.get::<_, Option<String>>(10)?.unwrap_or_else(|| "[]".to_string());
    let args_raw: String = r.get::<_, Option<String>>(12)?.unwrap_or_else(|| "{}".to_string());
    let ver_raw: Option<String> = r.get(16)?;
    let hist_raw: String = r.get::<_, Option<String>>(17)?.unwrap_or_else(|| "[]".to_string());
    Ok(ProjectTaskRecord {
        task_id: r.get(0)?,
        project_id: r.get(1)?,
        goal_id: r.get(2)?,
        milestone_id: r.get(3)?,
        title: r.get(4)?,
        objective: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
        execution_plan_json: serde_json::from_str(&plan_raw).unwrap_or_else(|_| serde_json::json!({})),
        status: V8TaskStatus::parse_str(&status_raw),
        priority: r.get(8)?,
        complexity: r.get::<_, Option<String>>(9)?.unwrap_or_else(|| "medium".to_string()),
        depends_on: serde_json::from_str(&deps_raw).unwrap_or_default(),
        tool_name: r.get(11)?,
        tool_args: serde_json::from_str(&args_raw).unwrap_or_else(|_| serde_json::json!({})),
        requires_approval: r.get::<_, i64>(13).unwrap_or(0) != 0,
        idempotent: r.get::<_, i64>(14).unwrap_or(1) != 0,
        verification_criteria: r.get::<_, Option<String>>(15)?.unwrap_or_default(),
        verification: ver_raw.and_then(|s| serde_json::from_str(&s).ok()),
        execution_history: serde_json::from_str(&hist_raw).unwrap_or_default(),
        workflow_id: r.get(18)?,
        result_summary: r.get::<_, Option<String>>(19)?.unwrap_or_default(),
        recovery_state: r.get(20)?,
        attempt_count: r.get::<_, Option<i64>>(21)?.unwrap_or(0),
        created_at: r.get(22)?,
        updated_at: r.get(23)?,
    })
}

fn map_goal_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<GoalRecord> {
    Ok(GoalRecord {
        goal_id: r.get(0)?,
        project_id: r.get(1)?,
        title: r.get(2)?,
        description: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
        status: r.get(4)?,
        priority: r.get(5)?,
        target_date: r.get(6)?,
        progress_percent: r.get::<_, Option<f64>>(7)?.unwrap_or(0.0),
        blocker_reason: r.get(8)?,
        next_action: r.get::<_, Option<String>>(9)?.unwrap_or_default(),
        created_at: r.get(10)?,
        updated_at: r.get(11)?,
        milestones: Vec::new(),
    })
}

fn validate_scoped_memory_text(fact: &str, reject_empty: bool) -> Result<&str, MemoryError> {
    let trimmed = fact.trim();
    if reject_empty && trimmed.is_empty() {
        return Err(MemoryError::Validation(
            "Memory text cannot be empty.".to_string(),
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("data:image/")
        || lower.contains("data:audio/")
        || lower.contains("begin private key")
        || lower.contains("sk-proj-")
        || lower.contains("ghp_")
    {
        return Err(MemoryError::Validation(
            "Refused storing raw media payload or credential-like material in project memory."
                .to_string(),
        ));
    }
    Ok(trimmed)
}

fn parse_timestamp_utc(raw: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&chrono::Utc));
    }
    if let Ok(d) = chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
        return d
            .and_hms_opt(0, 0, 0)
            .map(|ndt| chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(ndt, chrono::Utc));
    }
    None
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn projects_goals_milestones_progress_and_overdue_lifecycle() {
        let dir = tempdir().unwrap();
        let mem = StructuredMemory::open(dir.path().join("mem.db")).unwrap();

        let proj = mem
            .create_project("SON V6", "Coworker upgrade", Some("C:\\AI\\SON"), 1, &["rust".into()])
            .unwrap();
        let goal = mem
            .create_goal(
                "Ship M4",
                "Finish memory & goals",
                Some(&proj.project_id),
                1,
                Some("2020-01-01T00:00:00Z"),
                Some("Add schema"),
            )
            .unwrap();
        let m1 = mem.add_milestone(&goal.goal_id, "Schema migration", None).unwrap();
        let _m2 = mem
            .add_milestone(&goal.goal_id, "Side conversations", Some("2020-01-01T00:00:00Z"))
            .unwrap();

        let updated = mem.complete_milestone(&m1.milestone_id).unwrap().unwrap();
        assert!((updated.progress_percent - 50.0).abs() < 0.01);

        let overdue = mem.list_overdue_items("2026-12-09T00:00:00Z").unwrap();
        assert_eq!(overdue.overdue_goals.len(), 1);
        assert_eq!(overdue.overdue_milestones.len(), 1);

        let plan = mem.goal_to_execution_plan(&goal.goal_id).unwrap().unwrap();
        assert_eq!(plan.steps.len(), 1);
        assert_eq!(plan.steps[0].title, "Side conversations");

        let summary = mem.active_goals_summary(5).unwrap();
        assert!(summary.contains("Ship M4"));
    }

    #[test]
    fn memory_pin_exclude_confirm_decay_and_side_conversations() {
        let dir = tempdir().unwrap();
        let mem = StructuredMemory::open(dir.path().join("mem2.db")).unwrap();

        mem.store_fact_with_metadata(
            "Keep pinned forever",
            "pref",
            1.0,
            true,
            "user_stated",
            "confirmed",
            "standard",
            Some("2020-01-01T00:00:00Z"),
            None,
            None,
            None,
        )
        .unwrap();
        mem.store_fact_with_metadata(
            "Temporary expired scratch",
            "temp",
            0.7,
            false,
            "inferred_assistant",
            "unconfirmed",
            "standard",
            Some("2020-01-01T00:00:00Z"),
            None,
            None,
            None,
        )
        .unwrap();

        let (expired_del, _) = mem.apply_decay_and_prune_expired(0.9).unwrap();
        assert_eq!(expired_del, 1);

        let active = mem.get_facts(None, 20).unwrap();
        assert_eq!(active.len(), 1);
        assert!(active[0].pinned);

        assert!(mem.exclude_fact(active[0].id, true).unwrap());
        assert!(mem.get_facts(None, 20).unwrap().is_empty());
        assert_eq!(mem.get_facts_including_excluded(None, 20).unwrap().len(), 1);

        mem.append_conversation_message("conv_side_1", "user", "Design telemetry pipeline", &serde_json::json!({}))
            .unwrap();
        mem.append_conversation_message("conv_side_1", "assistant", "Telemetry uses WAL SQLite", &serde_json::json!({}))
            .unwrap();
        let msgs = mem.get_conversation_messages("conv_side_1", 10).unwrap();
        assert_eq!(msgs.len(), 2);

        let cross = mem
            .get_shared_cross_conversation_context("conv_other", "telemetry sqlite", 5)
            .unwrap();
        assert!(!cross.is_empty());

        let sum = mem
            .upsert_conversation_summary("2026-12-09", "Reviewed M4 memory controls", &["memory".into()])
            .unwrap();
        assert_eq!(mem.list_conversation_summaries(10).unwrap().len(), 1);
        assert!(mem.delete_conversation_summary(sum.id).unwrap());

        mem.store_fact("Keep pinned forever", "pref_updated", 0.99).unwrap();
        let after_update = mem.get_facts_including_excluded(None, 20).unwrap();
        assert!(after_update
            .iter()
            .any(|f| f.fact == "Keep pinned forever" && f.pinned && f.category == "pref_updated"));

        mem.append_conversation_message("  ", "user", "Default thread check", &serde_json::json!({}))
            .unwrap();
        assert_eq!(mem.get_conversation_messages("", 10).unwrap().len(), 1);

        assert!(mem.delete_conversation("conv_side_1").unwrap());
        assert!(mem
            .get_conversation_messages("conv_side_1", 10)
            .unwrap()
            .is_empty());
    }
}
