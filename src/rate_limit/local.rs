use std::num::NonZeroU32;

use dashmap::DashMap;
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};

type Limiters = DashMap<String, DefaultDirectRateLimiter>;

#[derive(Default)]
pub struct LocalRateLimiter {
    backend_limiters: Limiters,
    client_limiters: Limiters,
    read_limiters: Limiters,
}

impl LocalRateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    fn check(map: &Limiters, key: &str, max_per_sec: i64, count: usize) -> bool {
        if max_per_sec <= 0 || count == 0 {
            return true;
        }
        let limiter = map.get(key).unwrap_or_else(|| {
            map.entry(key.to_owned())
                .or_insert_with(|| {
                    let n = u32::try_from(max_per_sec).unwrap_or(u32::MAX);
                    RateLimiter::direct(Quota::per_second(
                        NonZeroU32::new(n).expect("positive limit"),
                    ))
                })
                .downgrade()
        });
        if count == 1 {
            return limiter.check().is_ok();
        }
        let Some(cost) = u32::try_from(count).ok().and_then(NonZeroU32::new) else {
            return false;
        };
        matches!(limiter.check_n(cost), Ok(Ok(())))
    }

    pub fn check_backend_event(&self, app_id: &str, max_per_sec: i64) -> bool {
        self.check_backend_events(app_id, max_per_sec, 1)
    }

    /// Reserve the whole batch atomically. A rejected batch consumes no tokens.
    pub fn check_backend_events(&self, app_id: &str, max_per_sec: i64, count: usize) -> bool {
        Self::check(&self.backend_limiters, app_id, max_per_sec, count)
    }

    pub fn check_client_event(&self, socket_id: &str, max_per_sec: i64) -> bool {
        Self::check(&self.client_limiters, socket_id, max_per_sec, 1)
    }

    pub fn check_read_request(&self, app_id: &str, max_per_sec: i64) -> bool {
        Self::check(&self.read_limiters, app_id, max_per_sec, 1)
    }

    pub fn remove_socket(&self, socket_id: &str) {
        self.client_limiters.remove(socket_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_limits_allow_events_and_oversized_batches_consume_nothing() {
        let rl = LocalRateLimiter::new();
        assert!(rl.check_backend_event("app", 1i64 << 32));
        assert!(rl.check_client_event("socket", i64::MAX));
        assert!(rl.check_read_request("app", 1i64 << 33));
        assert!(!rl.check_backend_events("small", 1, usize::MAX));
        assert!(rl.check_backend_event("small", 1));
    }

    #[test]
    fn unlimited_and_empty_batches_need_no_limiter() {
        let rl = LocalRateLimiter::new();
        for limit in [-1, 0] {
            assert!(rl.check_backend_events("app", limit, usize::MAX));
            assert!(rl.check_client_event("socket", limit));
            assert!(rl.check_read_request("app", limit));
        }
        assert!(rl.check_backend_events("app", 1, 0));
        assert!(rl.backend_limiters.is_empty());
        assert!(rl.client_limiters.is_empty());
        assert!(rl.read_limiters.is_empty());
    }

    #[test]
    fn test_rate_limit_enforced() {
        let rl = LocalRateLimiter::new();
        assert!(rl.check_backend_event("app1", 3));
        assert!(!rl.check_backend_events("app1", 3, 3));
        assert!(rl.check_backend_events("app1", 3, 2));
        assert!(!rl.check_backend_event("app1", 3));
    }

    #[test]
    fn test_different_apps_independent() {
        let rl = LocalRateLimiter::new();
        assert!(rl.check_backend_event("app1", 1));
        assert!(rl.check_backend_event("app2", 1));
    }

    #[test]
    fn test_remove_socket() {
        let rl = LocalRateLimiter::new();
        assert!(rl.check_client_event("socket", 1));
        assert!(!rl.check_client_event("socket", 1));
        assert!(rl.check_read_request("socket", 1));
        rl.remove_socket("socket");
        assert!(rl.check_client_event("socket", 1));
        assert!(!rl.check_read_request("socket", 1));
    }
}
