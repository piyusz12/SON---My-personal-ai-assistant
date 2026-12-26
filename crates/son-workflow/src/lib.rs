//! SON V4 Autonomous Agent & Durable Workflow Engine.
//!
//! Coordinates structured AI planning (`WorkflowPlanner`), authoritative DAG and policy
//! validation (`PlanValidator`), workflow-scoped HMAC approvals (`WorkflowSecurityCoordinator`),
//! SQLite checkpointing/event sourcing (`WorkflowStore`), crash/restart recovery (`recovery`),
//! semantic memory bridging (`WorkflowMemoryBridge`), and bounded DAG execution (`WorkflowEngine`).
//!
//! # Architecture & Data Flow
//! 1. `WorkflowEngine::create_workflow` persists a `Draft` workflow record in `WorkflowStore`.
//! 2. `WorkflowEngine::plan_workflow` gathers distilled planning context from `WorkflowMemoryBridge`,
//!    generates a JSON DAG plan via `WorkflowPlanner` (local Ollama or deterministic offline
//!    templates, never cloud), and normalizes/validates it through `PlanValidator`.
//! 3. High-risk steps receive workflow-scoped HMAC approval records from
//!    `WorkflowSecurityCoordinator`, moving the workflow to `AwaitingApproval` or `Ready`.
//! 4. `WorkflowEngine::execute_workflow_blocking` schedules dependency-satisfied steps via
//!    `dag::ready_steps` up to `max_concurrent_steps`, routes each tool through
//!    `son_execution::ExecutionRouter`, verifies `CompletionCondition`, and persists events and
//!    checkpoints after every transition.
//! 5. On backend startup, `recovery::recover_incomplete_workflows` reconciles interrupted
//!    workflows without blindly re-running non-idempotent side effects.

pub mod dag;
pub mod engine;
pub mod error;
pub mod memory_bridge;
pub mod migrations;
pub mod model;
pub mod planner;
pub mod recovery;
pub mod security;
pub mod state;
pub mod store;
pub mod validator;

pub use dag::{all_required_steps_verified, ready_steps, validate_and_toposort};
pub use engine::{
    verify_completion_condition, WorkflowEngine, WorkflowEngineConfig, WorkflowTelemetrySnapshot,
};
pub use error::WorkflowError;
pub use memory_bridge::{WorkflowMemoryBridge, WorkflowPlanningContext};
pub use model::{
    compute_progress, CompletionCondition, FailureKind, WorkflowApprovalRecord, WorkflowCheckpoint,
    WorkflowDetail, WorkflowEvent, WorkflowPlan, WorkflowProgress, WorkflowRecord,
    WorkflowStepRecord, WorkflowStepSpec, CURRENT_PLAN_SCHEMA_VERSION,
};
pub use planner::{
    discover_relevant_tools, extract_json_object, try_deterministic_plan, PlanGenerationResult,
    WorkflowPlanner, WorkflowPlannerConfig,
};
pub use recovery::{recover_incomplete_workflows, RecoveryReport};
pub use security::WorkflowSecurityCoordinator;
pub use state::{StepStatus, WorkflowState};
pub use store::WorkflowStore;
pub use validator::{
    is_known_non_idempotent_tool, is_repairable_validation_error, PlanValidationConfig,
    PlanValidator, ValidatedPlan,
};
