use lru::LruCache;
use parking_lot::Mutex;
use std::num::NonZeroUsize;

/// Thread-safe byte-bounded LRU cache replicating Python `core/cache.py`
/// (`EmbeddingCache` / `CodeChunkCache`) using `lru` in pure Rust.
#[derive(Debug)]
pub struct ByteBoundedLruCache<V> {
    inner: Mutex<InnerCache<V>>,
}

#[derive(Debug)]
struct InnerCache<V> {
    map: LruCache<String, (V, usize)>,
    current_bytes: usize,
    max_bytes: usize,
    hits: u64,
    misses: u64,
}

impl<V: Clone> ByteBoundedLruCache<V> {
    pub fn new(max_bytes: usize, max_entries: usize) -> Self {
        let cap = NonZeroUsize::new(max_entries.max(1)).unwrap_or(NonZeroUsize::MIN);
        Self {
            inner: Mutex::new(InnerCache {
                map: LruCache::new(cap),
                current_bytes: 0,
                max_bytes: max_bytes.max(1024),
                hits: 0,
                misses: 0,
            }),
        }
    }

    pub fn get(&self, key: &str) -> Option<V> {
        let mut guard = self.inner.lock();
        if let Some((val, _)) = guard.map.get(key) {
            let cloned = val.clone();
            guard.hits += 1;
            Some(cloned)
        } else {
            guard.misses += 1;
            None
        }
    }

    pub fn put(&self, key: impl Into<String>, value: V, size_bytes: usize) {
        let mut guard = self.inner.lock();
        let k = key.into();
        let bounded_item_bytes = size_bytes.max(1);
        if bounded_item_bytes > guard.max_bytes {
            return;
        }
        if let Some((_, old_bytes)) = guard.map.pop(&k) {
            guard.current_bytes = guard.current_bytes.saturating_sub(old_bytes);
        }
        while guard.current_bytes + bounded_item_bytes > guard.max_bytes {
            if let Some((_, (_, evicted_bytes))) = guard.map.pop_lru() {
                guard.current_bytes = guard.current_bytes.saturating_sub(evicted_bytes);
            } else {
                break;
            }
        }
        guard.current_bytes += bounded_item_bytes;
        if let Some((_, (_, old_bytes))) = guard.map.push(k, (value, bounded_item_bytes)) {
            guard.current_bytes = guard.current_bytes.saturating_sub(old_bytes);
        }
    }

    pub fn stats(&self) -> (usize, usize, u64, u64) {
        let guard = self.inner.lock();
        (
            guard.map.len(),
            guard.current_bytes,
            guard.hits,
            guard.misses,
        )
    }
}
