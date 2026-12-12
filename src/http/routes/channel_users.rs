use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;

use super::{ApiResult, authenticate_read, error};
use crate::protocol::channels::ChannelKind;
use crate::state::AppState;

pub async fn get_users(
    Path((app_id, channel_name)): Path<(String, String)>,
    Query(params): Query<BTreeMap<String, String>>,
    State(state): State<Arc<AppState>>,
) -> ApiResult {
    let path = format!("/apps/{}/channels/{}/users", app_id, channel_name);
    authenticate_read(&state, &app_id, &path, &params)?;

    let kind = ChannelKind::from_name(&channel_name);
    if !kind.is_presence() {
        return Err(error(StatusCode::BAD_REQUEST, "Not a presence channel"));
    }

    let members = state
        .adapter
        .get_presence_members(&app_id, &channel_name)
        .await;
    let users: Vec<serde_json::Value> = members
        .keys()
        .map(|uid| serde_json::json!({"id": uid}))
        .collect();

    let mut response = serde_json::json!({});
    response["users"] = users.into();
    Ok(Json(response))
}
