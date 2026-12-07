//! Workspace source file scanner, line-window chunker, and mtime-validated cache (`CodebaseIndexer`).
//!
//! Role in SON: Owned by `MemoryManager` to split supported workspace source files into
//! overlapping 80-line `CodeChunk` segments for semantic indexing or code context retrieval.
//! Invariants:
//! - Skips build/VCS directories (`IGNORED_DIRS`) and files larger than 512 KiB.
//! - Cache entries are validated against `(mtime_nanos, file_len)` before reusing chunks.
//! - Chunk IDs are deterministic SHA-256 hashes of `(path, start_line)`.

use crate::cache::ByteBoundedLruCache;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use walkdir::{DirEntry, WalkDir};

const IGNORED_DIRS: &[&str] = &[
    ".git",
    ".venv",
    "venv",
    "target",
    "node_modules",
    "__pycache__",
    "bin",
    "obj",
    "dist",
    "build",
];

const SUPPORTED_EXTENSIONS: &[&str] = &[
    "rs", "toml", "cs", "xaml", "py", "json", "md", "yaml", "yml", "ps1", "bat",
];

/// A 1-indexed overlapping line window extracted from a workspace source file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeChunk {
    pub id: String,
    pub path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub content: String,
}

/// Cached chunk list tagged with file metadata for staleness detection.
#[derive(Debug, Clone)]
struct CachedCodeChunks {
    mtime_nanos: u128,
    file_len: u64,
    chunks: Vec<CodeChunk>,
}

/// Fast native Rust codebase chunker & mtime-validated LRU cache replacing Python `codebase.py`.
#[derive(Debug)]
pub struct CodebaseIndexer {
    cache: ByteBoundedLruCache<CachedCodeChunks>,
}

impl Default for CodebaseIndexer {
    fn default() -> Self {
        Self::new(64 * 1024 * 1024)
    }
}

impl CodebaseIndexer {
    pub fn new(cache_bytes: usize) -> Self {
        Self {
            cache: ByteBoundedLruCache::new(cache_bytes, 2000),
        }
    }

    /// Walks `root` up to `max_files` supported files, returning cached or freshly chunked segments.
    pub fn scan_workspace(&self, root: impl AsRef<Path>, max_files: usize) -> Vec<CodeChunk> {
        let root_path = root.as_ref();
        let mut chunks = Vec::new();
        let mut file_count = 0usize;

        for entry in WalkDir::new(root_path)
            .into_iter()
            .filter_entry(|e| !is_ignored(e))
            .flatten()
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let Some(ext) = entry.path().extension().and_then(|s| s.to_str()) else {
                continue;
            };
            if !SUPPORTED_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()) {
                continue;
            }
            file_count += 1;
            if file_count > max_files {
                break;
            }
            chunks.extend(self.chunk_file(entry.path()));
        }

        chunks
    }

    /// Reads and splits a single file into 80-line chunks (with 10-line overlap), using the LRU cache if unchanged.
    pub fn chunk_file(&self, path: &Path) -> Vec<CodeChunk> {
        let Ok(meta) = fs::metadata(path) else {
            return Vec::new();
        };
        let file_len = meta.len();
        // Skip large/generated artifacts (> 512 KiB) to avoid blowing cache or embedding budgets.
        if file_len > 512 * 1024 {
            return Vec::new();
        }
        let mtime_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());

        let path_str = path.display().to_string();
        // Fast path: reuse cached chunks when both modification timestamp and byte length match.
        if let Some(cached) = self.cache.get(&path_str) {
            if cached.mtime_nanos == mtime_nanos && cached.file_len == file_len {
                return cached.chunks;
            }
        }
        let Ok(raw) = fs::read_to_string(path) else {
            return Vec::new();
        };
        if raw.len() > 512 * 1024 {
            return Vec::new();
        }
        let lines: Vec<&str> = raw.lines().collect();
        let mut chunks = Vec::new();
        // Slide an 80-line window with 10-line overlap so symbols spanning boundaries stay searchable.
        let chunk_lines = 80usize;
        let overlap = 10usize;
        let mut start = 0usize;

        while start < lines.len() {
            let end = (start + chunk_lines).min(lines.len());
            let content = lines[start..end].join("\n");
            let mut h = Sha256::new();
            h.update(path_str.as_bytes());
            h.update(start.to_le_bytes());
            let digest = h.finalize();
            let mut id = String::with_capacity(digest.len() * 2);
            for b in digest {
                use std::fmt::Write;
                let _ = write!(&mut id, "{b:02x}");
            }
            chunks.push(CodeChunk {
                id,
                path: path_str.clone(),
                start_line: start + 1,
                end_line: end,
                content,
            });
            if end == lines.len() {
                break;
            }
            start = end.saturating_sub(overlap);
        }

        self.cache.put(
            path_str,
            CachedCodeChunks {
                mtime_nanos,
                file_len,
                chunks: chunks.clone(),
            },
            raw.len(),
        );
        chunks
    }
}

fn is_ignored(entry: &DirEntry) -> bool {
    entry.file_type().is_dir()
        && entry
            .file_name()
            .to_str()
            .is_some_and(|n| IGNORED_DIRS.contains(&n))
}
