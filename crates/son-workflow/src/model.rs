//! Persistent data models, plan schema, completion conditions, and progress helpers for `son-workflow`.
//!
//! # Role in SON
//! Defines the wire/database structures shared across planning (`WorkflowPlan`, `WorkflowStepSpec`),
//! SQLite persistence (`WorkflowRecord`, `WorkflowStepRecord`, `WorkflowEvent`, `WorkflowCheckpoint`),
//! cryptographic approvals (`WorkflowApprovalRecord`), and UI progress snapshots (`WorkflowDetail`).
//!
//! # Invariants
//! - `CompletionCondition` uses a tolerant custom `Deserialize` implementation so minor LLM
//!   formatting variants (strings, nulls, unknown tags) safely fall back to `ToolSuccess` instead
//!   of discarding an otherwise valid plan.
//! - `compute_progress` derives completion percentages solely from persisted `StepStatus` values.

use crate::state::{StepStatus, WorkflowState};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Schema version enforced by `PlanValidator` on all generated and submitted `WorkflowPlan`s.
pub const CURRENT_PLAN_SCHEMA_VERSION: &str = "1.0";

/// Explicit completion check that must hold before a step can be marked `Succeeded`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CompletionCondition {
    #[default]
    ToolSuccess,
    NonEmptyOutput,
    OutputContains {
        text: String,
    },
    JsonFieldEquals {
        pointer: String,
        expected: Value,
    },
    FileExists {
        path_arg: String,
    },
}

impl<'de> serde::Deserialize<'de> for CompletionCondition {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(tag = "type", rename_all = "snake_case")]
        enum Tagged {
            ToolSuccess,
            NonEmptyOutput,
            OutputContains { text: String },
            JsonFieldEquals { pointer: String, expected: Value },
            FileExists { path_arg: String },
        }

        let val = Value::deserialize(deserializer)?;
        match val {
            Value::Null => Ok(Self::ToolSuccess),
            Value::String(s) => {
                let lower = s.to_ascii_lowercase();
                if lower.contains("non_empty") || lower.contains("non-empty") {
                    Ok(Self::NonEmptyOutput)
                } else {
                    Ok(Self::ToolSuccess)
                }
            }
            other => match serde_json::from_value::<Tagged>(other) {
                Ok(Tagged::ToolSuccess) => Ok(Self::ToolSuccess),
                Ok(Tagged::NonEmptyOutput) => Ok(Self::NonEmptyOutput),
                Ok(Tagged::OutputContains { text }) => Ok(Self::OutputContains { text }),
                Ok(Tagged::JsonFieldEquals { pointer, expected }) => {
                    Ok(Self::JsonFieldEquals { pointer, expected })
                }
                Ok(Tagged::FileExists { path_arg }) => Ok(Self::FileExists { path_arg }),
                Err(_) => Ok(Self::ToolSuccess),
            },
        }
    }
}

/// Failure category determining retry eligibility and user reporting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    Transient,
    Permanent,
    Timeout,
    SecurityDenied,
    ApprovalRejected,
    ApprovalExpired,
    Validation,
    Interrupted,
    Cancelled,
}

impl FailureKind {
    /// Canonical lowercase storage representation persisted in SQLite `failure_kind`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Transient => "transient",
            Self::Permanent => "permanent",
            Self::Timeout => "timeout",
            Self::SecurityDenied => "security_denied",
            Self::ApprovalRejected => "approval_rejected",
            Self::ApprovalExpired => "approval_expired",
            Self::Validation => "validation",
            Self::Interrupted => "interrupted",
            Self::Cancelled => "cancelled",
        }
    }

    /// Parse a persisted SQLite `failure_kind` string back into `FailureKind`.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "transient" => Some(Self::Transient),
            "permanent" => Some(Self::Permanent),
            "timeout" => Some(Self::Timeout),
            "security_denied" => Some(Self::SecurityDenied),
            "approval_rejected" => Some(Self::ApprovalRejected),
            "approval_expired" => Some(Self::ApprovalExpired),
            "validation" => Some(Self::Validation),
            "interrupted" => Some(Self::Interrupted),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }

    /// Only transient or timeout failures are eligible for automatic retry (when step is also idempotent).
    pub fn is_auto_retryable(self) -> bool {
        matches!(self, Self::Transient | Self::Timeout)
    }
}

/// Versioned structured execution plan produced by `WorkflowPlanner`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkflowPlan {
    #[serde(default = "default_plan_schema_version")]
    pub schema_version: String,
    #[serde(default)]
    pub planner_model: String,
    #[serde(default)]
    pub summary: String,
    pub steps: Vec<WorkflowStepSpec>,
}

fn default_plan_schema_version() -> String {
    CURRENT_PLAN_SCHEMA_VERSION.to_string()
}

/// Authoritative step specification inside a structured `WorkflowPlan`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkflowStepSpec {
    pub step_id: String,
    #[serde(default)]
    pub title: String,
    pub description: String,
    pub tool_name: String,
    #[serde(default = "default_empty_obj")]
    pub arguments: Value,
    #[serde(default)]
    pub dependencies: Vec<String>,
    #[serde(default)]
    pub expected_result: String,
    #[serde(default = "default_risk_tier")]
    pub risk_tier: String,
    #[serde(default)]
    pub requires_approval: bool,
    #[serde(default)]
    pub retry_eligible: bool,
    #[serde(default = "default_true")]
    pub idempotent: bool,
    #[serde(default = "default_max_retries")]
    pub max_retries: u32,
    #[serde(default = "default_timeout_secs")]
    pub timeout_seconds: f64,
    #[serde(default = "default_true")]
    pub required: bool,
    #[serde(default)]
    pub completion_condition: CompletionCondition,
}

fn default_empty_obj() -> Value {
    Value::Object(serde_json::Map::new())
}
fn default_risk_tier() -> String {
    "low".to_string()
}
fn default_true() -> bool {
    true
}
fn default_max_retries() -> u32 {
    1
}
fn default_timeout_secs() -> f64 {
    30.0
}

/// Persistent workflow record returned to callers and WPF views.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowRecord {
    pub workflow_id: String,
    pub objective: String,
    pub state: WorkflowState,
    pub correlation_id: String,
    pub user_id: String,
    pub session_id: String,
    pub planner_model: Option<String>,
    pub plan_version: Option<String>,
    pub summary: Option<String>,
    pub error_message: Option<String>,
    pub revision: u32,
    pub boot_id: String,
    pub created_at: String,
    pub updated_at: String,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
}

/// Persistent step runtime state + output + verification record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowStepRecord {
    pub workflow_id: String,
    pub step_id: String,
    pub seq_order: u32,
    pub title: String,
    pub description: String,
    pub tool_name: String,
    pub arguments: Value,
    pub args_hash: String,
    pub dependencies: Vec<String>,
    pub expected_result: String,
    pub risk_tier: String,
    pub requires_approval: bool,
    pub retry_eligible: bool,
    pub idempotent: bool,
    pub max_retries: u32,
    pub retry_count: u32,
    pub timeout_seconds: f64,
    pub required: bool,
    pub completion_condition: CompletionCondition,
    pub status: StepStatus,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    pub duration_ms: Option<f64>,
    pub output: Option<Value>,
    pub error_message: Option<String>,
    pub failure_kind: Option<FailureKind>,
    pub verified: bool,
}

/// Append-only monotonically ordered workflow event record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowEvent {
    pub id: i64,
    pub workflow_id: String,
    pub seq: i64,
    pub event_type: String,
    pub step_id: Option<String>,
    pub actor: String,
    pub correlation_id: String,
    pub payload: Value,
    pub created_at: String,
}

/// Durable workflow-scoped approval record bound via HMAC-SHA256.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowApprovalRecord {
    pub approval_id: String,
    pub workflow_id: String,
    pub step_id: String,
    pub tool_name: String,
    pub args_hash: String,
    pub user_id: String,
    pub session_id: String,
    pub risk_tier: String,
    pub status: String,
    pub hmac_binding: String,
    pub boot_id: String,
    pub requested_at: String,
    pub expires_at: f64,
    pub resolved_at: Option<String>,
    pub resolved_by: Option<String>,
    pub consumed_at: Option<String>,
    pub reason: Option<String>,
}

/// Persistent execution checkpoint for crash/restart recovery.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowCheckpoint {
    pub checkpoint_id: String,
    pub workflow_id: String,
    pub last_event_seq: i64,
    pub state: WorkflowState,
    pub completed_steps: Vec<String>,
    pub in_flight_steps: Vec<String>,
    pub context: Value,
    pub boot_id: String,
    pub created_at: String,
}

/// Progress summary computed strictly from persisted step states.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowProgress {
    pub total_steps: usize,
    pub completed_steps: usize,
    pub failed_steps: usize,
    pub running_steps: usize,
    pub waiting_approval_steps: usize,
    pub recovery_required_steps: usize,
    pub percent: f64,
}

/// Full hydrated workflow detail returned by `workflow.get`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowDetail {
    pub workflow: WorkflowRecord,
    pub steps: Vec<WorkflowStepRecord>,
    pub approvals: Vec<WorkflowApprovalRecord>,
    pub latest_checkpoint: Option<WorkflowCheckpoint>,
    pub progress: WorkflowProgress,
}

/// Current UTC timestamp formatted as RFC 3339 for SQLite audit/state columns.
pub fn now_iso() -> String {
    Utc::now().to_rfc3339()
}

/// Current Unix epoch timestamp in fractional seconds for approval TTL expiry comparisons.
pub fn now_epoch_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Derive step counts and completion percentage directly from persisted step statuses.
pub fn compute_progress(steps: &[WorkflowStepRecord]) -> WorkflowProgress {
    let total = steps.len();
    let completed = steps
        .iter()
        .filter(|s| matches!(s.status, StepStatus::Succeeded | StepStatus::Skipped))
        .count();
    let failed = steps
        .iter()
        .filter(|s| s.status == StepStatus::Failed)
        .count();
    let running = steps
        .iter()
        .filter(|s| s.status == StepStatus::Running)
        .count();
    let waiting_approval = steps
        .iter()
        .filter(|s| s.status == StepStatus::WaitingApproval)
        .count();
    let recovery = steps
        .iter()
        .filter(|s| s.status == StepStatus::RecoveryRequired)
        .count();
    let percent = if total == 0 {
        0.0
    } else {
        (completed as f64 / total as f64) * 100.0
    };
    WorkflowProgress {
        total_steps: total,
        completed_steps: completed,
        failed_steps: failed,
        running_steps: running,
        waiting_approval_steps: waiting_approval,
        recovery_required_steps: recovery,
        percent,
    }
}
