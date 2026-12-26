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
pub mod coworker_v8;
pub mod host_agent;
pub mod intent_router;
pub mod live_computer;
pub mod multi_app_v84;
pub mod multimodal_v82;
pub mod orchestrator;
pub mod planner;
pub mod repair_v81;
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
pub use coworker_v8::{
    build_proactive_digest, build_project_plan_draft, collect_authorized_repo_digest_items,
    commit_verified_task_completion, compute_file_sha256, evaluate_autonomy, is_high_impact_action,
    is_quiet_hour, is_read_only_tool, ready_project_tasks, reconcile_project_after_restart,
    select_installed_model_for_role, validate_autonomy_change, verify_artifact_outcome,
    verify_browser_outcome, verify_code_test_outcome, verify_workflow_outcome, AutonomyDecision,
    AutonomyLevel, PlannedTaskBlueprint, ProactiveDigest, ProactiveDigestItem, ProactiveSettings,
    ProjectPlanDraft, ProjectRecoverySummary, VerificationOutcome,
};
pub use host_agent::HostAgent;
pub use intent_router::{IntentClassification, IntentRouter, IntentType};
pub use live_computer::{
    FencedContent, LiveActionItem, LiveAudioSettings, LiveCaptureSettings, LiveLatencyMetrics,
    LiveRiskTier, LiveSafetySupervisor, LiveSessionEvent, LiveSessionManager,
    LiveSessionSnapshot, LiveSessionState, LiveSessionSummary, OverlayHint, PartialPreparation,
};
pub use multi_app_v84::{
    build_multi_app_plan_steps, check_target_app_alive, detect_supported_app,
    detect_unexpected_dialog, new_multi_app_task_id, now_ms, resolve_exact_uia_element, sha256_hex,
    sha256_hex_str, should_retry_step, AppTransitionContext, ComputerActionTarget,
    ComputerUseCapability, DialogAlert, MultiAppCheckpointStore, MultiAppStepRecord,
    MultiAppStepStatus, MultiAppTaskRecord, PerceptionSource, SupportedApp,
};
pub use multimodal_v82::{
    build_multimodal_prompt, clamp_skydive_interval_ms, clamp_skydive_max_width,
    should_trigger_vision_analysis, should_trigger_vision_analysis_with_sources,
    summarize_visual_change, AssistantResponseEntry, BoundedAudioChunkBuffer, InferenceScheduler,
    InferenceWorkload, MultimodalActivityState, MultimodalCoordinator, MultimodalStatusPayload,
    PendingWorkflowPlan, ScheduledInferenceDecision, SchedulerSnapshot, SharedMultimodalState,
    TranscriptEntry, VerifiedArtifact, VisualObservationNote, WorkflowStepSummary,
    DEFAULT_CHUNK_MS, DEFAULT_MAX_FRAME_INTERVAL_MS, DEFAULT_MAX_MODEL_LONG_EDGE,
    DEFAULT_MIN_FRAME_INTERVAL_MS, DEFAULT_OVERLAP_MS, MAX_AUDIO_CHUNKS, MAX_RESPONSES,
    MAX_TRANSCRIPTS, MAX_VISUAL_OBSERVATIONS,
};
pub use orchestrator::{compose_user_prompt_with_observations, SonOrchestrator};
pub use planner::{ExecutionPlan, ThinkingStep, ThinkingTracker};
pub use repair_v81::{
    can_attempt_single_repair, compute_idempotency_key, is_non_repairable_tool, is_path_grounded,
    is_safe_workspace_path, validate_repaired_tool_call, RepairAttemptRecord, ValidationErrorKind,
};
pub use research::{verify_generated_artifact, ArtifactVerificationReport};
pub use skills::{
    SkillKind, SkillProposal, SkillStaticAnalysisReport, SkillsManager, V5SkillRecord,
    KNOWN_SKILL_PERMISSIONS,
};
pub use v5_platform::{filter_tools_for_agent_mode, ProfileRuntimeState, V5PlatformController};
