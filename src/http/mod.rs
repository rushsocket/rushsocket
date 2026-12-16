pub mod auth;
mod metrics;
pub mod routes;
mod throttle;

use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderName, Method, StatusCode, header};
use axum::routing::{get, post};
use tower::ServiceBuilder;
use tower_http::cors::CorsLayer;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};

use crate::state::AppState;

pub fn create_router(state: Arc<AppState>) -> Router {
    let config = &state.config;
    let event_limit = config.max_http_event_body_kb.saturating_mul(1024);
    let batch_limit = config.max_http_batch_body_kb.saturating_mul(1024);
    let concurrency = config.max_concurrent_http_requests;

    let x_request_id = HeaderName::from_static("x-request-id");

    let api_routes = Router::new()
        .route(
            "/apps/{app_id}/events",
            post(routes::events::trigger).layer(DefaultBodyLimit::max(event_limit)),
        )
        .route(
            "/apps/{app_id}/batch_events",
            post(routes::batch_events::trigger_batch).layer(DefaultBodyLimit::max(batch_limit)),
        )
        .route(
            "/apps/{app_id}/channels",
            get(routes::channels::list_channels),
        )
        .route(
            "/apps/{app_id}/channels/{channel_name}",
            get(routes::channel::get_channel),
        )
        .route(
            "/apps/{app_id}/channels/{channel_name}/users",
            get(routes::channel_users::get_users),
        )
        .route(
            "/apps/{app_id}/connections",
            get(routes::connections::get_connections),
        )
        .route(
            "/apps/{app_id}/users/{user_id}/terminate_connections",
            post(routes::terminate::terminate),
        );

    // Apply concurrency limit with load shedding to API routes only.
    // Health routes are never affected by the concurrency limit.
    let api_routes = if concurrency > 0 {
        api_routes.layer(
            ServiceBuilder::new()
                .layer(axum::error_handling::HandleErrorLayer::new(
                    |err: tower::BoxError| async move {
                        if err.is::<tower::load_shed::error::Overloaded>() {
                            StatusCode::SERVICE_UNAVAILABLE
                        } else {
                            StatusCode::INTERNAL_SERVER_ERROR
                        }
                    },
                ))
                .layer(tower::load_shed::LoadShedLayer::new())
                .layer(tower::limit::GlobalConcurrencyLimitLayer::new(concurrency)),
        )
    } else {
        api_routes
    };

    let guard = throttle::AuthGuard::new(
        state.metrics.clone(),
        config.max_http_auth_failures_per_minute,
    );
    let mut api_routes = api_routes
        .route_layer(axum::middleware::from_fn_with_state(
            Arc::new(guard),
            throttle::enforce,
        ))
        .route_layer(axum::middleware::from_fn_with_state(
            state.metrics.clone(),
            metrics::record_api_call,
        ));
    if !config.api_cors_origins.is_empty() {
        let origins = config
            .api_cors_origins
            .iter()
            .filter_map(|origin| origin.parse().ok())
            .collect::<Vec<axum::http::HeaderValue>>();
        let cors = CorsLayer::new()
            .allow_origin(origins)
            .allow_methods([Method::GET, Method::HEAD, Method::POST])
            .allow_headers([header::CONTENT_TYPE]);
        api_routes = api_routes.layer(cors);
    }

    let health_routes = Router::new()
        .route("/", get(routes::health::index))
        .route("/ready", get(routes::health::ready))
        .route("/accept-traffic", get(routes::health::accept_traffic));

    // Request IDs apply to health and API responses.
    Router::new()
        .merge(health_routes)
        .merge(api_routes)
        .layer(
            ServiceBuilder::new()
                .layer(SetRequestIdLayer::new(
                    x_request_id.clone(),
                    MakeRequestUuid,
                ))
                .layer(PropagateRequestIdLayer::new(x_request_id)),
        )
        .with_state(state)
}
