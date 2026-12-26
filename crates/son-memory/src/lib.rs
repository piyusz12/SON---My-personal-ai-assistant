//! SON three-layer memory subsystem (`son-memory`).
//!
//! Organizes persistence and retrieval into:
//! - L1 RAM (`ram`): bounded recent conversation turns and `history.jsonl` journal.
//! - L2 Structured (`structured`): SQLite WAL database for preferences, facts, contacts, and episodic events.
//! - L3 Vector (`vector`): SQLite WAL + read-pooled exact cosine similarity store with legacy Chroma read-only support.
//! - Codebase indexing & caching (`indexer`, `cache`): mtime-validated workspace chunking over a byte-bounded LRU cache.
//!
//! All layers are coordinated by `MemoryManager` (`manager`).

pub mod cache;
pub mod goals;
pub mod indexer;
pub mod manager;
pub mod ram;
pub mod structured;
pub mod vector;

pub use cache::ByteBoundedLruCache;
pub use goals::{
    GoalExecutionBlueprint, GoalPlanStep, GoalRecord, IdempotencyRecord, MemoryScope,
    MilestoneRecord, OverdueReport, ProjectArtifactRecord, ProjectDecisionRecord,
    ProjectDetailRecord, ProjectProgressEventRecord, ProjectRecord, ProjectTaskRecord,
    ScopedMemoryRecord, V8TaskStatus,
};
pub use indexer::{CodeChunk, CodebaseIndexer};
pub use manager::{MemoryContextBundle, MemoryManager, MemoryStats};
pub use ram::{ConversationTurn, WorkingMemory};
pub use structured::{
    ConversationMessageRecord, ConversationRecord, ConversationSummaryRecord, FactRecord,
    MemoryError, SqliteHealthReport, SqlitePragmaReport, StructuredMemory, WhatsAppContactRecord,
};
pub use vector::{ChromaDocumentPreview, SemanticMatch, VectorStore};
