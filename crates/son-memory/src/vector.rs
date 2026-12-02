use crate::structured::MemoryError;
use chrono::Local;
use parking_lot::Mutex;
use rusqlite::{params, Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SemanticMatch {
    pub id: String,
    pub collection: String,
    pub text: String,
    pub metadata: String,
    pub score: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChromaDocumentPreview {
    pub embedding_id: String,
    pub document: String,
}

/// Native Rust L3 vector store backed by SQLite + exact cosine similarity,
/// plus read-only compatibility reader for legacy `chroma.sqlite3`.
#[derive(Debug)]
pub struct VectorStore {
    #[allow(dead_code)]
    db_path: PathBuf,
    conn: Mutex<Connection>,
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
             PRAGMA cache_size = 10000;
             PRAGMA busy_timeout = 5000;
             PRAGMA mmap_size = 67108864;",
        )?;
        let store = Self {
            db_path: path,
            conn: Mutex::new(conn),
        };
        store.init_schema()?;
        Ok(store)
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
        Ok(doc_id)
    }

    pub fn query(
        &self,
        collection: &str,
        query_embedding: &[f32],
        top_k: usize,
    ) -> Result<Vec<SemanticMatch>, MemoryError> {
        if query_embedding.is_empty() {
            return Ok(Vec::new());
        }
        let query_norm = l2_norm(query_embedding);
        if query_norm <= f32::EPSILON {
            return Ok(Vec::new());
        }
        let k = top_k.max(1);

        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached(
            "SELECT id, text_content, metadata_json, embedding_blob FROM vector_documents WHERE collection = ?1",
        )?;
        let mut rows = stmt.query(params![collection])?;

        // Track only the top-k highest scoring entries without heap-allocating `Vec<f32>` or
        // materializing `String` columns for rows below the current top-k threshold.
        let mut best: Vec<SemanticMatch> = Vec::with_capacity(k.min(64));
        let mut min_idx = 0usize;
        let mut min_score = f32::NEG_INFINITY;

        while let Some(row) = rows.next()? {
            let blob = row.get_ref(3)?.as_bytes().map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    3,
                    rusqlite::types::Type::Blob,
                    Box::new(e),
                )
            })?;
            let Some(score) = cosine_similarity_le_blob(query_embedding, query_norm, blob) else {
                continue;
            };
            if best.len() < k {
                best.push(SemanticMatch {
                    id: row.get(0)?,
                    collection: collection.to_string(),
                    text: row.get(1)?,
                    metadata: row.get(2)?,
                    score,
                });
                if best.len() == k {
                    (min_idx, min_score) = find_min_score(&best);
                }
            } else if score > min_score {
                best[min_idx] = SemanticMatch {
                    id: row.get(0)?,
                    collection: collection.to_string(),
                    text: row.get(1)?,
                    metadata: row.get(2)?,
                    score,
                };
                (min_idx, min_score) = find_min_score(&best);
            }
        }
        best.sort_by(|a, b| b.score.total_cmp(&a.score));
        Ok(best)
    }

    pub fn query_filtered(
        &self,
        collection: &str,
        query_embedding: &[f32],
        metadata_filter_substr: Option<&str>,
        top_k: usize,
    ) -> Result<Vec<SemanticMatch>, MemoryError> {
        let all = self.query(collection, query_embedding, 200)?;
        let mut filtered: Vec<SemanticMatch> = match metadata_filter_substr {
            Some(pat) if !pat.trim().is_empty() => {
                let needle = pat.to_ascii_lowercase();
                all.into_iter()
                    .filter(|m| m.metadata.to_ascii_lowercase().contains(&needle))
                    .collect()
            }
            _ => all,
        };
        filtered.truncate(top_k.max(1));
        Ok(filtered)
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
        Ok(changed > 0)
    }

    pub fn delete(&self, id: &str) -> Result<bool, MemoryError> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare_cached("DELETE FROM vector_documents WHERE id = ?1")?;
        let changed = stmt.execute(params![id])?;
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

fn l2_norm(v: &[f32]) -> f32 {
    let mut sum = 0.0f32;
    for &x in v {
        sum += x * x;
    }
    sum.sqrt()
}

fn cosine_similarity_le_blob(query: &[f32], query_norm: f32, blob: &[u8]) -> Option<f32> {
    if blob.len() != query.len() * 4 || query.is_empty() {
        return None;
    }
    let (chunks, remainder) = blob.as_chunks::<4>();
    if !remainder.is_empty() {
        return None;
    }
    let mut dot = 0.0f32;
    let mut nb = 0.0f32;
    for (&q, bytes) in query.iter().zip(chunks.iter()) {
        let v = f32::from_le_bytes(*bytes);
        dot += q * v;
        nb += v * v;
    }
    let denom = query_norm * nb.sqrt();
    if denom <= f32::EPSILON {
        Some(0.0)
    } else {
        Some(dot / denom)
    }
}

fn find_min_score(items: &[SemanticMatch]) -> (usize, f32) {
    let mut min_idx = 0usize;
    let mut min_score = items[0].score;
    for (idx, item) in items.iter().enumerate().skip(1) {
        if item.score < min_score {
            min_score = item.score;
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
    }
}
