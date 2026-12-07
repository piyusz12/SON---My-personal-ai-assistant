//! Fail-closed webcam privacy state machine and automatic idle-standby gate.
//!
//! Ensures SON never accesses local camera hardware unless explicitly armed via
//! `enable_on_demand`, and automatically transitions back to `Standby` once the
//! configured idle window elapses.

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Current privacy lock state governing webcam hardware access.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyMode {
    Disabled,
    Standby,
    ActiveOnDemand,
}

/// Snapshot of the webcam privacy gate returned to callers and status endpoints.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrivacyState {
    pub mode: PrivacyMode,
    pub camera_enabled: bool,
    pub idle_standby_secs: u64,
}

/// Fail-closed camera privacy & auto-standby controller: camera stays off unless explicitly enabled.
#[derive(Debug)]
pub struct WebcamPrivacyController {
    mode: RwLock<PrivacyMode>,
    last_activity: RwLock<Instant>,
    idle_standby_timeout: Duration,
}

impl Default for WebcamPrivacyController {
    fn default() -> Self {
        Self::new(60)
    }
}

impl WebcamPrivacyController {
    /// Create a controller starting in `PrivacyMode::Disabled` with at least a 10s standby timeout.
    pub fn new(idle_standby_secs: u64) -> Self {
        Self {
            mode: RwLock::new(PrivacyMode::Disabled),
            last_activity: RwLock::new(Instant::now()),
            // Enforce a 10-second floor so rapid caller handshakes do not prematurely expire.
            idle_standby_timeout: Duration::from_secs(idle_standby_secs.max(10)),
        }
    }

    /// Arm the camera for on-demand capture and reset the idle inactivity timer.
    pub fn enable_on_demand(&self) {
        *self.mode.write() = PrivacyMode::ActiveOnDemand;
        *self.last_activity.write() = Instant::now();
    }

    /// Immediately lock the camera off (`PrivacyMode::Disabled`).
    pub fn disable(&self) {
        *self.mode.write() = PrivacyMode::Disabled;
    }

    /// Evaluate idle expiration under write lock and report whether capture is currently permitted.
    pub fn tick_standby_check(&self) -> PrivacyState {
        let mut mode = self.mode.write();
        // Auto-demote stale active sessions to Standby before any hardware capture check runs.
        if *mode == PrivacyMode::ActiveOnDemand
            && self.last_activity.read().elapsed() >= self.idle_standby_timeout
        {
            *mode = PrivacyMode::Standby;
        }
        PrivacyState {
            mode: *mode,
            camera_enabled: *mode == PrivacyMode::ActiveOnDemand,
            idle_standby_secs: self.idle_standby_timeout.as_secs(),
        }
    }
}
