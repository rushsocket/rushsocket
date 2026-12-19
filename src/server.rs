use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::Router;
use axum::routing::get;
use axum_server::Handle;
use axum_server::tls_rustls::RustlsConfig;
use futures_util::future::BoxFuture;
use tokio::net::TcpListener;
use tokio::signal;
use tracing::{info, warn};

use crate::adapter::Adapter;
use crate::adapter::local::LocalAdapter;
use crate::adapter::redis::RedisAdapter;
use crate::app::static_manager::StaticAppManager;
use crate::cache::CacheDriver;
use crate::cache::memory::MemoryCache;
use crate::cache::redis::RedisCache;
use crate::config::Config;
use crate::http;
use crate::state::AppState;
use crate::websocket;

/// Build the main router and shared state. In split mode the caller must also
/// serve `http::create_router(state)` on the private listener, as `run` does.
/// Use `into_make_service_with_connect_info::<SocketAddr>()` for per-IP limits.
pub async fn build_app(config: Config) -> anyhow::Result<(Router, Arc<AppState>)> {
    config.validate().map_err(anyhow::Error::msg)?;

    let app_manager = Arc::new(StaticAppManager::new(config.apps.clone()));

    let metrics = Arc::new(crate::metrics::Metrics::new());
    let (adapter, cache): (Arc<dyn Adapter>, Arc<dyn CacheDriver>) = match config.adapter.as_str() {
        "local" => (Arc::new(LocalAdapter::new()), Arc::new(MemoryCache::new())),
        "redis" => {
            let adapter = Arc::new(RedisAdapter::new(&config.redis, metrics.clone()).await?);
            let cache = RedisCache::new(&config.redis.url, &config.redis.prefix)?;
            adapter.start_listening().await;
            (adapter, Arc::new(cache))
        }
        other => anyhow::bail!("unknown adapter '{other}'; expected local or redis"),
    };
    info!(adapter = %config.adapter, "Initialized adapter and cache");
    let state = Arc::new(AppState::new_with_cache(
        config,
        app_manager,
        adapter,
        cache,
        metrics,
    ));

    // In split mode the public listener has no REST or health routes.
    let ws_route = Router::new()
        .route("/app/{key}", get(websocket::ws_handler))
        .with_state(state.clone());

    let app = if state.config.api_listen.is_some() {
        ws_route
    } else {
        ws_route.merge(http::create_router(state.clone()))
    };

    Ok((app, state))
}

// Construct every server before reporting readiness. Both listeners use the
// same transport policy and separate handles for bounded graceful shutdown.
fn prepare_server(
    listener: std::net::TcpListener,
    tls: Option<RustlsConfig>,
    router: Router,
    handle: Handle<SocketAddr>,
) -> std::io::Result<BoxFuture<'static, std::io::Result<()>>> {
    let service = router.into_make_service_with_connect_info::<SocketAddr>();
    if let Some(tls) = tls {
        let server = axum_server::from_tcp_rustls(listener, tls)?.handle(handle);
        Ok(Box::pin(server.serve(service)))
    } else {
        let server = axum_server::from_tcp(listener)?.handle(handle);
        Ok(Box::pin(server.serve(service)))
    }
}

pub async fn run(config: Config) -> anyhow::Result<()> {
    // Parse bind address first — fail fast before any subsystem initialization.
    // Host must be an IP literal, not a hostname.
    let host: IpAddr = config.host.parse().map_err(|e| {
        anyhow::anyhow!(
            "Invalid host '{}': {}. Use an IP literal (e.g. 0.0.0.0, 127.0.0.1), not a hostname.",
            config.host,
            e
        )
    })?;
    let addr = SocketAddr::from((host, config.port));

    let listener = TcpListener::bind(addr).await?;
    let addr = listener.local_addr()?;
    let listener = listener.into_std()?;
    let (app, state) = build_app(config).await?;
    let config = &state.config;

    let api_listener = if let Some(api_addr) = config.api_listen {
        Some(TcpListener::bind(api_addr).await?.into_std()?)
    } else {
        None
    };

    // Stop listeners, samplers, and the signal handler on every return path,
    // including TLS setup or adapter readiness failures.
    let mut tasks = tokio::task::JoinSet::new();

    // Metrics server (separate port, always plain HTTP)
    if config.metrics_enabled {
        // Spawn background task to compute stats every 2 seconds
        let stats_state = state.clone();
        tasks.spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(2));
            loop {
                interval.tick().await;
                if stats_state.is_closing() {
                    break;
                }
                let snapshot = compute_stats(&stats_state).await;
                let _ = stats_state.cached_stats_tx.send(snapshot);
            }
        });

        let metrics_router = Router::new()
            .route("/stats", get(stats_handler))
            .route("/health", get(health_handler))
            .with_state(state.clone());

        let metrics_addr = SocketAddr::new(config.metrics_host.parse()?, config.metrics_port);
        let metrics_listener = TcpListener::bind(metrics_addr).await?;
        info!("Stats server listening on {}", metrics_addr);

        tasks.spawn(async move {
            axum::serve(metrics_listener, metrics_router)
                .await
                .unwrap_or_else(|e| warn!("Metrics server error: {}", e));
        });
    } else if cfg!(target_os = "linux") && config.memory_threshold_percent > 0.0 {
        // Admission still needs a memory sample when the metrics server is off.
        let mem_state = state.clone();
        tasks.spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(2));
            loop {
                interval.tick().await;
                if mem_state.is_closing() {
                    break;
                }
                if let Some(pct) = tokio::task::spawn_blocking(crate::util::memory_usage_percent)
                    .await
                    .unwrap_or(None)
                {
                    mem_state.set_memory_percent(pct);
                }
            }
        });
    }

    // Two-phase shutdown: drain WS connections, then stop HTTP server.
    // Both TLS and non-TLS use axum_server::Handle for bounded graceful shutdown.
    let handle = Handle::new();
    let api_handle = Handle::new();
    let shutdown_handles = [handle.clone(), api_handle.clone()];
    let shutdown_state = state.clone();
    let drain_period = config.shutdown_drain_period;
    let grace_period = config.shutdown_grace_period;

    tasks.spawn(async move {
        wait_for_signal().await;
        info!("Shutdown signal received, starting graceful shutdown...");

        shutdown_state.set_closing();
        notify_stopping();
        // Give each connection time to send its shutdown error and close code (4200)
        // before force_close is used as backup.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        for conn in shutdown_state.adapter.local_sockets().await {
            conn.force_close();
        }
        info!(
            "Drain period: waiting {}s for WebSocket connections to drain",
            drain_period
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(drain_period);
        while shutdown_state
            .metrics
            .connected
            .load(std::sync::atomic::Ordering::Relaxed)
            > 0
        {
            if std::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }

        // Phase 2: Stop accepting new HTTP connections, give in-flight requests grace_period
        info!(
            "Grace period: stopping HTTP server with {}s timeout",
            grace_period
        );
        for handle in shutdown_handles {
            handle.graceful_shutdown(Some(std::time::Duration::from_secs(grace_period)));
        }
    });

    let tls =
        if config.ssl.enabled {
            let cert_path = config.ssl.cert_path.as_deref().ok_or_else(|| {
                anyhow::anyhow!("ssl.cert_path is required when ssl.enabled = true")
            })?;
            let key_path = config.ssl.key_path.as_deref().ok_or_else(|| {
                anyhow::anyhow!("ssl.key_path is required when ssl.enabled = true")
            })?;

            Some(RustlsConfig::from_pem_file(cert_path, key_path).await?)
        } else {
            None
        };
    let main = prepare_server(listener, tls.clone(), app, handle)?;
    let api = if let Some(listener) = api_listener {
        info!("Private HTTP API listening on {}", listener.local_addr()?);
        Some(prepare_server(
            listener,
            tls,
            http::create_router(state.clone()),
            api_handle,
        )?)
    } else {
        None
    };

    wait_until_ready(&state).await?;
    info!(tls = config.ssl.enabled, "rushsocket listening on {}", addr);
    notify_ready();
    if let Some(api) = api {
        tokio::try_join!(main, api)?;
    } else {
        main.await?;
    }

    if let Some(webhooks) = &state.webhooks
        && tokio::time::timeout(
            std::time::Duration::from_secs(grace_period),
            webhooks.drain(),
        )
        .await
        .is_err()
    {
        warn!("Webhook deliveries still pending at shutdown deadline");
    }
    info!("rushsocket shut down gracefully");
    Ok(())
}

async fn wait_for_signal() {
    let ctrl_c = async {
        signal::ctrl_c().await.expect("failed to listen for ctrl+c");
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("failed to listen for SIGTERM")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

async fn stats_handler(
    axum::extract::State(state): axum::extract::State<Arc<AppState>>,
) -> axum::Json<serde_json::Value> {
    axum::Json(state.cached_stats.borrow().clone())
}

async fn compute_stats(state: &Arc<AppState>) -> serde_json::Value {
    let uptime_secs = state.started_at.elapsed().as_secs();

    // Collect per-app live data from adapter
    let mut apps_detail = serde_json::Map::new();
    let mut total_channels: usize = 0;

    for app_cfg in &state.config.apps {
        let app_id = &app_cfg.id;
        let channel_count = state.adapter.get_local_channel_count(app_id).await;
        let connection_count = state.adapter.get_local_connection_count(app_id).await;
        total_channels += channel_count;

        // Per-app metrics from atomic counters
        let mut app = state
            .metrics
            .per_app
            .get(app_id)
            .map(|m| m.to_json())
            .unwrap_or_else(|| serde_json::json!({}));
        app["channels"] = channel_count.into();
        app["live_connections"] = connection_count.into();
        apps_detail.insert(app_id.clone(), app);
    }

    // Process + system info + memory % (blocking /proc reads offloaded from async runtime)
    let (process, system) = tokio::task::spawn_blocking(crate::util::system_stats)
        .await
        .unwrap_or_else(|_| (serde_json::json!({}), serde_json::json!({})));
    if let Some(pct) = crate::util::rss_percent(
        process["memory_rss_bytes"].as_u64(),
        system["memory_total_bytes"].as_u64(),
    ) {
        state.set_memory_percent(pct);
    }

    // Network totals from metrics
    let metrics = &state.metrics;
    let ws_bytes_received = metrics
        .ws_bytes_received
        .load(std::sync::atomic::Ordering::Relaxed);
    let ws_bytes_sent = metrics
        .ws_bytes_sent
        .load(std::sync::atomic::Ordering::Relaxed);
    let http_bytes_received = metrics
        .http_bytes_received
        .load(std::sync::atomic::Ordering::Relaxed);
    let http_bytes_sent = metrics
        .http_bytes_sent
        .load(std::sync::atomic::Ordering::Relaxed);

    serde_json::json!({
        "server": {
            "version": env!("CARGO_PKG_VERSION"),
            "uptime_seconds": uptime_secs,
            "adapter": state.config.adapter,
            "mode": state.config.mode,
            "closing": state.is_closing(),
        },
        "connections": {
            "current": metrics.connected.load(std::sync::atomic::Ordering::Relaxed),
            "total": metrics.total_connections.load(std::sync::atomic::Ordering::Relaxed),
            "total_disconnections": metrics.total_disconnections.load(std::sync::atomic::Ordering::Relaxed),
        },
        "channels": {
            "total": total_channels,
        },
        "messages": {
            "ws_received": metrics.ws_messages_received.load(std::sync::atomic::Ordering::Relaxed),
            "ws_sent": metrics.ws_messages_sent.load(std::sync::atomic::Ordering::Relaxed),
            "http_calls": metrics.http_calls.load(std::sync::atomic::Ordering::Relaxed),
        },
        "http_auth": {
            "failures": metrics.http_auth_failures.load(std::sync::atomic::Ordering::Relaxed),
            "throttled": metrics.http_auth_throttled.load(std::sync::atomic::Ordering::Relaxed),
        },
        "network": {
            "ws_bytes_received": ws_bytes_received,
            "ws_bytes_sent": ws_bytes_sent,
            "http_bytes_received": http_bytes_received,
            "http_bytes_sent": http_bytes_sent,
            "total_bytes_in": ws_bytes_received + http_bytes_received,
            "total_bytes_out": ws_bytes_sent + http_bytes_sent,
        },
        "process": process,
        "system": system,
        "apps": apps_detail,
        "drops": {
            "pubsub_broadcast": metrics.pubsub_broadcast_dropped.load(std::sync::atomic::Ordering::Relaxed),
            "webhook_events": metrics.webhook_events_dropped.load(std::sync::atomic::Ordering::Relaxed),
        },
    })
}

async fn health_handler() -> axum::Json<serde_json::Value> {
    axum::Json(serde_json::json!({"status": "ok"}))
}

pub(crate) fn ready_wait_cap_ms(request_timeout_ms: u64) -> u64 {
    std::cmp::max(
        request_timeout_ms.saturating_mul(2),
        request_timeout_ms.saturating_add(2000),
    )
}

async fn wait_until_ready(state: &AppState) -> anyhow::Result<()> {
    if state.is_ready() {
        return Ok(());
    }
    let cap_ms = ready_wait_cap_ms(state.config.redis.request_timeout);
    let cap = std::time::Duration::from_millis(cap_ms);
    let timed = tokio::time::timeout(cap, async {
        let mut interval = tokio::time::interval(std::time::Duration::from_millis(50));
        loop {
            interval.tick().await;
            if state.is_ready() {
                return;
            }
        }
    })
    .await;
    if timed.is_err() || !state.is_ready() {
        anyhow::bail!("adapter not ready after {cap_ms}ms");
    }
    Ok(())
}

/// Notify systemd that the service is ready (no-op on non-Linux).
#[cfg(target_os = "linux")]
fn notify_ready() {
    let _ = sd_notify::notify(false, &[sd_notify::NotifyState::Ready]);
}

#[cfg(not(target_os = "linux"))]
fn notify_ready() {}

#[cfg(target_os = "linux")]
fn notify_stopping() {
    let _ = sd_notify::notify(false, &[sd_notify::NotifyState::Stopping]);
}

#[cfg(not(target_os = "linux"))]
fn notify_stopping() {}

#[cfg(test)]
mod tests {
    use super::ready_wait_cap_ms;

    #[tokio::test]
    async fn stats_count_distinct_local_channels_and_remove_vacated_ones() {
        use crate::websocket::connection::WsConnection;
        let (_, state) = super::build_app(super::Config::default()).await.unwrap();
        let id = &state.config.apps[0].id;
        let app = state.app_manager.find_by_id(id).unwrap();
        for sid in ["1.1", "2.2"] {
            let socket =
                WsConnection::new(sid.into(), app.clone(), tokio::sync::mpsc::channel(1).0);
            state.adapter.add_socket(id, socket.into()).await;
            state.adapter.add_to_channel(id, sid, "shared").await;
        }
        state.adapter.add_to_channel(id, "1.1", "unique").await;
        for (socket, expected) in [(None, 2), (Some("1.1"), 1), (Some("2.2"), 0)] {
            if let Some(socket) = socket {
                state.adapter.remove_socket(id, socket).await;
            }
            let snapshot = super::compute_stats(&state).await;
            assert_eq!(snapshot["channels"]["total"], expected);
            assert_eq!(snapshot["apps"][id]["channels"], expected);
        }
    }

    #[tokio::test]
    async fn build_app_validates_before_constructing_the_router() {
        let config = super::Config {
            max_concurrent_http_requests: usize::MAX,
            ..Default::default()
        };
        assert!(super::build_app(config).await.is_err());
    }

    #[test]
    fn ready_wait_cap_is_at_least_twice_request_timeout() {
        assert_eq!(ready_wait_cap_ms(5000), 10000);
        assert_eq!(ready_wait_cap_ms(1000), 3000);
        assert_eq!(ready_wait_cap_ms(0), 2000);
    }
}
