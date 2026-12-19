use std::sync::Arc;

use crate::protocol::messages::ClientMessage;
use crate::state::AppState;

use super::connection::WsConnection;
use super::events;

pub async fn on_message(state: &Arc<AppState>, conn: &Arc<WsConnection>, text: &str) {
    let Ok(msg) = serde_json::from_str::<ClientMessage>(text) else {
        return conn.send_error(4009, "Invalid JSON");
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
        other => conn.send_error(4009, &format!("Unknown event: {other}")),
    }
}

pub async fn on_close(state: &Arc<AppState>, conn: &Arc<WsConnection>) {
    let app_id = &conn.app.id;
    let socket_id = &conn.socket_id;

    let channels = conn.take_channels();
    for channel in channels {
        events::unsubscribe::leave(state, conn, &channel).await;
    }

    let user = conn.user.lock().take();
    if let Some(user) = user {
        state.adapter.remove_user(app_id, &user.id, socket_id).await;
    }

    state.adapter.remove_socket(app_id, socket_id).await;
    state.rate_limiter.remove_socket(socket_id);
}
