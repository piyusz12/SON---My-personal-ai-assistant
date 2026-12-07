//! Persistent data models, state machines, trigger definitions, and policy configs for `son-automation`.
//!
//! # Role in SON
//! Defines the authoritative routine lifecycle (`RoutineState`, `can_transition_routine_state`),
//! run ledger states (`RoutineRunState`), autonomy/approval/missed-run/overlap/DST policies,
//! all supported `TriggerDefinition` variants, resource/rate limits (`ExecutionLimits`), and IPC
//! status payloads (`AutomationEngineStatus`, `RoutineDetail`).
//!
//! # Invariants
//! - `RoutineState` and `RoutineRunState` string representations match SQLite CHECK/query literals.
//! - `TriggerDefinition` is tagged (`type = ...`) and defaults safe bounds (e.g., 500ms debounce,
//!   4 MiB max file metadata size, 2 concurrent steps).

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use son_workflow::WorkflowPlan;

/// Schema version for persisted background routine definitions.
pub const CURRENT_ROUTINE_SCHEMA_VERSION: &str = "1.0";

/// Persistent lifecycle states of a background routine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum RoutineState {
    Draft,
    Enabled,
    Disabled,
    WaitingForTrigger,
    Triggered,
    Queued,
    Running,
    AwaitingApproval,
    Paused,
    Completed,
    Failed,
    RecoveryRequired,
}

impl RoutineState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "Draft",
            Self::Enabled => "Enabled",
            Self::Disabled => "Disabled",
            Self::WaitingForTrigger => "WaitingForTrigger",
            Self::Triggered => "Triggered",
            Self::Queued => "Queued",
            Self::Running => "Running",
            Self::AwaitingApproval => "AwaitingApproval",
            Self::Paused => "Paused",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::RecoveryRequired => "RecoveryRequired",
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim() {
            "Draft" => Some(Self::Draft),
            "Enabled" => Some(Self::Enabled),
            "Disabled" => Some(Self::Disabled),
            "WaitingForTrigger" => Some(Self::WaitingForTrigger),
            "Triggered" => Some(Self::Triggered),
            "Queued" => Some(Self::Queued),
            "Running" => Some(Self::Running),
            "AwaitingApproval" => Some(Self::AwaitingApproval),
            "Paused" => Some(Self::Paused),
            "Completed" => Some(Self::Completed),
            "Failed" => Some(Self::Failed),
            "RecoveryRequired" => Some(Self::RecoveryRequired),
            _ => None,
        }
    }
}

/// Centralized authoritative state-transition matrix for persistent routines.
pub fn can_transition_routine_state(from: RoutineState, to: RoutineState) -> bool {
    if from == to {
        return true;
    }
    match from {
        RoutineState::Draft => matches!(
            to,
            RoutineState::Enabled | RoutineState::Disabled | RoutineState::WaitingForTrigger
        ),
        RoutineState::Enabled => matches!(
            to,
            RoutineState::WaitingForTrigger
                | RoutineState::Triggered
                | RoutineState::Queued
                | RoutineState::Running
                | RoutineState::Paused
                | RoutineState::Disabled
                | RoutineState::RecoveryRequired
        ),
        RoutineState::Disabled => matches!(
            to,
            RoutineState::Enabled | RoutineState::WaitingForTrigger | RoutineState::Draft
        ),
        RoutineState::WaitingForTrigger => matches!(
            to,
            RoutineState::Triggered
                | RoutineState::Queued
                | RoutineState::Running
                | RoutineState::Paused
                | RoutineState::Disabled
                | RoutineState::RecoveryRequired
                | RoutineState::Completed
        ),
        RoutineState::Triggered => matches!(
            to,
            RoutineState::Queued
                | RoutineState::Running
                | RoutineState::AwaitingApproval
                | RoutineState::WaitingForTrigger
                | RoutineState::Paused
                | RoutineState::Disabled
                | RoutineState::Failed
        ),
        RoutineState::Queued => matches!(
            to,
            RoutineState::Running
                | RoutineState::AwaitingApproval
                | RoutineState::Paused
                | RoutineState::Disabled
                | RoutineState::WaitingForTrigger
                | RoutineState::Failed
        ),
        RoutineState::Running => matches!(
            to,
            RoutineState::AwaitingApproval
                | RoutineState::WaitingForTrigger
                | RoutineState::Completed
                | RoutineState::Failed
                | RoutineState::Paused
                | RoutineState::Disabled
                | RoutineState::RecoveryRequired
        ),
        RoutineState::AwaitingApproval => matches!(
            to,
            RoutineState::Running
                | RoutineState::WaitingForTrigger
                | RoutineState::Completed
                | RoutineState::Failed
                | RoutineState::Paused
                | RoutineState::Disabled
                | RoutineState::RecoveryRequired
        ),
        RoutineState::Paused => matches!(
            to,
            RoutineState::Enabled
                | RoutineState::WaitingForTrigger
                | RoutineState::Running
                | RoutineState::Disabled
                | RoutineState::RecoveryRequired
        ),
        RoutineState::Completed => matches!(
            to,
            RoutineState::Enabled
                | RoutineState::WaitingForTrigger
                | RoutineState::Triggered
                | RoutineState::Disabled
        ),
        RoutineState::Failed => matches!(
            to,
            RoutineState::Enabled
                | RoutineState::WaitingForTrigger
                | RoutineState::Triggered
                | RoutineState::Paused
                | RoutineState::Disabled
                | RoutineState::RecoveryRequired
        ),
        RoutineState::RecoveryRequired => matches!(
            to,
            RoutineState::Enabled
                | RoutineState::WaitingForTrigger
                | RoutineState::Paused
                | RoutineState::Disabled
                | RoutineState::Failed
        ),
    }
}

/// Execution lifecycle state of a single `RoutineRunRecord` ledger entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum RoutineRunState {
    Queued,
    Running,
    AwaitingApproval,
    Paused,
    Completed,
    Failed,
    Skipped,
    RecoveryRequired,
    Cancelled,
}

impl RoutineRunState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "Queued",
            Self::Running => "Running",
            Self::AwaitingApproval => "AwaitingApproval",
            Self::Paused => "Paused",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::Skipped => "Skipped",
            Self::RecoveryRequired => "RecoveryRequired",
            Self::Cancelled => "Cancelled",
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim() {
            "Queued" => Some(Self::Queued),
            "Running" => Some(Self::Running),
            "AwaitingApproval" => Some(Self::AwaitingApproval),
            "Paused" => Some(Self::Paused),
            "Completed" => Some(Self::Completed),
            "Failed" => Some(Self::Failed),
            "Skipped" => Some(Self::Skipped),
            "RecoveryRequired" => Some(Self::RecoveryRequired),
            "Cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::Skipped | Self::Cancelled
        )
    }
}

/// Capability tier governing what tools and side effects a routine may execute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AutonomyProfile {
    ObserveOnly,
    #[default]
    Assisted,
    BoundedAutonomous,
}

/// Controls when human approval is required before a routine run executes protected steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalPolicy {
    NeverMutate,
    #[default]
    AlwaysAskProtected,
    AskOnHighRiskOnly,
    AlwaysAskEveryRun,
}

/// Policy determining how missed scheduled occurrences after downtime/restart are handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "policy", rename_all = "snake_case")]
pub enum MissedRunPolicy {
    #[default]
    Skip,
    RunOnceAfterRestart,
    BoundedCatchUp {
        max_catchup: u32,
    },
}

/// Policy determining what happens when a new trigger fires while a prior run is still active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "policy", rename_all = "snake_case")]
pub enum OverlapPolicy {
    #[default]
    Skip,
    Coalesce,
    BoundedQueue {
        max_queued: u32,
    },
}

/// Policy for DST fall-back hours where a wall-clock time occurs twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DstAmbiguousPolicy {
    #[default]
    RunFirstOccurrence,
    RunSecondOccurrence,
    SkipAmbiguous,
}

/// Policy for DST spring-forward hours where a wall-clock time does not exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DstNonexistentPolicy {
    #[default]
    ShiftForward,
    SkipOccurrence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FsEventKind {
    Created,
    Modified,
    Renamed,
    Removed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessEventKind {
    Started,
    Stopped,
    Crashed,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InternalTriggerKind {
    WorkflowCompleted,
    WorkflowFailed,
    BrowserSessionCrashed,
    ComputerUseFailed,
    ApprovalReceived,
    ApprovalExpired,
    BackendRecovered,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceMetricKind {
    CpuPercent,
    RamPercent,
    VramPercent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConditionRule {
    AppNotRunning {
        process_name: String,
    },
    FolderHasMatchingFiles {
        root_dir: String,
        #[serde(default)]
        extension_filters: Vec<String>,
        #[serde(default = "default_one_usize")]
        min_count: usize,
    },
    WorkflowFailedRecently {
        objective_contains: Option<String>,
        #[serde(default = "default_window_secs")]
        window_seconds: u64,
    },
    BrowserSessionFailed,
    LocalServiceUnavailable {
        service_name: String,
    },
    ResourceThresholdExceeded {
        metric: ResourceMetricKind,
        threshold_percent: f64,
        #[serde(default = "default_hysteresis")]
        hysteresis_percent: f64,
    },
}

fn default_one_usize() -> usize {
    1
}
fn default_window_secs() -> u64 {
    300
}
fn default_hysteresis() -> f64 {
    5.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConditionConfig {
    #[serde(default = "default_eval_interval")]
    pub eval_interval_seconds: u64,
    #[serde(default = "default_debounce_count")]
    pub debounce_count: u32,
    #[serde(default = "default_cooldown")]
    pub cooldown_seconds: u64,
    #[serde(default = "default_eval_timeout")]
    pub timeout_seconds: u64,
    #[serde(default)]
    pub notify_while_same_state: bool,
}

impl Default for ConditionConfig {
    fn default() -> Self {
        Self {
            eval_interval_seconds: 30,
            debounce_count: 1,
            cooldown_seconds: 120,
            timeout_seconds: 5,
            notify_while_same_state: false,
        }
    }
}

fn default_eval_interval() -> u64 {
    30
}
fn default_debounce_count() -> u32 {
    1
}
fn default_cooldown() -> u64 {
    120
}
fn default_eval_timeout() -> u64 {
    5
}

/// Supported trigger mechanism driving when a background routine fires.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TriggerDefinition {
    Manual,
    OneTime {
        run_at_utc: String,
        #[serde(default)]
        executed: bool,
    },
    Interval {
        every_minutes: u32,
        start_at_utc: Option<String>,
        end_at_utc: Option<String>,
    },
    Calendar {
        hour: u8,
        minute: u8,
        /// ISO weekday numbers 1=Mon..7=Sun. Empty means every day.
        #[serde(default)]
        weekdays: Vec<u8>,
        /// 1 = every week / matching day; 2 = biweekly, etc.
        #[serde(default = "default_weekly_interval")]
        weekly_interval: u32,
        start_date: Option<String>,
        end_date: Option<String>,
        #[serde(default)]
        dst_ambiguous: DstAmbiguousPolicy,
        #[serde(default)]
        dst_nonexistent: DstNonexistentPolicy,
    },
    Filesystem {
        root_dir: String,
        #[serde(default)]
        events: Vec<FsEventKind>,
        #[serde(default)]
        extension_filters: Vec<String>,
        filename_contains: Option<String>,
        #[serde(default = "default_debounce_ms")]
        debounce_ms: u64,
        #[serde(default = "default_max_fs_bytes")]
        max_file_size_bytes: u64,
    },
    Process {
        process_names: Vec<String>,
        events: Vec<ProcessEventKind>,
    },
    InternalEvent {
        event_types: Vec<InternalTriggerKind>,
        #[serde(default)]
        allow_self_trigger: bool,
        #[serde(default)]
        max_recursion_depth: u32,
    },
    Condition {
        rule: ConditionRule,
        #[serde(default)]
        config: ConditionConfig,
    },
}

fn default_weekly_interval() -> u32 {
    1
}
fn default_debounce_ms() -> u64 {
    500
}
fn default_max_fs_bytes() -> u64 {
    4 * 1024 * 1024
}

/// Per-routine quota, timeout, concurrency, and failure auto-pause limits.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionLimits {
    pub max_runs_total: Option<u64>,
    #[serde(default = "default_runs_per_day")]
    pub max_runs_per_day: u32,
    #[serde(default = "default_runtime_secs")]
    pub max_runtime_seconds: f64,
    #[serde(default = "default_output_bytes")]
    pub max_output_bytes: usize,
    #[serde(default = "default_concurrent_steps")]
    pub max_concurrent_steps: usize,
    #[serde(default = "default_model_calls")]
    pub max_model_calls_per_hour: u32,
    #[serde(default = "default_auto_pause_failures")]
    pub auto_pause_after_failures: u32,
    #[serde(default = "default_max_retries")]
    pub max_retries: u32,
}

impl Default for ExecutionLimits {
    fn default() -> Self {
        Self {
            max_runs_total: None,
            max_runs_per_day: 24,
            max_runtime_seconds: 120.0,
            max_output_bytes: 512 * 1024,
            max_concurrent_steps: 2,
            max_model_calls_per_hour: 12,
            auto_pause_after_failures: 3,
            max_retries: 1,
        }
    }
}

fn default_runs_per_day() -> u32 {
    24
}
fn default_runtime_secs() -> f64 {
    120.0
}
fn default_output_bytes() -> usize {
    512 * 1024
}
fn default_concurrent_steps() -> usize {
    2
}
fn default_model_calls() -> u32 {
    12
}
fn default_auto_pause_failures() -> u32 {
    3
}
fn default_max_retries() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetryPolicy {
    #[serde(default = "default_max_retries")]
    pub max_retries: u32,
    #[serde(default = "default_backoff")]
    pub backoff_seconds: u64,
    #[serde(default)]
    pub retry_non_idempotent: bool,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 1,
            backoff_seconds: 15,
            retry_non_idempotent: false,
        }
    }
}

fn default_backoff() -> u64 {
    15
}

/// Workflow objective and optional pre-authored `WorkflowPlan` executed per routine run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowTemplateSpec {
    pub objective_template: String,
    #[serde(default)]
    pub plan: Option<WorkflowPlan>,
    #[serde(default = "default_true")]
    pub auto_execute: bool,
}

fn default_true() -> bool {
    true
}

/// Durable background routine definition persisted in `AutomationStore`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackgroundRoutineRecord {
    pub routine_id: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub state: RoutineState,
    pub version: i64,
    pub user_id: String,
    pub trigger: TriggerDefinition,
    pub workflow_template: WorkflowTemplateSpec,
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    #[serde(default)]
    pub allowed_roots: Vec<String>,
    #[serde(default)]
    pub autonomy_profile: AutonomyProfile,
    #[serde(default)]
    pub approval_policy: ApprovalPolicy,
    #[serde(default = "default_timezone")]
    pub timezone: String,
    #[serde(default)]
    pub resolved_iana_timezone: String,
    #[serde(default)]
    pub dst_behavior_note: String,
    #[serde(default)]
    pub missed_run_policy: MissedRunPolicy,
    #[serde(default)]
    pub overlap_policy: OverlapPolicy,
    #[serde(default)]
    pub limits: ExecutionLimits,
    #[serde(default)]
    pub retry_policy: RetryPolicy,
    #[serde(default)]
    pub consecutive_failures: u32,
    #[serde(default)]
    pub total_runs: u64,
    #[serde(default)]
    pub notify_on_start: bool,
    #[serde(default)]
    pub idempotent_safe: bool,
    pub created_at: String,
    pub updated_at: String,
    pub last_run_at: Option<String>,
    pub next_run_at: Option<String>,
}

fn default_timezone() -> String {
    "Local".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateRoutineRequest {
    pub name: String,
    pub description: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_user")]
    pub user_id: String,
    pub trigger: TriggerDefinition,
    pub workflow_template: WorkflowTemplateSpec,
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    #[serde(default)]
    pub allowed_roots: Vec<String>,
    #[serde(default)]
    pub autonomy_profile: AutonomyProfile,
    #[serde(default)]
    pub approval_policy: ApprovalPolicy,
    #[serde(default = "default_timezone")]
    pub timezone: String,
    #[serde(default)]
    pub missed_run_policy: MissedRunPolicy,
    #[serde(default)]
    pub overlap_policy: OverlapPolicy,
    #[serde(default)]
    pub limits: ExecutionLimits,
    #[serde(default)]
    pub retry_policy: RetryPolicy,
    #[serde(default)]
    pub notify_on_start: bool,
    #[serde(default)]
    pub idempotent_safe: bool,
}

fn default_user() -> String {
    "usr_primary".to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateRoutineRequest {
    pub name: Option<String>,
    pub description: Option<String>,
    pub trigger: Option<TriggerDefinition>,
    pub workflow_template: Option<WorkflowTemplateSpec>,
    pub allowed_tools: Option<Vec<String>>,
    pub allowed_roots: Option<Vec<String>>,
    pub autonomy_profile: Option<AutonomyProfile>,
    pub approval_policy: Option<ApprovalPolicy>,
    pub timezone: Option<String>,
    pub missed_run_policy: Option<MissedRunPolicy>,
    pub overlap_policy: Option<OverlapPolicy>,
    pub limits: Option<ExecutionLimits>,
    pub retry_policy: Option<RetryPolicy>,
    pub notify_on_start: Option<bool>,
    pub idempotent_safe: Option<bool>,
}

/// Ledger record for a single triggered, queued, skipped, or completed routine execution.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutineRunRecord {
    pub run_id: String,
    pub routine_id: String,
    pub routine_version: i64,
    pub trigger_event_id: String,
    pub trigger_source: String,
    pub idempotency_key: String,
    pub trigger_timestamp: String,
    pub scheduled_timestamp: Option<String>,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    pub workflow_id: Option<String>,
    pub state: RoutineRunState,
    pub result_summary: Option<String>,
    pub approval_state: Option<String>,
    pub approval_id: Option<String>,
    pub failure_info: Option<String>,
    pub retry_count: u32,
    pub recursion_depth: u32,
    pub resource_usage_json: Value,
    pub correlation_id: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutineEventRecord {
    pub id: i64,
    pub run_id: String,
    pub routine_id: String,
    pub seq: i64,
    pub event_type: String,
    pub actor: String,
    pub correlation_id: String,
    pub payload: Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueuedTriggerRecord {
    pub queue_id: String,
    pub routine_id: String,
    pub routine_version: i64,
    pub trigger_event_id: String,
    pub trigger_source: String,
    pub idempotency_key: String,
    pub scheduled_for_utc: String,
    pub payload_json: Value,
    pub recursion_depth: u32,
    pub enqueued_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventSourceHealth {
    pub source_id: String,
    pub routine_id: Option<String>,
    pub source_kind: String,
    pub healthy: bool,
    pub status: String,
    pub detail: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationPreferences {
    #[serde(default = "default_true")]
    pub notify_approvals: bool,
    #[serde(default = "default_true")]
    pub notify_failures: bool,
    #[serde(default)]
    pub notify_completions: bool,
    #[serde(default)]
    pub quiet_hours_enabled: bool,
    #[serde(default = "default_quiet_start")]
    pub quiet_start_hour: u8,
    #[serde(default = "default_quiet_end")]
    pub quiet_end_hour: u8,
    #[serde(default = "default_true")]
    pub hide_sensitive_content_on_lock_screen: bool,
}

impl Default for NotificationPreferences {
    fn default() -> Self {
        Self {
            notify_approvals: true,
            notify_failures: true,
            notify_completions: false,
            quiet_hours_enabled: false,
            quiet_start_hour: 22,
            quiet_end_hour: 7,
            hide_sensitive_content_on_lock_screen: true,
        }
    }
}

fn default_quiet_start() -> u8 {
    22
}
fn default_quiet_end() -> u8 {
    7
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutineNotification {
    pub notification_id: String,
    pub routine_id: Option<String>,
    pub run_id: Option<String>,
    pub category: String,
    pub title: String,
    pub message: String,
    pub severity: String,
    pub acknowledged: bool,
    pub created_at: String,
}

/// Aggregate health and counter snapshot exposed by `AutomationEngine::get_status`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutomationEngineStatus {
    pub scheduler_state: String,
    pub global_paused: bool,
    pub total_routines: usize,
    pub enabled_routines: usize,
    pub disabled_routines: usize,
    pub active_runs: usize,
    pub waiting_approvals: usize,
    pub failed_runs: usize,
    pub queued_triggers: usize,
    pub dropped_or_coalesced_events: u64,
    pub dedup_suppressed_count: u64,
    pub recovery_required_count: usize,
    pub last_successful_execution: Option<String>,
    pub host_timezone: String,
    pub startup_recovery_done: bool,
    pub source_health: Vec<EventSourceHealth>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutineDetail {
    pub routine: BackgroundRoutineRecord,
    pub recent_runs: Vec<RoutineRunRecord>,
    pub next_run_at: Option<String>,
    pub source_health: Vec<EventSourceHealth>,
}

pub fn now_utc_rfc3339() -> String {
    Utc::now().to_rfc3339()
}
