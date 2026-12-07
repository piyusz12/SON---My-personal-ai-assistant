//! L1 RAM working memory and JSONL conversation turn journal (`WorkingMemory`).
//!
//! Role in SON: Holds the active sliding window of recent `ConversationTurn` entries
//! plus ephemeral `working_context` key-value state for `MemoryManager`, backed on disk by
//! `memory/history.jsonl`.
//! Invariants:
//! - In-memory `history` is bounded to `max_turns` (evicting oldest turns from the front).
//! - On startup, `load_history` replays only the last `max_turns` valid lines from disk.

use chrono::Local;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

/// Single user/assistant/system turn persisted in `history.jsonl` and L1 RAM.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConversationTurn {
    pub role: String,
    pub content: String,
    pub timestamp: String,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub metadata: HashMap<String, Value>,
}

/// L1 RAM fast working memory preserving recent turns and `memory/history.jsonl`.
#[derive(Debug)]
pub struct WorkingMemory {
    max_turns: usize,
    history: RwLock<VecDeque<ConversationTurn>>,
    working_context: RwLock<HashMap<String, Value>>,
    history_file: PathBuf,
}

impl WorkingMemory {
    pub fn new(memory_dir: impl AsRef<Path>, max_turns: usize) -> Self {
        let dir = memory_dir.as_ref();
        let _ = fs::create_dir_all(dir);
        let history_file = dir.join("history.jsonl");
        let cap = max_turns.max(1);
        let mem = Self {
            max_turns: cap,
            history: RwLock::new(VecDeque::with_capacity(cap)),
            working_context: RwLock::new(HashMap::new()),
            history_file,
        };
        mem.load_history();
        mem
    }

    /// Hydrates the bounded in-memory ring buffer from `memory/history.jsonl` on startup.
    fn load_history(&self) {
        let Ok(file) = File::open(&self.history_file) else {
            return;
        };
        let reader = BufReader::new(file);
        let mut recent: VecDeque<ConversationTurn> = VecDeque::with_capacity(self.max_turns);
        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(turn) = serde_json::from_str::<ConversationTurn>(trimmed) {
                if recent.len() == self.max_turns {
                    recent.pop_front();
                }
                recent.push_back(turn);
            }
        }
        *self.history.write() = recent;
    }

    /// Appends a turn to the bounded RAM deque (under write lock) and then to `history.jsonl`.
    pub fn add_turn(&self, role: &str, content: &str, metadata: HashMap<String, Value>) {
        let turn = ConversationTurn {
            role: role.to_string(),
            content: content.to_string(),
            timestamp: Local::now().to_rfc3339(),
            metadata,
        };
        // Release the RwLock guard before performing synchronous file I/O.
        {
            let mut guard = self.history.write();
            if guard.len() >= self.max_turns {
                guard.pop_front();
            }
            guard.push_back(turn.clone());
        }
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.history_file)
        {
            if let Ok(line) = serde_json::to_string(&turn) {
                let _ = writeln!(file, "{line}");
            }
        }
    }

    /// Returns up to `limit` most recent conversation turns in chronological order.
    pub fn recent_turns(&self, limit: usize) -> Vec<ConversationTurn> {
        let guard = self.history.read();
        let take_n = limit.min(guard.len());
        guard.iter().skip(guard.len() - take_n).cloned().collect()
    }

    pub fn clear(&self) {
        self.history.write().clear();
        self.working_context.write().clear();
    }

    pub fn set_context(&self, key: impl Into<String>, value: Value) {
        self.working_context.write().insert(key.into(), value);
    }

    pub fn get_context(&self, key: &str) -> Option<Value> {
        self.working_context.read().get(key).cloned()
    }

    pub fn len(&self) -> usize {
        self.history.read().len()
    }

    pub fn is_empty(&self) -> bool {
        self.history.read().is_empty()
    }
}
