use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;

use super::{ApiResult, RequestedInfo, authenticate_read, error};
use crate::protocol::channels::ChannelKind;
use crate::state::AppState;

pub async fn get_channel(
    Path((app_id, channel_name)): Path<(String, String)>,
    Query(params): Query<BTreeMap<String, String>>,
    State(state): State<Arc<AppState>>,
) -> ApiResult {
    let path = format!("/apps/{}/channels/{}", app_id, channel_name);
    authenticate_read(&state, &app_id, &path, &params)?;

    let info = params
        .get("info")
        .map(|s| RequestedInfo::parse(s))
        .unwrap_or_default();

    if info.user_count && !ChannelKind::from_name(&channel_name).is_presence() {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "user_count is only available for presence channels",
        ));
    }

    let count = state
        .adapter
        .get_channel_socket_count(&app_id, &channel_name)
        .await;
    let mut result = info
        .for_channel(&state, &app_id, &channel_name, count)
        .await;
    result["occupied"] = (count > 0).into();
    Ok(Json(result))
}
