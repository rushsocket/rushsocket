use std::sync::Arc;

use crate::auth;
use crate::protocol::messages::{ClientMessage, ServerMessage};
use crate::state::AppState;
use crate::websocket::connection::{UserInfo, WsConnection};

pub async fn handle(state: &Arc<AppState>, conn: &Arc<WsConnection>, msg: &ClientMessage) {
    if !conn.app.enable_user_authentication {
        conn.send(&ServerMessage::error(
            "User authentication is not enabled",
            Some(4009),
        ));
        return;
    }

    let data = match msg.data_object() {
        Some(d) => d,
        None => {
            conn.send(&ServerMessage::error("Invalid signin data", Some(4009)));
            return;
        }
    };

    let auth_str = match data.get("auth").and_then(|v| v.as_str()) {
        Some(a) => a,
        None => {
            conn.send(&ServerMessage::error("No auth provided", Some(4009)));
            return;
        }
    };

    let user_data_str = match data.get("user_data").and_then(|v| v.as_str()) {
        Some(d) => d,
        None => {
            conn.send(&ServerMessage::error("No user_data provided", Some(4009)));
            return;
        }
    };

    if !auth::verify_signin_auth(
        &conn.app.key,
        &conn.app.secret,
        &conn.socket_id,
        user_data_str,
        auth_str,
    ) {
        conn.send(&ServerMessage::error(
            "Signin authentication failed",
            Some(4009),
        ));
        return;
    }

    let user_data: serde_json::Value = match serde_json::from_str(user_data_str) {
        Ok(d) => d,
        Err(_) => {
            conn.send(&ServerMessage::error("Invalid user_data JSON", Some(4009)));
            return;
        }
    };

    let user_id = match user_data.get("id").and_then(super::user_id) {
        Some(id) => id,
        None => {
            conn.send(&ServerMessage::error(
                "user_data must contain id",
                Some(4009),
            ));
            return;
        }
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

    conn.send(&ServerMessage::signin_success(user_data_str));
}
