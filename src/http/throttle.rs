//! Failed REST authentication is accounted separately from signed request quotas.
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use parking_lot::RwLock;

use crate::metrics::Metrics;

const MINUTE: Duration = Duration::from_secs(60);
const MAX_PEERS: usize = 16_384;

struct Buckets {
    // One timestamp per peer: the instant its full burst capacity returns.
    // None is a shared bucket for overflow and embedded routers without ConnectInfo.
    full_at: HashMap<Option<IpAddr>, Instant>,
    next_cleanup: Instant,
}

impl Buckets {
    fn key(&self, peer: Option<IpAddr>) -> Option<IpAddr> {
        if self.full_at.len() >= MAX_PEERS && !self.full_at.contains_key(&peer) {
            None
        } else {
            peer
        }
    }
}

pub(super) struct AuthGuard {
    metrics: Arc<Metrics>,
    refill: Option<Duration>,
    buckets: RwLock<Buckets>,
}

impl AuthGuard {
    pub(super) fn new(metrics: Arc<Metrics>, limit: u32) -> Self {
        Self {
            metrics,
            refill: MINUTE.checked_div(limit),
            buckets: RwLock::new(Buckets {
                full_at: HashMap::new(),
                next_cleanup: Instant::now() + MINUTE,
            }),
        }
    }

    fn retry_after(&self, peer: Option<IpAddr>, now: Instant) -> Option<Duration> {
        let refill = self.refill?;
        let buckets = self.buckets.read();
        let full = *buckets.full_at.get(&buckets.key(peer))?;
        let wait = (full + refill).saturating_duration_since(now + MINUTE);
        (!wait.is_zero()).then_some(wait)
    }

    fn failure(&self, peer: Option<IpAddr>, now: Instant) {
        self.metrics.http_auth_failures.fetch_add(1, Relaxed);
        let Some(refill) = self.refill else { return };
        let mut buckets = self.buckets.write();
        if now >= buckets.next_cleanup {
            buckets.full_at.retain(|_, full| *full > now);
            buckets.next_cleanup = now + MINUTE;
        }
        let key = buckets.key(peer);
        let full = buckets.full_at.entry(key).or_insert(now);
        // Concurrent attempts already in flight cannot extend the block indefinitely.
        let ceiling = now + MINUTE;
        if *full + refill <= ceiling {
            *full = (*full).max(now) + refill;
            if *full + refill > ceiling {
                tracing::warn!(?peer, "HTTP authentication failure limit reached");
            }
        }
    }
}

pub(super) async fn enforce(
    State(guard): State<Arc<AuthGuard>>,
    request: Request,
    next: Next,
) -> Response {
    // A forwarding header is not proof of client identity. Proxies should also
    // enforce their own per-client limits before forwarding to this listener.
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|addr| addr.0.ip().to_canonical());
    if let Some(wait) = guard.retry_after(peer, Instant::now()) {
        guard.metrics.http_auth_throttled.fetch_add(1, Relaxed);
        let seconds = wait.as_secs() + u64::from(wait.subsec_nanos() != 0);
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, seconds.to_string())],
            Json(serde_json::json!({"error":"Rate limit exceeded"})),
        )
            .into_response();
    }
    let response = next.run(request).await;
    if response.status() == StatusCode::UNAUTHORIZED {
        guard.failure(peer, Instant::now());
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replenishes_one_attempt_at_a_time_and_removes_idle_peers() {
        let guard = AuthGuard::new(Arc::new(Metrics::new()), 2);
        let peer = Some(IpAddr::from([192, 0, 2, 1]));
        let now = Instant::now();
        guard.failure(peer, now);
        assert_eq!(guard.retry_after(peer, now), None);
        guard.failure(peer, now);
        assert_eq!(guard.retry_after(peer, now), Some(MINUTE / 2));
        guard.failure(peer, now + Duration::from_secs(1));
        assert_eq!(guard.retry_after(peer, now + MINUTE / 2), None);
        guard.failure(None, now + MINUTE);
        assert!(!guard.buckets.read().full_at.contains_key(&peer));
    }

    #[test]
    fn bounded_overflow_bucket_throttles_without_evicting_active_peers() {
        let guard = AuthGuard::new(Arc::new(Metrics::new()), 1);
        let now = Instant::now();
        let peer = |n: u32| Some(IpAddr::from(n.to_be_bytes()));
        for i in 0..MAX_PEERS as u32 + 10 {
            guard.failure(peer(i), now);
        }
        assert_eq!(guard.buckets.read().full_at.len(), MAX_PEERS + 1);
        assert_eq!(guard.retry_after(peer(1), now), Some(MINUTE));
        assert_eq!(guard.retry_after(peer(u32::MAX), now), Some(MINUTE));
    }

    #[test]
    fn disabled_throttle_counts_failures_without_storing_peers() {
        let guard = AuthGuard::new(Arc::new(Metrics::new()), 0);
        let now = Instant::now();
        guard.failure(None, now);
        assert_eq!(guard.metrics.http_auth_failures.load(Relaxed), 1);
        assert_eq!(guard.retry_after(None, now), None);
        assert!(guard.buckets.read().full_at.is_empty());
    }
}
