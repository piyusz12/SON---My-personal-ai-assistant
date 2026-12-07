//! Bounded async pub-sub EventBus with a 500-event in-memory history ring buffer.
//!
//! Role in SON architecture:
//! - Decouples subsystem event producers (`SonOrchestrator`, `HostAgent`, `RuntimeSupervisor`,
//!   `WorkflowEngine`, `AutomationEngine`) from consumers such as the WebSocket gateway
//!   (`son-ipc`) streaming live status updates to the WPF desktop UI.
//!
//! Crucial invariants:
//! - Uses `tokio::sync::broadcast` so slow or disconnected subscribers never backpressure
//!   publishers.
//! - Retains at most 500 recent `SonEvent` records in a bounded `VecDeque` for replay on
//!   new client connections.
//! - Logs a warning if a security-critical event (`ApprovalRequested`, `ApprovalResolved`,
//!   `Error`, `SonShutdown`) fails delivery while receivers are registered.

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;

/// Exact event types emitted across SON V3 subsystems (matches `core/event_bus.py`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventType {
    SonStarted,
    SonReady,
    SonShutdown,
    Listening,
    Transcription,
    Thinking,
    ToolStarted,
    ToolCompleted,
    Speaking,
    VisionActive,
    Warning,
    Error,
    SystemStatus,
    RequestReceived,
    RequestCompleted,
    ApprovalRequested,
    ApprovalResolved,
    WorkflowCreated,
    WorkflowUpdated,
    WorkflowCompleted,
    WorkflowFailed,
    BrowserSessionCrashed,
    ComputerUseFailed,
    ApprovalExpired,
    BackendRecovered,
    RoutineTriggered,
    RoutineRunStarted,
    RoutineRunCompleted,
    RoutineRunFailed,
    AutomationPaused,
    AutomationResumed,
}

impl EventType {
    /// Whether this event is security-critical and should trigger a warning log if dropped.
    pub fn is_security_critical(self) -> bool {
        matches!(
            self,
            Self::ApprovalRequested | Self::ApprovalResolved | Self::Error | Self::SonShutdown
        )
    }
}

/// Structured event envelope broadcast to UI/IPC/telemetry subscribers.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SonEvent {
    pub event_type: EventType,
    pub timestamp: f64,
    pub source: String,
    pub payload: BTreeMap<String, Value>,
    pub session_id: Option<String>,
    pub request_id: Option<String>,
}

impl SonEvent {
    pub fn new(
        event_type: EventType,
        source: impl Into<String>,
        payload: BTreeMap<String, Value>,
        session_id: Option<String>,
        request_id: Option<String>,
    ) -> Self {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        Self {
            event_type,
            timestamp,
            source: source.into(),
            payload,
            session_id,
            request_id,
        }
    }
}

/// Thread-safe, bounded asynchronous event broker with retained recent history.
#[derive(Debug)]
pub struct EventBus {
    sender: broadcast::Sender<SonEvent>,
    history: RwLock<VecDeque<SonEvent>>,
    history_cap: usize,
}

impl EventBus {
    /// Construct a new bounded `EventBus` with `channel_capacity` and up to 500 history records.
    pub fn new(channel_capacity: usize) -> Self {
        let cap = channel_capacity.max(16);
        let (sender, _) = broadcast::channel(cap);
        Self {
            sender,
            history: RwLock::new(VecDeque::with_capacity(500)),
            history_cap: 500,
        }
    }

    /// Subscribe to live events from the bus.
    pub fn subscribe(&self) -> broadcast::Receiver<SonEvent> {
        self.sender.subscribe()
    }

    /// Publish an event into history and all active subscribers.
    ///
    /// Subscribers run independently; slow or closed subscribers never block callers.
    pub fn publish(
        &self,
        event_type: EventType,
        source: impl Into<String>,
        payload: BTreeMap<String, Value>,
        session_id: Option<String>,
        request_id: Option<String>,
    ) -> SonEvent {
        let event = SonEvent::new(event_type, source, payload, session_id, request_id);

        // Lock history briefly to record event before broadcasting to live subscribers.
        {
            let mut hist = self.history.write();
            if hist.len() >= self.history_cap {
                hist.pop_front();
            }
            hist.push_back(event.clone());
        }

        if let Err(err) = self.sender.send(event.clone()) {
            if event_type.is_security_critical() && self.sender.receiver_count() > 0 {
                tracing::warn!(
                    event = ?event_type,
                    "No active receiver accepted critical EventBus message: {err}"
                );
            }
        }

        event
    }

    /// Return up to `limit` most recent events (oldest-to-newest).
    pub fn recent_events(&self, limit: usize) -> Vec<SonEvent> {
        let hist = self.history.read();
        let skip = hist.len().saturating_sub(limit);
        hist.iter().skip(skip).cloned().collect()
    }

    /// Current subscriber count.
    pub fn subscriber_count(&self) -> usize {
        self.sender.receiver_count()
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn broadcasts_and_retains_bounded_history() {
        let bus = EventBus::new(64);
        let mut rx = bus.subscribe();

        let mut payload = BTreeMap::new();
        payload.insert("engine".to_string(), Value::String("rust".to_string()));
        bus.publish(EventType::SonReady, "runtime", payload, None, None);

        let received = rx.recv().await.expect("must receive published event");
        assert_eq!(received.event_type, EventType::SonReady);
        assert_eq!(received.source, "runtime");

        let history = bus.recent_events(10);
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].event_type, EventType::SonReady);
    }

    #[test]
    fn enforces_500_history_cap() {
        let bus = EventBus::new(32);
        for idx in 0..600 {
            let mut payload = BTreeMap::new();
            payload.insert("idx".to_string(), Value::from(idx));
            bus.publish(EventType::SystemStatus, "test", payload, None, None);
        }
        let history = bus.recent_events(1000);
        assert_eq!(history.len(), 500);
        assert_eq!(history[0].payload.get("idx"), Some(&Value::from(100)));
    }
}
