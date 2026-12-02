//! Core domain contracts, orchestration authority, intent routing, and execution planning for SON V3.

pub mod computer_use_tools;
pub mod contracts;
pub mod host_agent;
pub mod intent_router;
pub mod orchestrator;
pub mod planner;

pub use contracts::{
    ActionResult, ContractError, HandshakePayload, HandshakeResult, InterfaceRequest,
    InterfaceResponse, InterfaceType, IpcMessageEnvelope, IpcResponseEnvelope, OrchestrationStatus,
    VALID_INTERFACE_IDENTIFIERS,
};
pub use host_agent::HostAgent;
pub use intent_router::{IntentClassification, IntentRouter, IntentType};
pub use orchestrator::SonOrchestrator;
pub use planner::{ExecutionPlan, ThinkingStep, ThinkingTracker};
