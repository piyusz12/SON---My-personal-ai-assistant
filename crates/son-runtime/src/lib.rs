//! Application lifecycle supervision, bounded EventBus, adaptive resource governor,
//! circuit breakers, and unified service health monitoring.

pub mod circuit_breaker;
pub mod event_bus;
pub mod governor;
pub mod health;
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
pub use son_config::RuntimeMode;
pub use supervisor::{
    RuntimeError, RuntimeSupervisor, ShutdownStepRecord, StartupStage, StartupStageStatus,
    SupervisedTaskRecord, SupervisionRegistry, TaskLifecycleState, TaskRetryPolicy,
};
