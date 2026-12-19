use std::sync::Arc;

use serde_json::Value;

use crate::auth;
use crate::protocol::messages::{ClientMessage, ServerMessage};
use crate::state::AppState;
use crate::websocket::connection::{UserInfo, WsConnection};

pub async fn handle(state: &Arc<AppState>, conn: &Arc<WsConnection>, msg: &ClientMessage) {
    if !conn.app.enable_user_authentication {
        return conn.send_error(4009, "User authentication is not enabled");
    }
    let Some(data) = msg.data_object() else {
        return conn.send_error(4009, "Invalid signin data");
    };
    let Some(token) = data.get("auth").and_then(Value::as_str) else {
        return conn.send_error(4009, "No auth provided");
    };
    let Some(raw) = data.get("user_data").and_then(Value::as_str) else {
        return conn.send_error(4009, "No user_data provided");
    };
    if !auth::verify_signin_auth(&conn.app.key, &conn.app.secret, &conn.socket_id, raw, token) {
        return conn.send_error(4009, "Signin authentication failed");
    }
    let Ok(user_data) = serde_json::from_str::<Value>(raw) else {
        return conn.send_error(4009, "Invalid user_data JSON");
    };
    let Some(user_id) = user_data.get("id").and_then(super::user_id) else {
        return conn.send_error(4009, "user_data must contain id");
    };

    let previous = conn.user.lock().replace(UserInfo {
        id: user_id.clone(),
        user_data,
    });
    if let Some(prev) = previous
        && prev.id != user_id
    {
        state
            .adapter
            .remove_user(&conn.app.id, &prev.id, &conn.socket_id)
            .await;
    }
    state
        .adapter
        .add_user(&conn.app.id, &user_id, &conn.socket_id)
        .await;

    conn.send(&ServerMessage::signin_success(raw));
}
