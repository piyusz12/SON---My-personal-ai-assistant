//! Core domain contracts, orchestration authority, intent routing, and execution planning for SON V3.

//! Core domain contracts, orchestration authority, intent routing, and execution planning for SON V3.
//!
//! Role in SON architecture:
//! - Forms the central request/response brain between transport layers (`son-ipc`,
//!   `son-backend` CLI) and execution/memory/model crates (`son-execution`, `son-tools`,
//!   `son-memory`, `son-models`, `son-security`, `son-workflow`, `son-automation`).
//! - Public entrypoints: `HostAgent` validates caller identity/interface and delegates
//!   to `SonOrchestrator`, which runs either deterministic fast-path commands (`IntentRouter`)
//!   or the memory-grounded Ollama ReAct tool-calling loop.
//!
//! Crucial invariants:
//! - Every client surface must pass `contracts::InterfaceRequest::validate` and obtain
//!   a trusted `SecurityContext` before any tool or LLM step runs.
//! - High-risk tools pause execution and return `OrchestrationStatus::PendingApproval`.

pub mod agent_engine;
pub mod computer_use_tools;
pub mod contracts;
pub mod host_agent;
pub mod intent_router;
pub mod orchestrator;
pub mod planner;
pub mod research;
pub mod skills;
pub mod v5_platform;

pub use agent_engine::{
    AgentContextBuilder, AgentContextInput, AgentContextPacket, AgentExecutionSummary,
    AgentIntentResolver, AgentLoopGuard, AgentLoopLimits, AgentPlan, AgentPlanner, AgentStep,
    ClarificationRequest, CompletionVerificationRule, IdempotencyClass, LoopTerminationReason,
    ObservedToolOutcome, OutcomeVerificationResult, OutcomeVerifier, PlanStepStatus,
    PolicyMediationDecision, PolicyMediator, RecoveryAction, RecoveryManager, ResolvedIntent,
    ResponseComposer, StepRetryPolicy, StepType, ToolObserver,
};
pub use contracts::{
    ActionResult, ChatStreamWireEvent, ContractError, HandshakePayload, HandshakeResult,
    InterfaceRequest, InterfaceResponse, InterfaceType, IpcMessageEnvelope, IpcResponseEnvelope,
    OrchestrationStatus, VALID_INTERFACE_IDENTIFIERS,
};
pub use host_agent::HostAgent;
pub use intent_router::{IntentClassification, IntentRouter, IntentType};
pub use orchestrator::SonOrchestrator;
pub use planner::{ExecutionPlan, ThinkingStep, ThinkingTracker};
pub use research::{verify_generated_artifact, ArtifactVerificationReport};
pub use skills::{
    SkillKind, SkillProposal, SkillStaticAnalysisReport, SkillsManager, V5SkillRecord,
    KNOWN_SKILL_PERMISSIONS,
};
pub use v5_platform::{filter_tools_for_agent_mode, ProfileRuntimeState, V5PlatformController};
