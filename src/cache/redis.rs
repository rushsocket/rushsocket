use async_trait::async_trait;
use redis::AsyncCommands;

use super::CacheDriver;

pub struct RedisCache {
    pool: deadpool_redis::Pool,
    prefix: String,
}

impl RedisCache {
    pub fn new(redis_url: &str, prefix: &str) -> Result<Self, deadpool_redis::CreatePoolError> {
        let cfg = deadpool_redis::Config::from_url(redis_url);
        let pool = cfg.create_pool(Some(deadpool_redis::Runtime::Tokio1))?;
        Ok(Self {
            pool,
            prefix: prefix.to_string(),
        })
    }

    fn namespaced(&self, key: &str) -> String {
        format!("{}:{key}", self.prefix)
    }

    async fn connection(&self) -> Option<deadpool_redis::Connection> {
        self.pool
            .get()
            .await
            .inspect_err(|e| tracing::warn!("Redis cache connection failed: {e}"))
            .ok()
    }
}

#[async_trait]
impl CacheDriver for RedisCache {
    async fn get(&self, key: &str) -> Option<String> {
        self.connection()
            .await?
            .get::<_, Option<String>>(self.namespaced(key))
            .await
            .unwrap_or_else(|e| {
                tracing::warn!("Redis cache read failed: {e}");
                None
            })
    }

    async fn set(&self, key: &str, value: &str, ttl_secs: u64) {
        let Some(mut conn) = self.connection().await else {
            return;
        };
        let key = self.namespaced(key);
        let result: redis::RedisResult<()> = if ttl_secs == 0 {
            conn.del(key).await
        } else {
            conn.set_ex(key, value, ttl_secs).await
        };
        if let Err(e) = result {
            tracing::warn!("Redis cache write failed: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn zero_ttl_removes_the_previous_namespaced_value() -> anyhow::Result<()> {
        let Ok(url) = std::env::var("REDIS_URL") else {
            return Ok(());
        };
        let prefix = uuid::Uuid::new_v4().to_string();
        let cache = RedisCache::new(&url, &prefix)?;
        let key = "cache:app:private-cache-room";
        let mut conn = redis::Client::open(url)?
            .get_multiplexed_async_connection()
            .await?;
        let stored = format!("{prefix}:{key}");

        cache.set(key, "previous", 60).await;
        assert_eq!(conn.get::<_, String>(&stored).await?, "previous");
        assert_eq!(cache.get(key).await.as_deref(), Some("previous"));

        cache.set(key, "new", 0).await;
        assert_eq!(cache.get(key).await, None);
        assert!(!conn.exists::<_, bool>(&stored).await?);
        Ok(())
    }
}
