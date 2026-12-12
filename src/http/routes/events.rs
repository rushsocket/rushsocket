use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    ApiResult, RequestedInfo, error, publish, reserve_events, validate_channel, validate_event,
};
use crate::http::auth as http_auth;
use crate::protocol::messages::channel_event_json;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct TriggerRequest {
    pub name: String,
    pub data: String,
    #[serde(default)]
    pub channels: Option<Vec<String>>,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub socket_id: Option<String>,
    #[serde(default)]
    pub info: Option<String>,
}

pub async fn trigger(
    Path(app_id): Path<String>,
    Query(params): Query<BTreeMap<String, String>>,
    State(state): State<Arc<AppState>>,
    body: Bytes,
) -> ApiResult {
    let path = format!("/apps/{}/events", app_id);
    let app = http_auth::authenticate_app(&state, &app_id, "POST", &path, &params, &body)?;
    let req: TriggerRequest = serde_json::from_slice(&body)
        .map_err(|e| error(StatusCode::BAD_REQUEST, format!("Invalid body: {e}")))?;

    let mut channels = req
        .channels
        .or_else(|| req.channel.map(|ch| vec![ch]))
        .ok_or_else(|| error(StatusCode::BAD_REQUEST, "No channels specified"))?;
    if channels.is_empty() {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Must have at least one channel",
        ));
    }
    if channels.len() > 1 {
        let mut seen = std::collections::HashSet::with_capacity(channels.len());
        channels.retain(|ch| seen.insert(ch.clone()));
    }
    for channel in &channels {
        validate_channel(&app, channel)?;
    }
    if channels.len() > app.max_event_channels_at_once {
        return Err(error(StatusCode::BAD_REQUEST, "Too many channels"));
    }
    validate_event(&app, &req.name, &req.data)?;
    reserve_events(&state, &app, 1)?;

    let info = req
        .info
        .as_ref()
        .or_else(|| params.get("info"))
        .map(|s| RequestedInfo::parse(s))
        .unwrap_or_default();
    let counts = if info.subscription_count {
        state
            .adapter
            .get_channel_socket_counts(&app_id, &channels)
            .await
    } else {
        Default::default()
    };

    // Escape the data string once for multi-channel delivery. A single channel
    // can serialize straight into its final frame without a temporary buffer.
    let encoded = (channels.len() > 1)
        .then(|| serde_json::value::to_raw_value(&req.data).expect("JSON string"));
    let mut result = serde_json::Map::new();
    for channel in channels {
        let frame = match &encoded {
            Some(raw) => channel_event_json(&req.name, &channel, raw, None),
            None => channel_event_json(&req.name, &channel, &req.data, None),
        };
        publish(&state, &app, &channel, frame, req.socket_id.as_deref()).await?;
        if info.subscription_count || info.user_count {
            let count = counts.get(&channel).copied().unwrap_or(0);
            let fields = info.for_channel(&state, &app_id, &channel, count).await;
            result.insert(channel, fields);
        }
    }
    let mut response = json!({});
    if !result.is_empty() {
        response["channels"] = Value::Object(result);
    }
    Ok(Json(response))
}
