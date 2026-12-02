//! Application lifecycle supervision, bounded EventBus, and service health monitoring.

pub mod event_bus;
pub mod health;
pub mod supervisor;

pub use event_bus::{EventBus, EventType, SonEvent};
pub use health::{HealthMonitor, HealthSnapshot, ServiceHealth, ServiceStatus};
pub use supervisor::{RuntimeError, RuntimeSupervisor};
