//! Directed Acyclic Graph (DAG) validation, topological sorting, and step scheduling helpers.
//!
//! # Role in SON
//! Guarantees that every `WorkflowPlan` forms a valid, acyclic dependency graph before execution,
//! and determines at runtime which steps have all upstream dependencies `Succeeded` so the
//! orchestrator can dispatch parallel batches safely.
//!
//! # Data Flow & Invariants
//! - `validate_and_toposort` runs during `PlanValidator::validate` using Kahn's algorithm; any
//!   cycle, self-dependency, duplicate ID, or dangling dependency is rejected deterministically.
//! - `ready_steps` returns `Pending`/`Ready` steps whose declared `dependencies` are all
//!   `StepStatus::Succeeded` (note: `Skipped` or `Failed` dependencies do NOT satisfy downstream
//!   steps automatically).
//! - `all_required_steps_verified` is the authoritative gate for transitioning a workflow to
//!   `WorkflowState::Completed`.

use crate::error::WorkflowError;
use crate::model::{WorkflowStepRecord, WorkflowStepSpec};
use crate::state::StepStatus;
use std::collections::{HashMap, HashSet, VecDeque};

/// Validate DAG invariants: non-empty unique IDs, known dependencies, no self-loops or cycles.
/// Returns a deterministic topological execution order of `step_id`s.
pub fn validate_and_toposort(steps: &[WorkflowStepSpec]) -> Result<Vec<String>, WorkflowError> {
    if steps.is_empty() {
        return Err(WorkflowError::DagError(
            "Workflow plan must contain at least one step.".to_string(),
        ));
    }

    // First pass: enforce non-empty, unique step IDs and index their slice positions.
    let mut seen_ids = HashSet::new();
    let mut index_by_id = HashMap::new();
    for (idx, step) in steps.iter().enumerate() {
        let sid = step.step_id.trim();
        if sid.is_empty() {
            return Err(WorkflowError::DagError(
                "Step ID cannot be empty.".to_string(),
            ));
        }
        if !seen_ids.insert(sid.to_string()) {
            return Err(WorkflowError::DagError(format!(
                "Duplicate step_id '{sid}' in workflow plan."
            )));
        }
        index_by_id.insert(sid.to_string(), idx);
    }

    let n = steps.len();
    let mut indegree = vec![0usize; n];
    let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); n];

    // Second pass: build adjacency list (dependency -> dependent) while deduplicating repeated edges.
    for (idx, step) in steps.iter().enumerate() {
        let mut unique_deps = HashSet::new();
        for dep in &step.dependencies {
            if dep == &step.step_id {
                return Err(WorkflowError::DagError(format!(
                    "Step '{}' cannot depend on itself.",
                    step.step_id
                )));
            }
            let Some(&dep_idx) = index_by_id.get(dep) else {
                return Err(WorkflowError::DagError(format!(
                    "Step '{}' references unknown dependency '{}'.",
                    step.step_id, dep
                )));
            };
            if unique_deps.insert(dep_idx) {
                dependents[dep_idx].push(idx);
                indegree[idx] += 1;
            }
        }
    }

    // Kahn's topological sort
    let mut queue = VecDeque::new();
    for (idx, &deg) in indegree.iter().enumerate() {
        if deg == 0 {
            queue.push_back(idx);
        }
    }

    let mut order = Vec::with_capacity(n);
    while let Some(u) = queue.pop_front() {
        order.push(steps[u].step_id.clone());
        for &v in &dependents[u] {
            indegree[v] -= 1;
            if indegree[v] == 0 {
                queue.push_back(v);
            }
        }
    }

    // Any node with remaining positive indegree belongs to or is blocked by a cycle.
    if order.len() != n {
        let cyclic: Vec<&str> = steps
            .iter()
            .enumerate()
            .filter(|(i, _)| indegree[*i] > 0)
            .map(|(_, s)| s.step_id.as_str())
            .collect();
        return Err(WorkflowError::DagError(format!(
            "Circular dependency detected involving steps: {}",
            cyclic.join(", ")
        )));
    }

    Ok(order)
}

/// Return references to steps eligible for scheduling right now:
/// step is `Pending` or `Ready`, and every declared dependency is `Succeeded`.
pub fn ready_steps(steps: &[WorkflowStepRecord]) -> Vec<&WorkflowStepRecord> {
    let status_map: HashMap<&str, StepStatus> = steps
        .iter()
        .map(|s| (s.step_id.as_str(), s.status))
        .collect();

    steps
        .iter()
        .filter(|s| matches!(s.status, StepStatus::Pending | StepStatus::Ready))
        .filter(|s| {
            s.dependencies
                .iter()
                .all(|dep| matches!(status_map.get(dep.as_str()), Some(StepStatus::Succeeded)))
        })
        .collect()
}

/// Check whether every required step succeeded and passed verification.
pub fn all_required_steps_verified(steps: &[WorkflowStepRecord]) -> bool {
    steps
        .iter()
        .filter(|s| s.required)
        .all(|s| s.status == StepStatus::Succeeded && s.verified)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::model::CompletionCondition;
    use serde_json::json;

    fn dummy_step(id: &str, deps: &[&str]) -> WorkflowStepSpec {
        WorkflowStepSpec {
            step_id: id.to_string(),
            title: id.to_string(),
            description: "desc".to_string(),
            tool_name: "get_system_info".to_string(),
            arguments: json!({}),
            dependencies: deps.iter().map(|s| s.to_string()).collect(),
            expected_result: "ok".to_string(),
            risk_tier: "low".to_string(),
            requires_approval: false,
            retry_eligible: true,
            idempotent: true,
            max_retries: 1,
            timeout_seconds: 10.0,
            required: true,
            completion_condition: CompletionCondition::ToolSuccess,
        }
    }

    #[test]
    fn toposorts_diamond_dag_and_rejects_cycles() {
        let steps = vec![
            dummy_step("s1", &[]),
            dummy_step("s2", &["s1"]),
            dummy_step("s3", &["s1"]),
            dummy_step("s4", &["s2", "s3"]),
        ];
        let order = validate_and_toposort(&steps).expect("valid DAG");
        assert_eq!(order[0], "s1");
        assert_eq!(order[3], "s4");

        let cycle = vec![dummy_step("a", &["b"]), dummy_step("b", &["a"])];
        let err = validate_and_toposort(&cycle).expect_err("must reject cycle");
        assert!(matches!(err, WorkflowError::DagError(_)));
    }
}
