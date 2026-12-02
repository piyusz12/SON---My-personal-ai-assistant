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
