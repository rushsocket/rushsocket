use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;

use super::{ApiResult, error, reserve_events};
use crate::http::auth as http_auth;
use crate::state::AppState;

pub async fn terminate(
    Path((app_id, user_id)): Path<(String, String)>,
    Query(params): Query<BTreeMap<String, String>>,
    State(state): State<Arc<AppState>>,
    body: Bytes,
) -> ApiResult {
    let path = format!("/apps/{}/users/{}/terminate_connections", app_id, user_id);
    let app = http_auth::authenticate_app(&state, &app_id, "POST", &path, &params, &body)?;
    reserve_events(&state, &app, 1)?;

    state
        .adapter
        .try_terminate_user_connections(&app_id, &user_id)
        .await
        .map_err(|err| {
            tracing::warn!(error = %err, "Cluster termination incomplete");
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Cluster termination incomplete",
            )
        })?;
    Ok(Json(serde_json::json!({})))
}
