//! SON V4.2 Background Automation, Scheduling, Event Triggers & Routines (`son-automation`).
//!
//! # Role in SON
//! Powers persistent, policy-bounded background routines (`AutomationEngine`) that react to
//! time schedules, filesystem changes, explicit OS process events, internal `EventBus` events,
//! and system/service health conditions, executing each run through `son-workflow::WorkflowEngine`.
//! Also hosts legacy/lightweight JSON routine (`RoutineManager`) and WhatsApp Click-to-Chat
//! draft confirmation (`WhatsAppService`) helpers.
//!
//! # Data Flow
//! 1. `scheduler` resolves host/Windows timezones to IANA `Tz`, handles DST fall-back/spring-forward
//!    policies, and enforces bounded missed-run catch-up (`MAX_BOUNDED_CATCHUP`).
//! 2. `triggers` and `conditions` normalize filesystem, process, internal-bus, and threshold events
//!    with path-boundary/symlink checks, debouncing, hysteresis, and cooldowns.
//! 3. `autonomy` validates routine tool allowlists, canonical filesystem roots, and per-step
//!    approval escalation according to `AutonomyProfile` (`ObserveOnly`, `Assisted`,
//!    `BoundedAutonomous`).
//! 4. `store` (`AutomationStore`) persists routines, runs, dedup keys, queued overlap triggers,
//!    and notifications in SQLite WAL mode with secret redaction.
//! 5. `engine` (`AutomationEngine`) coordinates startup recovery, overlap/quota enforcement,
//!    adaptive idle polling via `AdaptiveResourceGovernor`, and workflow execution.

pub mod autonomy;
pub mod conditions;
pub mod engine;
pub mod error;
pub mod migrations;
pub mod model;
pub mod routines;
pub mod scheduler;
pub mod store;
pub mod triggers;
pub mod whatsapp;

pub use engine::{AutomationEngine, AutomationEngineConfig, AutomationRecoveryReport};
pub use error::AutomationError;
pub use model::{
    can_transition_routine_state, ApprovalPolicy, AutomationEngineStatus, AutonomyProfile,
    BackgroundRoutineRecord, ConditionConfig, ConditionRule, CreateRoutineRequest,
    DstAmbiguousPolicy, DstNonexistentPolicy, EventSourceHealth, ExecutionLimits, FsEventKind,
    InternalTriggerKind, MissedRunPolicy, NotificationPreferences, OverlapPolicy, ProcessEventKind,
    QueuedTriggerRecord, ResourceMetricKind, RetryPolicy, RoutineDetail, RoutineEventRecord,
    RoutineNotification, RoutineRunRecord, RoutineRunState, RoutineState, TriggerDefinition,
    UpdateRoutineRequest, WorkflowTemplateSpec, CURRENT_ROUTINE_SCHEMA_VERSION,
};
pub use routines::{
    DesktopAutomationItem, DesktopAutomationStore, RoutineDefinition, RoutineManager, RoutineStep,
};
pub use scheduler::{MockClock, SystemTimeSource, TimeSource};
pub use store::AutomationStore;
pub use triggers::{MockProcessProbe, ProcessProbe, SysinfoProcessProbe};
pub use whatsapp::{DraftStatus, WhatsAppDraft, WhatsAppError, WhatsAppService};
