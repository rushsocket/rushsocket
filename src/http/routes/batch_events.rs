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
pub struct BatchEvent {
    pub name: String,
    pub data: String,
    pub channel: String,
    #[serde(default)]
    pub socket_id: Option<String>,
    #[serde(default)]
    pub info: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct BatchRequest {
    pub batch: Vec<BatchEvent>,
}

pub async fn trigger_batch(
    Path(app_id): Path<String>,
    Query(params): Query<BTreeMap<String, String>>,
    State(state): State<Arc<AppState>>,
    body: Bytes,
) -> ApiResult {
    let path = format!("/apps/{}/batch_events", app_id);
    let app = http_auth::authenticate_app(&state, &app_id, "POST", &path, &params, &body)?;
    let req: BatchRequest = serde_json::from_slice(&body)
        .map_err(|e| error(StatusCode::BAD_REQUEST, format!("Invalid body: {e}")))?;
    if req.batch.is_empty() {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Must have at least one event",
        ));
    }
    if req.batch.len() > app.max_event_batch_size {
        return Err(error(StatusCode::BAD_REQUEST, "Batch too large"));
    }

    // Validate the entire batch before reserving quota or delivering any event.
    for event in &req.batch {
        validate_event(&app, &event.name, &event.data)?;
        validate_channel(&app, &event.channel)?;
    }
    reserve_events(&state, &app, req.batch.len())?;

    let global = params.get("info").map(|s| RequestedInfo::parse(s));
    let want_info = global.is_some() || req.batch.iter().any(|e| e.info.is_some());
    let mut fields = Vec::new();
    let mut channels = Vec::new();
    if want_info {
        fields.reserve(req.batch.len());
        for event in &req.batch {
            let info = event
                .info
                .as_deref()
                .map(RequestedInfo::parse)
                .or(global)
                .unwrap_or_default();
            if info.subscription_count {
                channels.push(event.channel.clone());
            }
            fields.push(info);
        }
    }
    let counts = if channels.is_empty() {
        Default::default()
    } else {
        state
            .adapter
            .get_channel_socket_counts(&app_id, &channels)
            .await
    };

    let mut results = Vec::with_capacity(fields.len());
    for (idx, event) in req.batch.iter().enumerate() {
        let frame = channel_event_json(&event.name, &event.channel, &event.data, None);
        publish(
            &state,
            &app,
            &event.channel,
            frame,
            event.socket_id.as_deref(),
        )
        .await?;
        if let Some(info) = fields.get(idx) {
            let count = counts.get(&event.channel).copied().unwrap_or(0);
            results.push(
                info.for_channel(&state, &app_id, &event.channel, count)
                    .await,
            );
        }
    }

    let mut response = json!({});
    if want_info {
        response["batch"] = Value::Array(results);
    }
    Ok(Json(response))
}
