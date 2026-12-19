use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use dashmap::DashMap;

use super::CacheDriver;

struct CacheEntry {
    value: String,
    expires_at: Instant,
}

#[derive(Default)]
pub struct MemoryCache {
    store: OnceLock<Arc<DashMap<String, CacheEntry>>>,
}

impl MemoryCache {
    pub fn new() -> Self {
        Self::default()
    }

    // Only caches with entries need a timer. Construction requires no runtime.
    fn new_store() -> Arc<DashMap<String, CacheEntry>> {
        let store = Arc::new(DashMap::<String, CacheEntry>::new());
        let weak = Arc::downgrade(&store);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(60)).await;
                let Some(store) = weak.upgrade() else {
                    return;
                };
                let now = Instant::now();
                store.retain(|_, v| v.expires_at > now);
            }
        });
        store
    }
}

#[async_trait]
impl CacheDriver for MemoryCache {
    async fn get(&self, key: &str) -> Option<String> {
        let entry = self.store.get()?.get(key)?;
        (entry.expires_at > Instant::now()).then(|| entry.value.clone())
    }

    async fn set(&self, key: &str, value: &str, ttl_secs: u64) {
        if ttl_secs == 0 {
            if let Some(store) = self.store.get() {
                store.remove(key);
            }
            return;
        }
        self.store.get_or_init(Self::new_store).insert(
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

    #[test]
    fn construction_needs_no_runtime() {
        let cache = MemoryCache::new();
        assert!(cache.store.get().is_none());
    }

    #[tokio::test]
    async fn zero_ttl_removes_the_entry_without_allocating_a_store() {
        let cache = MemoryCache::default();
        cache.set("k", "unused", 0).await;
        assert!(cache.store.get().is_none());
        cache.set("k", "previous", 60).await;
        cache.set("k", "expired", 0).await;
        assert_eq!(cache.get("k").await, None);
        assert!(cache.store.get().unwrap().is_empty());
        cache.set("k", "fresh", 60).await;
        assert_eq!(cache.get("k").await.as_deref(), Some("fresh"));
    }

    #[tokio::test]
    async fn dropping_cache_releases_entries_while_runtime_is_alive() {
        let cache = MemoryCache::new();
        cache.set("k", "event", 3600).await;
        let store = Arc::downgrade(cache.store.get().unwrap());
        drop(cache);
        assert!(store.upgrade().is_none());
    }
}
