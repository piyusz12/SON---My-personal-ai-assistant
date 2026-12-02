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
    db_path: PathBuf,
    lock: Mutex<()>,
}

impl VectorStore {
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self, MemoryError> {
        let path = db_path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let store = Self {
            db_path: path,
            lock: Mutex::new(()),
        };
        store.init_schema()?;
        Ok(store)
    }

    fn init_schema(&self) -> Result<(), MemoryError> {
        let _guard = self.lock.lock();
        let conn = Connection::open(&self.db_path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS vector_documents (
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
        let _guard = self.lock.lock();
        let conn = Connection::open(&self.db_path)?;
        conn.execute(
            "INSERT OR REPLACE INTO vector_documents
             (id, collection, text_content, metadata_json, embedding_blob, dimension, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                doc_id,
                collection,
                text,
                metadata_json,
                blob,
                embedding.len() as i64,
                now
            ],
        )?;
        Ok(doc_id)
    }

    pub fn query(
        &self,
        collection: &str,
        query_embedding: &[f32],
        top_k: usize,
    ) -> Result<Vec<SemanticMatch>, MemoryError> {
        let _guard = self.lock.lock();
        let conn = Connection::open(&self.db_path)?;
        let mut stmt = conn.prepare(
            "SELECT id, text_content, metadata_json, embedding_blob FROM vector_documents WHERE collection = ?1",
        )?;
        let rows = stmt.query_map(params![collection], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Vec<u8>>(3)?,
            ))
        })?;

        let mut scored = Vec::new();
        for row in rows {
            let (id, text, metadata, blob) = row?;
            let vec = decode_f32_blob(&blob);
            if vec.len() == query_embedding.len() && !vec.is_empty() {
                let score = cosine_similarity(query_embedding, &vec);
                scored.push(SemanticMatch {
                    id,
                    collection: collection.to_string(),
                    text,
                    metadata,
                    score,
                });
            }
        }
        scored.sort_by(|a, b| b.score.total_cmp(&a.score));
        scored.truncate(top_k.max(1));
        Ok(scored)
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
        let _guard = self.lock.lock();
        let conn = Connection::open(&self.db_path)?;
        let changed = conn.execute(
            "UPDATE vector_documents SET text_content = ?1, metadata_json = ?2, embedding_blob = ?3, dimension = ?4 WHERE id = ?5",
            params![new_text, new_metadata_json, blob, new_embedding.len() as i64, id],
        )?;
        Ok(changed > 0)
    }

    pub fn delete(&self, id: &str) -> Result<bool, MemoryError> {
        let _guard = self.lock.lock();
        let conn = Connection::open(&self.db_path)?;
        let changed = conn.execute("DELETE FROM vector_documents WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }

    pub fn list_documents(
        &self,
        collection: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SemanticMatch>, MemoryError> {
        let _guard = self.lock.lock();
        let conn = Connection::open(&self.db_path)?;
        let mut out = Vec::new();
        let lim = limit.max(1) as i64;
        if let Some(col) = collection {
            let mut stmt = conn.prepare(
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
            let mut stmt = conn.prepare(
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
        let _guard = self.lock.lock();
        let conn = Connection::open(&self.db_path)?;
        let n = if let Some(col) = collection {
            conn.query_row(
                "SELECT COUNT(*) FROM vector_documents WHERE collection = ?1",
                params![col],
                |r| r.get(0),
            )?
        } else {
            conn.query_row("SELECT COUNT(*) FROM vector_documents", [], |r| r.get(0))?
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

fn decode_f32_blob(blob: &[u8]) -> Vec<f32> {
    let mut out = Vec::with_capacity(blob.len() / 4);
    for chunk in blob.as_chunks::<4>().0 {
        out.push(f32::from_le_bytes(*chunk));
    }
    out
}

fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom <= f32::EPSILON {
        0.0
    } else {
        dot / denom
    }
}
