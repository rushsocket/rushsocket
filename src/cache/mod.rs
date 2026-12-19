pub mod memory;
pub mod redis;

use async_trait::async_trait;

pub(crate) fn channel_key(app_id: &str, channel: &str) -> String {
    format!("cache:{app_id}:{channel}")
}

#[async_trait]
pub trait CacheDriver: Send + Sync + 'static {
    async fn get(&self, key: &str) -> Option<String>;
    /// A zero TTL invalidates any previous value immediately.
    async fn set(&self, key: &str, value: &str, ttl_secs: u64);
}
