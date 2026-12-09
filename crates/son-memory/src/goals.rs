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
        let project_id = format!("prj_{}", Uuid::new_v4().simple());
        let now = Utc::now().to_rfc3339();
        let tags_json = serde_json::to_string(tags).unwrap_or_else(|_| "[]".to_string());
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO projects (project_id, name, description, workspace_path, status, priority, summary, tags_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'active', ?5, '', ?6, ?7, ?7)",
            params![
                project_id,
                name.trim(),
                description.trim(),
                workspace_path.map(str::trim).filter(|s| !s.is_empty()),
                priority.clamp(1, 5),
                tags_json,
                now
            ],
        )?;
        Ok(ProjectRecord {
            project_id,
            name: name.trim().to_string(),
            description: description.trim().to_string(),
            workspace_path: workspace_path.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
            status: "active".to_string(),
            priority: priority.clamp(1, 5),
            summary: String::new(),
            tags: tags.to_vec(),
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn list_projects(&self, status_filter: Option<&str>) -> Result<Vec<ProjectRecord>, MemoryError> {
        let conn = self.lock_conn();
        let mut out = Vec::new();
        if let Some(st) = status_filter.filter(|s| !s.trim().is_empty()) {
            let mut stmt = conn.prepare_cached(
                "SELECT project_id, name, description, workspace_path, status, priority, summary, tags_json, created_at, updated_at
                 FROM projects WHERE status = ?1 ORDER BY priority ASC, updated_at DESC",
            )?;
            let rows = stmt.query_map(params![st], map_project_row)?;
            for r in rows {
                out.push(r?);
            }
        } else {
            let mut stmt = conn.prepare_cached(
                "SELECT project_id, name, description, workspace_path, status, priority, summary, tags_json, created_at, updated_at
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
        let conn = self.lock_conn();
        let n = conn.execute(
            "UPDATE projects
             SET status = ?1,
                 summary = COALESCE(?2, summary),
                 updated_at = ?3
             WHERE project_id = ?4",
            params![status.trim(), summary.map(str::trim), now, project_id],
        )?;
        Ok(n > 0)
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
