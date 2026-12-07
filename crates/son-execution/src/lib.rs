//! SON policy-gated execution pipeline (`son-execution`).
//!
//! Layers:
//! - `executor` (`ActionExecutor`): validates schema, evaluates `SecurityPolicyEngine` + HITL
//!   approvals, deduplicates rapid identical calls, serializes Windows GUI actions, and bounds runtime.
//! - `router` (`ExecutionRouter`): assigns execution tiers (Tier 1 Native -> Tier 2 Shell ->
//!   Tier 3 UIA -> Tier 4 Visual), performs post-execution filesystem verification, and manages
//!   safe Tier 3 -> Tier 4 fallback (`route_hybrid`).
//! - `computer_use` (`ComputerUseRouter`): selects Browser CDP, Windows Native/UIA, or Visual
//!   adapters without ever allowing raw shell fallback.
//! - `e2b` (`E2BSandboxClient`): fail-closed remote microVM sandbox for AI-generated code.

pub mod computer_use;
pub mod e2b;
pub mod executor;
pub mod router;

pub use computer_use::{
    AdapterRouteDecision, ComputerUseRouter, ComputerUseTargetKind, SelectedComputerUseAdapter,
};
pub use e2b::{
    E2BSandboxClient, SandboxExecutionRequest, SandboxExecutionResult, SandboxPolicy,
    SandboxPolicyError,
};
pub use executor::{ActionExecutor, ActionOutcome, ActionStatus};
pub use router::{ExecutionContext, ExecutionResult, ExecutionRouter, ExecutionStatus, TierLevel};
