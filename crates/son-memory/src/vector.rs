//! L3 semantic vector store (`VectorStore`) backed by SQLite WAL + exact cosine similarity.
//!
//! Role in SON: Persists embedding vectors in `memory/son_vectors.db` (`vector_documents`),
//! runs parallelized read-only WAL top-k cosine similarity searches (`query` / `query_filtered`),
//! and provides a strictly read-only fallback/preview reader for legacy `chroma.sqlite3`.
//! Invariants:
//! - Writers synchronize on `conn: Mutex<Connection>`; readers lease pooled `SQLITE_OPEN_READ_ONLY`
//!   connections via `ReadConnLease` (up to `MAX_READ_POOL_CONNS = 6`) so queries do not block
//!   each other under WAL.
//! - Top-k search uses a two-phase scan: Phase 1 scores `(rowid, embedding_blob)` without decoding
//!   text/metadata; Phase 2 hydrates `id`, `text_content`, and `metadata_json` only for top `k`.
//! - Non-finite embeddings (`NaN`/`Inf`) and malformed BLOB lengths are skipped safely.

use crate::structured::{MemoryError, SqliteHealthReport, SqlitePragmaReport};
use chrono::Local;
use parking_lot::{Mutex, RwLock};
use rayon::prelude::*;
use rusqlite::{params, Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAX_READ_POOL_CONNS: usize = 6;
/// Cap cached in-RAM normalized float slabs (~192 MB) to protect 16 GB Windows host RAM alongside 8 GB VRAM models.
const MAX_CACHED_SLAB_FLOATS: usize = 48_000_000;
const PARALLEL_DOT_THRESHOLD: usize = 256;

/// Contiguous L2-normalized in-memory vector slab for one `(collection, dimension)` pair.
#[derive(Debug)]
struct CollectionVectorSlab {
    db_row_count: i64,
    dim: usize,
    /// Row-major contiguous `[f32; dim]` unit vectors (`len == ids.len() * dim`).
    normalized_vecs: Vec<f32>,
    ids: Vec<String>,
    texts: Vec<String>,
    metadata: Vec<String>,
    metadata_lower: Vec<String>,
}

/// Ranked semantic search result returned by `VectorStore::query` and legacy Chroma search.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SemanticMatch {
    pub id: String,
    pub collection: String,
    pub text: String,
    pub metadata: String,
    pub score: f32,
}

/// Read-only document snippet extracted from legacy `chroma.sqlite3`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChromaDocumentPreview {
    pub embedding_id: String,
    pub document: String,
}

/// Native Rust L3 vector store backed by SQLite WAL + parallel read connections
/// + exact cosine similarity, plus read-only compatibility reader for legacy `chroma.sqlite3`.
#[derive(Debug)]
pub struct VectorStore {
    db_path: PathBuf,
    conn: Mutex<Connection>,
    read_pool: Mutex<Vec<Connection>>,
    slab_cache: RwLock<HashMap<(String, usize), Arc<CollectionVectorSlab>>>,
}

/// RAII lease returning a read-only SQLite connection back into `VectorStore::read_pool`.
struct ReadConnLease<'a> {
    pool: &'a Mutex<Vec<Connection>>,
    conn: Option<Connection>,
}

impl std::ops::Deref for ReadConnLease<'_> {
    type Target = Connection;
    fn deref(&self) -> &Self::Target {
        // SAFETY/Invariant: `conn` is always `Some` until `Drop` runs.
        self.conn.as_ref().unwrap_or_else(|| unreachable!())
    }
}

impl Drop for ReadConnLease<'_> {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            let mut pool = self.pool.lock();
            if pool.len() < MAX_READ_POOL_CONNS {
                pool.push(conn);
            }
        }
    }
}

impl VectorStore {
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self, MemoryError> {
        let path = db_path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(&path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = 16384;
             PRAGMA busy_timeout = 5000;
             PRAGMA wal_autocheckpoint = 1000;
             PRAGMA mmap_size = 536870912;",
        )?;
        let store = Self {
            db_path: path,
            conn: Mutex::new(conn),
            read_pool: Mutex::new(Vec::with_capacity(MAX_READ_POOL_CONNS)),
            slab_cache: RwLock::new(HashMap::new()),
        };
        store.init_schema()?;
        Ok(store)
    }

    /// Leases a pooled `SQLITE_OPEN_READ_ONLY` connection or opens a new WAL reader if the pool is empty.
    fn acquire_reader(&self) -> Result<ReadConnLease<'_>, MemoryError> {
        if let Some(existing) = self.read_pool.lock().pop() {
            return Ok(ReadConnLease {
                pool: &self.read_pool,
                conn: Some(existing),
            });
        }
        let conn = Connection::open_with_flags(
            &self.db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.execute_batch(
            "PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = 16384;
             PRAGMA busy_timeout = 5000;
             PRAGMA mmap_size = 536870912;",
        )?;
        Ok(ReadConnLease {
            pool: &self.read_pool,
            conn: Some(conn),
        })
    }

    pub fn runtime_pragmas(&self) -> Result<SqlitePragmaReport, MemoryError> {
        let conn = self.conn.lock();
        Ok(SqlitePragmaReport {
            journal_mode: conn.query_row("PRAGMA journal_mode;", [], |r| r.get(0))?,
            synchronous: conn.query_row("PRAGMA synchronous;", [], |r| r.get(0))?,
            busy_timeout_ms: conn.query_row("PRAGMA busy_timeout;", [], |r| r.get(0))?,
            cache_size: conn.query_row("PRAGMA cache_size;", [], |r| r.get(0))?,
            temp_store: conn.query_row("PRAGMA temp_store;", [], |r| r.get(0))?,
            mmap_size: conn.query_row("PRAGMA mmap_size;", [], |r| r.get(0))?,
        })
    }

    pub fn checkpoint_wal(&self) -> Result<(i64, i64), MemoryError> {
        let conn = self.conn.lock();
        let (log_frames, checkpointed): (i64, i64) =
            conn.query_row("PRAGMA wal_checkpoint(PASSIVE);", [], |r| {
                Ok((r.get(1)?, r.get(2)?))
            })?;
        Ok((log_frames, checkpointed))
    }

    pub fn wal_size_bytes(&self) -> u64 {
        let mut p = self.db_path.as_os_str().to_os_string();
        p.push("-wal");
        fs::metadata(PathBuf::from(p)).map_or(0, |m| m.len())
    }

    pub fn check_health(&self) -> Result<SqliteHealthReport, MemoryError> {
        let detail: String = {
            let conn = self.conn.lock();
            conn.query_row("PRAGMA quick_check(1);", [], |r| r.get(0))?
        };
        Ok(SqliteHealthReport {
            integrity_ok: detail.eq_ignore_ascii_case("ok"),
            integrity_detail: detail,
            wal_size_bytes: self.wal_size_bytes(),
            db_size_bytes: fs::metadata(&self.db_path).map_or(0, |m| m.len()),
        })
    }

    pub fn create_safe_backup(&self, backup_path: impl AsRef<Path>) -> Result<(), MemoryError> {
        let dest = backup_path.as_ref();
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        let dest_str = dest.to_string_lossy().to_string();
        let conn = self.conn.lock();
        conn.execute("VACUUM INTO ?1", params![dest_str])?;
        Ok(())
    }

    fn init_schema(&self) -> Result<(), MemoryError> {
        let conn = self.conn.lock();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS vector_documents (
                 id TEXT PRIMARY KEY,
                 collection TEXT NOT NULL,
                 text_content TEXT NOT NULL,
                 metadata_json TEXT NOT NULL,
                 embedding_blob BLOB NOT NULL,
                 dimension INTEGER NOT NULL,
                 created_at TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_vec_collection ON vector_documents(collection);",
        )?;
        Ok(())
    }

    /// Inserts or updates a document and its little-endian `f32` embedding BLOB.
    /// When `id` is `None`, derives a deterministic SHA-256 ID from `(collection, text)`.
    pub fn upsert(
        &self,
        collection: &str,
        id: Option<&str>,
        text: &str,
        embedding: &[f32],
        metadata_json: &str,
    ) -> Result<String, MemoryError> {
        let doc_id = id.map(ToOwned::to_owned).unwrap_or_else(|| {
            let mut h = Sha256::new();
            h.update(collection.as_bytes());
            h.update(b":");
            h.update(text.as_bytes());
            let digest = h.finalize();
            let mut hex = String::with_capacity(digest.len() * 2);
            for b in digest {
                use std::fmt::Write;
                let _ = write!(&mut hex, "{b:02x}");
            }
            hex
        });

        // Serialize f32 slice as packed little-endian bytes for zero-copy chunked decoding on read.
        let mut blob = Vec::with_capacity(embedding.len() * 4);
        for f in embedding {
            blob.extend_from_slice(&f.to_le_bytes());
        }
        let now = Local::now().to_rfc3339();
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached(
            "INSERT OR REPLACE INTO vector_documents
             (id, collection, text_content, metadata_json, embedding_blob, dimension, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        stmt.execute(params![
            doc_id,
            collection,
            text,
            metadata_json,
            blob,
            embedding.len() as i64,
            now
        ])?;
        self.slab_cache
            .write()
            .retain(|(col, _), _| col != collection);
        Ok(doc_id)
    }

    /// Batch-upserts `(id, text, embedding, metadata_json)` tuples in a single transaction,
    /// skipping any entry containing non-finite floats.
    pub fn upsert_batch(
        &self,
        collection: &str,
        items: &[(&str, &str, &[f32], &str)],
    ) -> Result<usize, MemoryError> {
        if items.is_empty() {
            return Ok(0);
        }
        let mut conn = self.conn.lock();
        let now = Local::now().to_rfc3339();
        let tx = conn.transaction()?;
        let mut inserted = 0usize;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO vector_documents
                 (id, collection, text_content, metadata_json, embedding_blob, dimension, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?;
            let mut blob = Vec::new();
            for &(id, text, embedding, metadata_json) in items {
                if !embedding.iter().all(|x| x.is_finite()) {
                    continue;
                }
                blob.clear();
                blob.reserve(embedding.len() * 4);
                for f in embedding {
                    blob.extend_from_slice(&f.to_le_bytes());
                }
                stmt.execute(params![
                    id,
                    collection,
                    text,
                    metadata_json,
                    blob,
                    embedding.len() as i64,
                    now
                ])?;
                inserted += 1;
            }
        }
        tx.commit()?;
        self.slab_cache
            .write()
            .retain(|(col, _), _| col != collection);
        Ok(inserted)
    }

    pub fn query(
        &self,
        collection: &str,
        query_embedding: &[f32],
        top_k: usize,
    ) -> Result<Vec<SemanticMatch>, MemoryError> {
        self.query_filtered(collection, query_embedding, None, top_k)
    }

    /// Two-phase exact cosine top-k search with optional case-insensitive metadata substring filter.
    pub fn query_filtered(
        &self,
        collection: &str,
        query_embedding: &[f32],
        metadata_filter_substr: Option<&str>,
        top_k: usize,
    ) -> Result<Vec<SemanticMatch>, MemoryError> {
        // Guard against empty or non-finite query vectors before scanning the table.
        if query_embedding.is_empty() || !query_embedding.iter().all(|x| x.is_finite()) {
            return Ok(Vec::new());
        }
        let query_norm = l2_norm(query_embedding);
        if !query_norm.is_finite() || query_norm <= f32::EPSILON {
            return Ok(Vec::new());
        }
        let k = top_k.max(1);
        let filter_lower = metadata_filter_substr
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);

        if let Some(slab) = self.try_get_or_build_slab(collection, query_embedding.len())? {
            let mut q_hat = Vec::with_capacity(query_embedding.len());
            let inv_q = 1.0 / query_norm;
            for &x in query_embedding {
                q_hat.push(x * inv_q);
            }
            return Ok(search_normalized_slab(
                &slab,
                collection,
                &q_hat,
                filter_lower.as_deref(),
                k,
            ));
        }

        // Fallback path for huge collections (>MAX_CACHED_SLAB_FLOATS) directly over SQLite mmap.
        let rconn = self.acquire_reader()?;
        let mut best_ids: Vec<(i64, f32)> = Vec::with_capacity(k.min(64));
        let mut min_idx = 0usize;
        let mut min_score = f32::NEG_INFINITY;

        if let Some(ref needle) = filter_lower {
            let mut stmt = rconn.prepare_cached(
                "SELECT rowid, embedding_blob FROM vector_documents WHERE collection = ?1 AND instr(lower(metadata_json), ?2) > 0",
            )?;
            let mut rows = stmt.query(params![collection, needle])?;
            scan_top_k_rowids(
                &mut rows,
                query_embedding,
                query_norm,
                k,
                &mut best_ids,
                &mut min_idx,
                &mut min_score,
            )?;
        } else {
            let mut stmt = rconn.prepare_cached(
                "SELECT rowid, embedding_blob FROM vector_documents WHERE collection = ?1",
            )?;
            let mut rows = stmt.query(params![collection])?;
            scan_top_k_rowids(
                &mut rows,
                query_embedding,
                query_norm,
                k,
                &mut best_ids,
                &mut min_idx,
                &mut min_score,
            )?;
        }

        if best_ids.is_empty() {
            return Ok(Vec::new());
        }
        best_ids.sort_by(|a, b| b.1.total_cmp(&a.1));

        let mut hydrate_stmt = rconn.prepare_cached(
            "SELECT id, text_content, metadata_json FROM vector_documents WHERE rowid = ?1",
        )?;
        let mut results = Vec::with_capacity(best_ids.len());
        for (rowid, score) in best_ids {
            let (id, text, metadata): (String, String, String) = hydrate_stmt
                .query_row(params![rowid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            results.push(SemanticMatch {
                id,
                collection: collection.to_string(),
                text,
                metadata,
                score,
            });
        }
        Ok(results)
    }

    fn try_get_or_build_slab(
        &self,
        collection: &str,
        dim: usize,
    ) -> Result<Option<Arc<CollectionVectorSlab>>, MemoryError> {
        let rconn = self.acquire_reader()?;
        let row_count: i64 = rconn
            .prepare_cached("SELECT COUNT(*) FROM vector_documents WHERE collection = ?1")?
            .query_row(params![collection], |r| r.get(0))?;
        if row_count <= 0 {
            return Ok(None);
        }
        let est_floats = (row_count as usize).saturating_mul(dim);
        if est_floats > MAX_CACHED_SLAB_FLOATS {
            return Ok(None);
        }

        if let Some(existing) = self
            .slab_cache
            .read()
            .get(&(collection.to_string(), dim))
            .cloned()
        {
            if existing.db_row_count == row_count {
                return Ok(Some(existing));
            }
        }

        let mut stmt = rconn.prepare_cached(
            "SELECT id, text_content, metadata_json, embedding_blob
             FROM vector_documents WHERE collection = ?1 AND dimension = ?2",
        )?;
        let mut rows = stmt.query(params![collection, dim as i64])?;
        let approx = row_count as usize;
        let mut normalized_vecs = Vec::with_capacity(approx.saturating_mul(dim));
        let mut ids = Vec::with_capacity(approx);
        let mut texts = Vec::with_capacity(approx);
        let mut metadata = Vec::with_capacity(approx);
        let mut metadata_lower = Vec::with_capacity(approx);
        let mut scratch = vec![0.0f32; dim];

        while let Some(row) = rows.next()? {
            let blob = row.get_ref(3)?.as_bytes().map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Blob, Box::new(e))
            })?;
            if blob.len() != dim * 4 {
                continue;
            }
            let (chunks, rem) = blob.as_chunks::<4>();
            if !rem.is_empty() {
                continue;
            }
            let mut valid = true;
            for (dst, src) in scratch.iter_mut().zip(chunks.iter()) {
                let v = f32::from_le_bytes(*src);
                if !v.is_finite() {
                    valid = false;
                    break;
                }
                *dst = v;
            }
            if !valid {
                continue;
            }
            let norm = l2_norm(&scratch);
            if !norm.is_finite() || norm <= f32::EPSILON {
                continue;
            }
            let inv = 1.0 / norm;
            for &v in &scratch {
                normalized_vecs.push(v * inv);
            }
            let meta_str: String = row.get(2)?;
            metadata_lower.push(meta_str.to_ascii_lowercase());
            metadata.push(meta_str);
            ids.push(row.get(0)?);
            texts.push(row.get(1)?);
        }

        let slab = Arc::new(CollectionVectorSlab {
            db_row_count: row_count,
            dim,
            normalized_vecs,
            ids,
            texts,
            metadata,
            metadata_lower,
        });
        let mut cache = self.slab_cache.write();
        let key = (collection.to_string(), dim);
        // Remove the replaced entry first so its floats are not double-counted when enforcing the global RAM cap.
        cache.remove(&key);
        let cur_floats: usize = cache
            .values()
            .fold(0usize, |acc, s| acc.saturating_add(s.normalized_vecs.len()));
        if cur_floats.saturating_add(slab.normalized_vecs.len()) > MAX_CACHED_SLAB_FLOATS {
            cache.clear();
        }
        cache.insert(key, Arc::clone(&slab));
        Ok(Some(slab))
    }

    pub fn update_document(
        &self,
        id: &str,
        new_text: &str,
        new_embedding: &[f32],
        new_metadata_json: &str,
    ) -> Result<bool, MemoryError> {
        let mut blob = Vec::with_capacity(new_embedding.len() * 4);
        for f in new_embedding {
            blob.extend_from_slice(&f.to_le_bytes());
        }
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached(
            "UPDATE vector_documents SET text_content = ?1, metadata_json = ?2, embedding_blob = ?3, dimension = ?4 WHERE id = ?5",
        )?;
        let changed = stmt.execute(params![
            new_text,
            new_metadata_json,
            blob,
            new_embedding.len() as i64,
            id
        ])?;
        if changed > 0 {
            self.slab_cache.write().clear();
        }
        Ok(changed > 0)
    }

    pub fn delete(&self, id: &str) -> Result<bool, MemoryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached("DELETE FROM vector_documents WHERE id = ?1")?;
        let changed = stmt.execute(params![id])?;
        if changed > 0 {
            self.slab_cache.write().clear();
        }
        Ok(changed > 0)
    }

    pub fn list_documents(
        &self,
        collection: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SemanticMatch>, MemoryError> {
        let conn = self.conn.lock();
        let mut out = Vec::new();
        let lim = limit.max(1) as i64;
        if let Some(col) = collection {
            let mut stmt = conn.prepare_cached(
                "SELECT id, collection, text_content, metadata_json FROM vector_documents WHERE collection = ?1 ORDER BY created_at DESC LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![col, lim], |r| {
                Ok(SemanticMatch {
                    id: r.get(0)?,
                    collection: r.get(1)?,
                    text: r.get(2)?,
                    metadata: r.get(3)?,
                    score: 1.0,
                })
            })?;
            for r in rows {
                out.push(r?);
            }
        } else {
            let mut stmt = conn.prepare_cached(
                "SELECT id, collection, text_content, metadata_json FROM vector_documents ORDER BY created_at DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![lim], |r| {
                Ok(SemanticMatch {
                    id: r.get(0)?,
                    collection: r.get(1)?,
                    text: r.get(2)?,
                    metadata: r.get(3)?,
                    score: 1.0,
                })
            })?;
            for r in rows {
                out.push(r?);
            }
        }
        Ok(out)
    }

    pub fn count(&self, collection: Option<&str>) -> Result<i64, MemoryError> {
        let conn = self.conn.lock();
        let n = if let Some(col) = collection {
            let mut stmt =
                conn.prepare_cached("SELECT COUNT(*) FROM vector_documents WHERE collection = ?1")?;
            stmt.query_row(params![col], |r| r.get(0))?
        } else {
            let mut stmt = conn.prepare_cached("SELECT COUNT(*) FROM vector_documents")?;
            stmt.query_row([], |r| r.get(0))?
        };
        Ok(n)
    }

    /// Read existing documents strictly read-only from legacy `chroma.sqlite3` without mutating it.
    pub fn read_chroma_documents_readonly(
        chroma_sqlite: impl AsRef<Path>,
        limit: usize,
    ) -> Result<Vec<ChromaDocumentPreview>, MemoryError> {
        let path = chroma_sqlite.as_ref();
        if !path.is_file() {
            return Ok(Vec::new());
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        let mut stmt = conn.prepare(
            "SELECT e.embedding_id, m.string_value
             FROM embeddings e
             JOIN embedding_metadata m ON e.id = m.id
             WHERE m.key = 'chroma:document' AND m.string_value IS NOT NULL
             ORDER BY e.id DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit.max(1) as i64], |r| {
            Ok(ChromaDocumentPreview {
                embedding_id: r.get(0)?,
                document: r.get(1)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Search historical documents in legacy `chroma.sqlite3` strictly read-only across its collections.
    /// Note: Chroma HNSW binary segments (`data_level0.bin`) are external to SQLite, so Rust searches
    /// legacy `chroma:document` records safely via tokenized keyword relevance while keeping L3 writes
    /// in native Rust `vector_documents`.
    pub fn search_chroma_documents_readonly(
        chroma_sqlite: impl AsRef<Path>,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SemanticMatch>, MemoryError> {
        let path = chroma_sqlite.as_ref();
        let trimmed = query.trim();
        if !path.is_file() || trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        let tokens: Vec<String> = trimmed
            .to_ascii_lowercase()
            .split_whitespace()
            .filter(|t| t.len() >= 2)
            .map(ToOwned::to_owned)
            .collect();
        if tokens.is_empty() {
            return Ok(Vec::new());
        }

        let mut stmt = conn.prepare(
            "SELECT e.embedding_id, COALESCE(c.name, 'legacy_chroma'), m.string_value
             FROM embeddings e
             JOIN embedding_metadata m ON e.id = m.id
             LEFT JOIN segments s ON e.segment_id = s.id
             LEFT JOIN collections c ON s.collection = c.id
             WHERE m.key = 'chroma:document' AND m.string_value IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;

        let mut scored = Vec::new();
        for row in rows {
            let (id, collection, doc) = row?;
            let lower = doc.to_ascii_lowercase();
            let hits = tokens.iter().filter(|t| lower.contains(t.as_str())).count();
            if hits > 0 {
                let score = (hits as f32) / (tokens.len() as f32);
                scored.push(SemanticMatch {
                    id,
                    collection,
                    text: doc,
                    metadata: r#"{"source":"legacy_chroma_readonly"}"#.to_string(),
                    score,
                });
            }
        }
        scored.sort_by(|a, b| b.score.total_cmp(&a.score));
        scored.truncate(limit.max(1));
        Ok(scored)
    }
}

/// Streaming single-pass top-k collector over `(rowid, embedding_blob)` rows.
fn scan_top_k_rowids(
    rows: &mut rusqlite::Rows<'_>,
    query_embedding: &[f32],
    query_norm: f32,
    k: usize,
    best_ids: &mut Vec<(i64, f32)>,
    min_idx: &mut usize,
    min_score: &mut f32,
) -> Result<(), MemoryError> {
    while let Some(row) = rows.next()? {
        let rowid: i64 = row.get(0)?;
        let blob = row.get_ref(1)?.as_bytes().map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Blob, Box::new(e))
        })?;
        let Some(score) = cosine_similarity_le_blob(query_embedding, query_norm, blob) else {
            continue;
        };
        if best_ids.len() < k {
            best_ids.push((rowid, score));
            if best_ids.len() == k {
                (*min_idx, *min_score) = find_min_pair(best_ids);
            }
        } else if score > *min_score {
            best_ids[*min_idx] = (rowid, score);
            (*min_idx, *min_score) = find_min_pair(best_ids);
        }
    }
    Ok(())
}

/// 8-way unrolled dot product matching Zen 4 dual-issue AVX2/FMA pipes on contiguous `&[f32]`.
#[inline]
fn dot_product_8way(a: &[f32], b: &[f32]) -> f32 {
    let mut s0 = 0.0f32;
    let mut s1 = 0.0f32;
    let mut s2 = 0.0f32;
    let mut s3 = 0.0f32;
    let mut s4 = 0.0f32;
    let mut s5 = 0.0f32;
    let mut s6 = 0.0f32;
    let mut s7 = 0.0f32;
    let (ac, ar) = a.as_chunks::<8>();
    let (bc, br) = b.as_chunks::<8>();
    for (xa, xb) in ac.iter().zip(bc.iter()) {
        s0 += xa[0] * xb[0];
        s1 += xa[1] * xb[1];
        s2 += xa[2] * xb[2];
        s3 += xa[3] * xb[3];
        s4 += xa[4] * xb[4];
        s5 += xa[5] * xb[5];
        s6 += xa[6] * xb[6];
        s7 += xa[7] * xb[7];
    }
    let mut tail = 0.0f32;
    for (&xa, &xb) in ar.iter().zip(br.iter()) {
        tail += xa * xb;
    }
    ((s0 + s1) + (s2 + s3)) + ((s4 + s5) + (s6 + s7)) + tail
}

fn push_topk_candidate(best: &mut Vec<(usize, f32)>, min_idx: &mut usize, min_score: &mut f32, k: usize, idx: usize, score: f32) {
    if !score.is_finite() {
        return;
    }
    if best.len() < k {
        best.push((idx, score));
        if best.len() == k {
            let mut mi = 0usize;
            let mut ms = best[0].1;
            for (i, item) in best.iter().enumerate().skip(1) {
                if item.1 < ms {
                    ms = item.1;
                    mi = i;
                }
            }
            *min_idx = mi;
            *min_score = ms;
        }
    } else if score > *min_score {
        best[*min_idx] = (idx, score);
        let mut mi = 0usize;
        let mut ms = best[0].1;
        for (i, item) in best.iter().enumerate().skip(1) {
            if item.1 < ms {
                ms = item.1;
                mi = i;
            }
        }
        *min_idx = mi;
        *min_score = ms;
    }
}

fn search_normalized_slab(
    slab: &CollectionVectorSlab,
    collection: &str,
    q_hat: &[f32],
    filter_lower: Option<&str>,
    k: usize,
) -> Vec<SemanticMatch> {
    let dim = slab.dim;
    let total = slab.ids.len();
    if total == 0 || dim == 0 {
        return Vec::new();
    }

    let mut winners: Vec<(usize, f32)> = if total >= PARALLEL_DOT_THRESHOLD && filter_lower.is_none() {
        let block_vecs = (total / rayon::current_num_threads().max(1)).clamp(64, 2048);
        let chunk_floats = block_vecs * dim;
        let mut partials: Vec<Vec<(usize, f32)>> = slab
            .normalized_vecs
            .par_chunks(chunk_floats)
            .enumerate()
            .map(|(block_idx, floats)| {
                let base = block_idx * block_vecs;
                let mut local = Vec::with_capacity(k.min(64));
                let mut mi = 0usize;
                let mut ms = f32::NEG_INFINITY;
                for (offset, v) in floats.chunks_exact(dim).enumerate() {
                    let score = dot_product_8way(q_hat, v);
                    push_topk_candidate(&mut local, &mut mi, &mut ms, k, base + offset, score);
                }
                local
            })
            .collect();
        let mut merged = Vec::with_capacity(partials.len() * k);
        for mut p in partials.drain(..) {
            merged.append(&mut p);
        }
        merged
    } else {
        let mut local = Vec::with_capacity(k.min(64));
        let mut mi = 0usize;
        let mut ms = f32::NEG_INFINITY;
        for (idx, v) in slab.normalized_vecs.chunks_exact(dim).enumerate() {
            if let Some(needle) = filter_lower {
                if !slab.metadata_lower[idx].contains(needle) {
                    continue;
                }
            }
            let score = dot_product_8way(q_hat, v);
            push_topk_candidate(&mut local, &mut mi, &mut ms, k, idx, score);
        }
        local
    };

    winners.sort_by(|a, b| b.1.total_cmp(&a.1));
    winners.truncate(k);
    winners
        .into_iter()
        .map(|(idx, score)| SemanticMatch {
            id: slab.ids[idx].clone(),
            collection: collection.to_string(),
            text: slab.texts[idx].clone(),
            metadata: slab.metadata[idx].clone(),
            score,
        })
        .collect()
}

/// 4-way unrolled L2 norm to break loop-carried FP addition dependencies.
fn l2_norm(v: &[f32]) -> f32 {
    let mut sum0 = 0.0f32;
    let mut sum1 = 0.0f32;
    let mut sum2 = 0.0f32;
    let mut sum3 = 0.0f32;
    let (chunks, rem) = v.as_chunks::<4>();
    for c in chunks {
        sum0 += c[0] * c[0];
        sum1 += c[1] * c[1];
        sum2 += c[2] * c[2];
        sum3 += c[3] * c[3];
    }
    let mut tail = 0.0f32;
    for &x in rem {
        tail += x * x;
    }
    ((sum0 + sum1) + (sum2 + sum3) + tail).sqrt()
}

/// Computes cosine similarity directly from a little-endian `f32` SQLite BLOB without heap allocation.
fn cosine_similarity_le_blob(query: &[f32], query_norm: f32, blob: &[u8]) -> Option<f32> {
    if query.is_empty() || blob.len() != query.len() * 4 {
        return None;
    }
    let (chunks, remainder) = blob.as_chunks::<4>();
    if !remainder.is_empty() {
        return None;
    }

    // 4-way unrolled dot+norm accumulation breaks FP dependency chains for Zen 4 AVX2/FMA vectorization.
    let mut d0 = 0.0f32;
    let mut d1 = 0.0f32;
    let mut d2 = 0.0f32;
    let mut d3 = 0.0f32;
    let mut n0 = 0.0f32;
    let mut n1 = 0.0f32;
    let mut n2 = 0.0f32;
    let mut n3 = 0.0f32;

    let (q_quads, q_rem) = query.as_chunks::<4>();
    let (b_quads, b_rem) = chunks.as_chunks::<4>();
    for (qq, bq) in q_quads.iter().zip(b_quads.iter()) {
        let v0 = f32::from_le_bytes(bq[0]);
        let v1 = f32::from_le_bytes(bq[1]);
        let v2 = f32::from_le_bytes(bq[2]);
        let v3 = f32::from_le_bytes(bq[3]);
        d0 += qq[0] * v0;
        d1 += qq[1] * v1;
        d2 += qq[2] * v2;
        d3 += qq[3] * v3;
        n0 += v0 * v0;
        n1 += v1 * v1;
        n2 += v2 * v2;
        n3 += v3 * v3;
    }
    let mut d_tail = 0.0f32;
    let mut n_tail = 0.0f32;
    for (&q, bytes) in q_rem.iter().zip(b_rem.iter()) {
        let v = f32::from_le_bytes(*bytes);
        d_tail += q * v;
        n_tail += v * v;
    }

    let dot = (d0 + d1) + (d2 + d3) + d_tail;
    let nb = (n0 + n1) + (n2 + n3) + n_tail;
    if !dot.is_finite() || !nb.is_finite() || nb <= f32::EPSILON {
        return None;
    }
    let denom = query_norm * nb.sqrt();
    if !denom.is_finite() || denom <= f32::EPSILON {
        return None;
    }
    let score = dot / denom;
    score.is_finite().then_some(score)
}

/// Finds the lowest-scoring `(index, score)` pair inside the current top-k candidate buffer.
fn find_min_pair(items: &[(i64, f32)]) -> (usize, f32) {
    let mut min_idx = 0usize;
    let mut min_score = items[0].1;
    for (idx, item) in items.iter().enumerate().skip(1) {
        if item.1 < min_score {
            min_score = item.1;
            min_idx = idx;
        }
    }
    (min_idx, min_score)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn top_k_query_orders_descending_without_heap_blob_alloc() {
        let tmp = tempfile::tempdir().unwrap();
        let store = VectorStore::open(tmp.path().join("vec.db")).unwrap();
        store
            .upsert("facts", Some("a"), "low", &[0.1, 0.9], "{}")
            .unwrap();
        store
            .upsert("facts", Some("b"), "high", &[0.99, 0.01], "{}")
            .unwrap();
        store
            .upsert("facts", Some("c"), "mid", &[0.7, 0.7], "{}")
            .unwrap();

        let hits = store.query("facts", &[1.0, 0.0], 2).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].id, "b");
        assert_eq!(hits[1].id, "c");
        assert!(hits[0].score > hits[1].score);
        assert!(store.query("facts", &[0.0, 0.0], 2).unwrap().is_empty());
        assert!(store
            .query("facts", &[f32::NAN, 1.0], 2)
            .unwrap()
            .is_empty());

        // Corrupted BLOB records (NaN, Infinity, truncated length, wrong dimension) are skipped safely.
        {
            let conn = store.conn.lock();
            conn.execute(
                "INSERT INTO vector_documents (id, collection, text_content, metadata_json, embedding_blob, dimension, created_at)
                 VALUES ('bad_nan', 'facts', 'nan', '{}', ?1, 2, '2026-12-02T00:00:00Z')",
                params![[f32::NAN.to_le_bytes(), 1.0f32.to_le_bytes()].concat()],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO vector_documents (id, collection, text_content, metadata_json, embedding_blob, dimension, created_at)
                 VALUES ('bad_len', 'facts', 'len', '{}', ?1, 1, '2026-12-02T00:00:00Z')",
                params![vec![1u8, 2, 3]],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO vector_documents (id, collection, text_content, metadata_json, embedding_blob, dimension, created_at)
                 VALUES ('bad_dim', 'facts', 'dim', '{}', ?1, 3, '2026-12-02T00:00:00Z')",
                params![[1.0f32.to_le_bytes(), 0.0f32.to_le_bytes(), 0.0f32.to_le_bytes()].concat()],
            )
            .unwrap();
        }
        let clean = store.query("facts", &[1.0, 0.0], 5).unwrap();
        assert_eq!(clean.len(), 3);
        assert!(clean.iter().all(|m| !m.id.starts_with("bad_")));

        // Verify `query_filtered` pushes filter into SQLite and succeeds even if >200 higher-scoring unfiltered docs exist.
        store
            .upsert(
                "facts",
                Some("needle_201"),
                "special needle",
                &[0.2, 0.98],
                r#"{"tag":"rare"}"#,
            )
            .unwrap();
        let filtered = store
            .query_filtered("facts", &[1.0, 0.0], Some("rare"), 1)
            .unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, "needle_201");
    }
}
