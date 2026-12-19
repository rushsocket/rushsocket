pub mod batch_events;
pub mod channel;
pub mod channel_users;
pub mod channels;
pub mod connections;
pub mod events;
pub mod health;
pub mod terminate;

use std::collections::BTreeMap;

use axum::Json;
use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::app::App;
use crate::http::auth::authenticate_app;
use crate::protocol::channels::{ChannelKind, is_valid_channel_name};
use crate::state::AppState;

type ApiError = (StatusCode, Json<Value>);
type ApiResult = Result<Json<Value>, ApiError>;

fn error(status: StatusCode, message: impl Into<String>) -> ApiError {
    (status, Json(json!({"error": message.into()})))
}

fn authenticate_read(
    state: &AppState,
    app_id: &str,
    path: &str,
    params: &BTreeMap<String, String>,
) -> Result<(), ApiError> {
    let app = authenticate_app(state, app_id, "GET", path, params, &[])?;
    if !state
        .rate_limiter
        .check_read_request(app_id, app.max_read_req_per_sec)
    {
        return Err(error(StatusCode::TOO_MANY_REQUESTS, "Rate limit exceeded"));
    }
    Ok(())
}

#[derive(Clone, Copy, Default)]
struct RequestedInfo {
    subscription_count: bool,
    user_count: bool,
}

impl RequestedInfo {
    fn parse(raw: &str) -> Self {
        let mut info = Self::default();
        for field in raw.split(',').map(str::trim) {
            match field {
                "subscription_count" => info.subscription_count = true,
                "user_count" => info.user_count = true,
                _ => {}
            }
        }
        info
    }

    async fn for_channel(
        self,
        state: &AppState,
        app_id: &str,
        channel: &str,
        subscription_count: usize,
    ) -> Value {
        let mut info = json!({});
        if self.subscription_count {
            info["subscription_count"] = subscription_count.into();
        }
        if self.user_count && ChannelKind::from_name(channel).is_presence() {
            info["user_count"] = state
                .adapter
                .get_presence_user_count(app_id, channel)
                .await
                .into();
        }
        info
    }
}

fn validate_channel(app: &App, channel: &str) -> Result<(), ApiError> {
    if channel.len() > app.max_channel_name_length || !is_valid_channel_name(channel) {
        return Err(error(StatusCode::BAD_REQUEST, "Invalid channel name"));
    }
    Ok(())
}

fn validate_event(app: &App, name: &str, data: &str) -> Result<(), ApiError> {
    if name.len() > app.max_event_name_length {
        return Err(error(StatusCode::BAD_REQUEST, "Event name too long"));
    }
    let limit = app.max_event_payload_in_kb.saturating_mul(1024);
    if data.len() > limit {
        return Err(error(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!("The data content of this event exceeds the allowed maximum ({limit})"),
        ));
    }
    Ok(())
}

fn reserve_events(state: &AppState, app: &App, count: usize) -> Result<(), ApiError> {
    if !state
        .rate_limiter
        .check_backend_events(&app.id, app.max_backend_events_per_sec, count)
    {
        return Err(error(StatusCode::TOO_MANY_REQUESTS, "Rate limit exceeded"));
    }
    Ok(())
}

async fn publish(
    state: &AppState,
    app: &App,
    channel: &str,
    message: String,
    socket_id: Option<&str>,
) -> Result<(), ApiError> {
    if app.enable_cache_channels && ChannelKind::from_name(channel).is_cache() {
        let key = crate::cache::channel_key(&app.id, channel);
        state
            .cache
            .set(&key, &message, state.config.cache_ttl)
            .await;
    }
    state
        .adapter
        .try_send_to_channel(&app.id, channel, message.into(), socket_id)
        .await
        .map_err(|err| {
            tracing::warn!(error = %err, "Event delivery incomplete");
            error(StatusCode::SERVICE_UNAVAILABLE, "Event delivery incomplete")
        })
}
