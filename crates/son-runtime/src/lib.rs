//! Application lifecycle supervision, bounded EventBus, adaptive resource governor,
//! circuit breakers, and unified service health monitoring.
//!
//! Role in SON architecture:
//! - Provides the foundational runtime control plane shared by `son-backend`,
//!   `son-core`, `son-models`, `son-automation`, and `son-ipc`.
//! - Coordinates startup stage ordering (`StartupStage`), supervised background
//!   task retries (`RuntimeSupervisor`), dependency protection (`CircuitBreakerRegistry`),
//!   CPU/RAM/VRAM/battery throttling (`AdaptiveResourceGovernor`), unified 19-component
//!   readiness (`HealthMonitor`), and async pub-sub telemetry (`EventBus`).
//!
//! Crucial invariants:
//! - All shared registries use short-lived `parking_lot` locks or atomics so async
//!   executors never block across `.await` points.

pub mod circuit_breaker;
pub mod event_bus;
pub mod governor;
pub mod health;
pub mod lease_store;
pub mod supervisor;

pub use circuit_breaker::{
    classify_operation_safety, CircuitBreakerConfig, CircuitBreakerRegistry,
    CircuitBreakerSnapshot, CircuitState, RetrySafety,
};
pub use event_bus::{EventBus, EventType, SonEvent};
pub use governor::{
    AdaptiveResourceGovernor, EffectiveRuntimeLimits, ResourcePressureState,
    ResourceTelemetrySample,
};
pub use health::{
    ComponentHealthRecord, ComponentHealthState, HealthMonitor, HealthSnapshot, ServiceHealth,
    ServiceStatus, CORE_COMPONENT_CATALOG,
};
pub use lease_store::{
    LeaseAcquireResult, RuntimeLeaseRecord, RuntimeLeaseStore, TaskHeartbeatRecord,
};
pub use son_config::RuntimeMode;
pub use supervisor::{
    RuntimeError, RuntimeLifecycleReport, RuntimeSupervisor, ShutdownStepRecord, StartupStage,
    StartupStageStatus, SupervisedTaskRecord, SupervisionRegistry, TaskLifecycleState,
    TaskRetryPolicy, UiLifecyclePosture,
};
