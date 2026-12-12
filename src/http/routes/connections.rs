use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};

use super::{ApiResult, authenticate_read};
use crate::state::AppState;

pub async fn get_connections(
    Path(app_id): Path<String>,
    Query(params): Query<BTreeMap<String, String>>,
    State(state): State<Arc<AppState>>,
) -> ApiResult {
    let path = format!("/apps/{}/connections", app_id);
    authenticate_read(&state, &app_id, &path, &params)?;

    let count = state.adapter.get_connection_count(&app_id).await;

    Ok(Json(serde_json::json!({"connections": count})))
}
