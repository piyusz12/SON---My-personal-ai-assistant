use chrono::Local;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThinkingStep {
    pub timestamp: String,
    pub stage: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionPlan {
    pub goal: String,
    pub steps: Vec<String>,
}

/// Bounded reasoning & tool execution tracker replacing Python `core/thinking.py` & `core/pipeline.py`.
#[derive(Debug)]
pub struct ThinkingTracker {
    history: RwLock<VecDeque<ThinkingStep>>,
    capacity: usize,
}

impl Default for ThinkingTracker {
    fn default() -> Self {
        Self::new(64)
    }
}

impl ThinkingTracker {
    pub fn new(capacity: usize) -> Self {
        Self {
            history: RwLock::new(VecDeque::with_capacity(capacity.max(8))),
            capacity: capacity.max(8),
        }
    }

    pub fn record(&self, stage: impl Into<String>, detail: impl Into<String>) {
        let mut guard = self.history.write();
        if guard.len() >= self.capacity {
            guard.pop_front();
        }
        guard.push_back(ThinkingStep {
            timestamp: Local::now().to_rfc3339(),
            stage: stage.into(),
            detail: detail.into(),
        });
    }

    pub fn recent(&self, limit: usize) -> Vec<ThinkingStep> {
        let guard = self.history.read();
        let n = limit.min(guard.len());
        guard.iter().skip(guard.len() - n).cloned().collect()
    }
}
