//! Unified coordinator across SON's three memory tiers (`MemoryManager`).
//!
//! Role in SON: Owned by `SonOrchestrator` and called by `HostAgent`, `son-ipc` memory
//! handlers, and `son-tools` to store/query L1 working turns (`WorkingMemory`),
//! L2 structured facts/preferences (`StructuredMemory`), L3 semantic vectors (`VectorStore`),
//! and workspace source chunks (`CodebaseIndexer`).
//! Invariants:
//! - Facts stored via `remember_fact_with_embedding` write to both L2 SQLite and L3 `facts`
//!   vectors; `delete_fact_and_vector` cleans up matching text entries in both stores.
//! - Legacy `chroma.sqlite3` is accessed strictly read-only for backward-compatible context previews.

use crate::indexer::CodebaseIndexer;
use crate::ram::{ConversationTurn, WorkingMemory};
use crate::structured::{FactRecord, MemoryError, StructuredMemory};
use crate::vector::{ChromaDocumentPreview, VectorStore};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Aggregate row/entry counts across L1, L2, L3, and legacy Chroma memory stores.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryStats {
    pub working_turns: usize,
    pub preference_count: i64,
    pub fact_count: i64,
    pub episodic_count: i64,
    pub whatsapp_contact_count: i64,
    pub vector_count: i64,
    pub chroma_legacy_preview_count: usize,
}

/// Combined prompt-context snapshot assembled from recent turns, facts, and legacy Chroma previews.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryContextBundle {
    pub recent_turns: Vec<ConversationTurn>,
    pub facts: Vec<FactRecord>,
    pub legacy_chroma_previews: Vec<ChromaDocumentPreview>,
}

/// Unified Three-Layer Memory Coordinator (L1 Working RAM -> L2 SQLite -> L3 Vector Store).
#[derive(Debug)]
pub struct MemoryManager {
    pub memory_dir: PathBuf,
    pub working: WorkingMemory,
    pub structured: Arc<StructuredMemory>,
    pub vectors: VectorStore,
    pub indexer: CodebaseIndexer,
}

impl MemoryManager {
    /// Opens all three memory tiers (`history.jsonl`, `son_structured.db`, `son_vectors.db`) under `memory_dir`.
    pub fn open(memory_dir: impl AsRef<Path>) -> Result<Self, MemoryError> {
        let dir = memory_dir.as_ref().to_path_buf();
        let working = WorkingMemory::new(&dir, 12);
        let structured = Arc::new(StructuredMemory::open(dir.join("son_structured.db"))?);
        let vectors = VectorStore::open(dir.join("son_vectors.db"))?;
        let indexer = CodebaseIndexer::default();
        Ok(Self {
            memory_dir: dir,
            working,
            structured,
            vectors,
            indexer,
        })
    }

    pub fn structured_arc(&self) -> Arc<StructuredMemory> {
        Arc::clone(&self.structured)
    }

    pub fn record_exchange(&self, user_input: &str, assistant_output: &str) {
        self.working.add_turn("user", user_input, HashMap::new());
        self.working
            .add_turn("assistant", assistant_output, HashMap::new());
    }

    /// Assembles recent L1 turns, L2 facts, and up to 10 legacy Chroma document previews for prompt grounding.
    pub fn build_context_bundle(
        &self,
        turn_limit: usize,
        fact_limit: usize,
    ) -> MemoryContextBundle {
        let recent_turns = self.working.recent_turns(turn_limit);
        let facts = self
            .structured
            .get_facts(None, fact_limit)
            .unwrap_or_default();
        let legacy_chroma_previews =
            VectorStore::read_chroma_documents_readonly(self.memory_dir.join("chroma.sqlite3"), 10)
                .unwrap_or_default();
        MemoryContextBundle {
            recent_turns,
            facts,
            legacy_chroma_previews,
        }
    }

    pub fn remember_fact(&self, fact: &str, category: &str) -> Result<(), MemoryError> {
        self.structured.store_fact(fact, category, 1.0)
    }

    /// Persists a fact to L2 SQLite and indexes its embedding into L3 `facts` collection.
    pub fn remember_fact_with_embedding(
        &self,
        fact: &str,
        category: &str,
        embedding: &[f32],
    ) -> Result<String, MemoryError> {
        self.structured.store_fact(fact, category, 1.0)?;
        let meta =
            serde_json::json!({ "category": category, "source": "structured_fact" }).to_string();
        self.vectors
            .upsert("facts", None, fact.trim(), embedding, &meta)
    }

    /// Persists a user/assistant exchange both into L1 working memory and scoped `conversation_id`.
    pub fn record_conversation_exchange(
        &self,
        conversation_id: &str,
        user_input: &str,
        assistant_output: &str,
    ) {
        self.record_exchange(user_input, assistant_output);
        if !conversation_id.trim().is_empty() {
            let meta = serde_json::json!({});
            let _ = self.structured.append_conversation_message(
                conversation_id,
                "user",
                user_input,
                &meta,
            );
            let _ = self.structured.append_conversation_message(
                conversation_id,
                "assistant",
                assistant_output,
                &meta,
            );
        }
    }

    /// Removes a fact by ID from L2 SQLite and purges any matching document text from L3 `facts`.
    pub fn delete_fact_and_vector(&self, fact_id: i64) -> Result<bool, MemoryError> {
        let existing = self.structured.get_facts_including_excluded(None, 500)?;
        // Best-effort vector cleanup: match on fact text since L2 integer IDs differ from L3 SHA-256 IDs.
        if let Some(record) = existing.into_iter().find(|f| f.id == fact_id) {
            if let Ok(docs) = self.vectors.list_documents(Some("facts"), 500) {
                for d in docs {
                    if d.text == record.fact {
                        let _ = self.vectors.delete(&d.id);
                    }
                }
            }
        }
        self.structured.delete_fact_by_id(fact_id)
    }

    pub fn get_preference(&self, key: &str) -> Result<Option<Value>, MemoryError> {
        self.structured.get_preference(key)
    }

    pub fn set_preference(&self, key: &str, value: &Value) -> Result<(), MemoryError> {
        self.structured.set_preference(key, value)
    }

    pub fn stats(&self) -> Result<MemoryStats, MemoryError> {
        let (prefs, facts, events, contacts) = self.structured.table_counts()?;
        let vector_count = self.vectors.count(None)?;
        let chroma_previews =
            VectorStore::read_chroma_documents_readonly(self.memory_dir.join("chroma.sqlite3"), 5)
                .unwrap_or_default();
        Ok(MemoryStats {
            working_turns: self.working.len(),
            preference_count: prefs,
            fact_count: facts,
            episodic_count: events,
            whatsapp_contact_count: contacts,
            vector_count,
            chroma_legacy_preview_count: chroma_previews.len(),
        })
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn manages_three_layer_memory_and_reads_live_structured_db_if_present() {
        let tmp = tempfile::tempdir().unwrap();
        let mgr = MemoryManager::open(tmp.path()).unwrap();
        mgr.record_exchange("Hello SON", "Hello Dad!");
        mgr.remember_fact("Father prefers Rust for backend", "architecture")
            .unwrap();
        mgr.vectors
            .upsert("facts", Some("f1"), "Rust backend", &[1.0, 0.0, 0.0], "{}")
            .unwrap();
        let hits = mgr.vectors.query("facts", &[0.9, 0.1, 0.0], 3).unwrap();
        assert_eq!(hits.len(), 1);
        let st = mgr.stats().unwrap();
        assert_eq!(st.working_turns, 2);
        assert_eq!(st.fact_count, 1);
        assert_eq!(st.vector_count, 1);

        // Non-destructive verification against existing C:\AI\SON\memory if available
        let live_mem = Path::new(r"C:\AI\SON\memory");
        if live_mem.join("son_structured.db").is_file() {
            let live_structured =
                StructuredMemory::open(live_mem.join("son_structured.db")).unwrap();
            let (_, facts, events, contacts) = live_structured.table_counts().unwrap();
            assert!(facts >= 4);
            assert!(events >= 61);
            assert!(contacts >= 4);
        }
    }
}
