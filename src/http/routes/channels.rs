use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;

use super::{ApiResult, RequestedInfo, authenticate_read, error};
use crate::state::AppState;

pub async fn list_channels(
    Path(app_id): Path<String>,
    Query(params): Query<BTreeMap<String, String>>,
    State(state): State<Arc<AppState>>,
) -> ApiResult {
    let path = format!("/apps/{}/channels", app_id);
    authenticate_read(&state, &app_id, &path, &params)?;

    let filter_prefix = params.get("filter_by_prefix");
    let info = params
        .get("info")
        .map(|s| RequestedInfo::parse(s))
        .unwrap_or_default();

    // Pusher compat: user_count is only allowed when filtering by presence- prefix
    if info.user_count && !filter_prefix.is_some_and(|p| p.starts_with("presence-")) {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "user_count is only available for presence channels (use filter_by_prefix=presence-)",
        ));
    }

    let mut filtered = state.adapter.get_channels(&app_id).await;
    if let Some(prefix) = filter_prefix {
        filtered.retain(|ch| ch.starts_with(prefix));
    }

    let counts = if info.subscription_count {
        state
            .adapter
            .get_channel_socket_counts(&app_id, &filtered)
            .await
    } else {
        std::collections::HashMap::new()
    };

    let mut result = serde_json::Map::new();

    for channel in filtered {
        let count = counts.get(&channel).copied().unwrap_or(0);
        let fields = info.for_channel(&state, &app_id, &channel, count).await;
        result.insert(channel, fields);
    }

    let mut response = serde_json::json!({});
    response["channels"] = result.into();
    Ok(Json(response))
}
