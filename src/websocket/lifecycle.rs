use std::sync::Arc;

use crate::protocol::messages::{ClientMessage, ServerMessage};
use crate::state::AppState;

use super::connection::WsConnection;
use super::events;

pub async fn on_message(state: &Arc<AppState>, conn: &Arc<WsConnection>, text: &str) {
    let msg: ClientMessage = match serde_json::from_str(text) {
        Ok(m) => m,
        Err(_) => {
            conn.send(&ServerMessage::error("Invalid JSON", Some(4009)));
            return;
        }
    };

    match msg.event.as_str() {
        "pusher:ping" => events::ping_pong::handle(conn),
        "pusher:pong" => {}
        "pusher:subscribe" => events::subscribe::handle(state, conn, &msg).await,
        "pusher:unsubscribe" => events::unsubscribe::handle(state, conn, &msg).await,
        "pusher:signin" => events::signin::handle(state, conn, &msg).await,
        event if event.starts_with("client-") => {
            events::client_event::handle(state, conn, &msg).await;
        }
        _ => {
            conn.send(&ServerMessage::error(
                &format!("Unknown event: {}", msg.event),
                Some(4009),
            ));
        }
    }
}

pub async fn on_close(state: &Arc<AppState>, conn: &Arc<WsConnection>) {
    let app_id = &conn.app.id;
    let socket_id = &conn.socket_id;

    let channels = std::mem::take(&mut *conn.subscribed_channels.lock());
    for channel in channels {
        events::unsubscribe::leave(state, conn, &channel).await;
    }

    let user = conn.user.lock().take();
    if let Some(user) = user {
        state.adapter.remove_user(app_id, &user.id, socket_id).await;
    }

    // Remove socket from adapter
    state.adapter.remove_socket(app_id, socket_id).await;

    // Clean up rate limiter state for this socket
    state.rate_limiter.remove_socket(socket_id);
}
