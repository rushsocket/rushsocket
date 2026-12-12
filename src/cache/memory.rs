use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use dashmap::DashMap;

use super::CacheDriver;

struct CacheEntry {
    value: String,
    expires_at: Instant,
}

pub struct MemoryCache {
    store: Arc<DashMap<String, CacheEntry>>,
}

impl MemoryCache {
    /// Spawns a Tokio cleanup task; not Default because that would require a runtime.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let store = Arc::new(DashMap::new());
        // The cleanup timer must not keep a discarded cache alive.
        let weak = Arc::downgrade(&store);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(60)).await;
                let Some(store) = weak.upgrade() else {
                    return;
                };
                let now = Instant::now();
                store.retain(|_: &String, v: &mut CacheEntry| v.expires_at > now);
            }
        });
        Self { store }
    }
}

#[async_trait]
impl CacheDriver for MemoryCache {
    async fn get(&self, key: &str) -> Option<String> {
        self.store.get(key).and_then(|entry| {
            if entry.expires_at > Instant::now() {
                Some(entry.value.clone())
            } else {
                None
            }
        })
    }

    async fn set(&self, key: &str, value: &str, ttl_secs: u64) {
        self.store.insert(
            key.to_string(),
            CacheEntry {
                value: value.to_string(),
                expires_at: Instant::now() + Duration::from_secs(ttl_secs),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn dropping_cache_releases_entries_while_runtime_is_alive() {
        let cache = MemoryCache::new();
        cache.set("k", "event", 3600).await;
        let store = Arc::downgrade(&cache.store);
        drop(cache);
        assert!(store.upgrade().is_none());
    }
}
