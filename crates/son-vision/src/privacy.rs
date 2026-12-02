use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyMode {
    Disabled,
    Standby,
    ActiveOnDemand,
}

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
    pub fn new(idle_standby_secs: u64) -> Self {
        Self {
            mode: RwLock::new(PrivacyMode::Disabled),
            last_activity: RwLock::new(Instant::now()),
            idle_standby_timeout: Duration::from_secs(idle_standby_secs.max(10)),
        }
    }

    pub fn enable_on_demand(&self) {
        *self.mode.write() = PrivacyMode::ActiveOnDemand;
        *self.last_activity.write() = Instant::now();
    }

    pub fn disable(&self) {
        *self.mode.write() = PrivacyMode::Disabled;
    }

    pub fn tick_standby_check(&self) -> PrivacyState {
        let mut mode = self.mode.write();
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
