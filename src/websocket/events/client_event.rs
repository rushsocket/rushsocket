use std::sync::Arc;

use crate::protocol::channels::ChannelKind;
use crate::protocol::messages::{ClientMessage, channel_event_json};
use crate::state::AppState;
use crate::webhook::WebhookEvent;
use crate::websocket::connection::WsConnection;

pub async fn handle(state: &Arc<AppState>, conn: &Arc<WsConnection>, msg: &ClientMessage) {
    let members_only = match conn.app.client_event_mode.as_str() {
        "all" => false,
        "members" => true,
        _ => return conn.send_error(4301, "Client events are not enabled for this app"),
    };
    let Some(channel) = msg.channel.as_deref() else {
        return conn.send_error(4009, "No channel provided");
    };
    let kind = ChannelKind::from_name(channel);
    if !kind.allows_client_events() {
        return conn.send_error(
            4009,
            "Client events are only allowed on private and presence channels",
        );
    }
    if !conn.is_subscribed(channel) {
        return conn.send_error(4009, "Not subscribed to channel");
    }

    let user_id = if kind.is_presence() {
        conn.presence.lock().get(channel).map(|(id, _)| id.clone())
    } else {
        None
    };
    if members_only && user_id.is_none() {
        return conn.send_error(4301, "Client events require presence channel membership");
    }
    if !state
        .rate_limiter
        .check_client_event(&conn.socket_id, conn.app.max_client_events_per_sec)
    {
        return conn.send_error(4301, "Rate limit exceeded");
    }

    if msg.event.len() > conn.app.max_event_name_length {
        return conn.send_error(4009, "Event name too long");
    }

    // Measure the actual JSON payload and reuse it for forwarding and webhooks.
    let data = serde_json::value::to_raw_value(&msg.data).expect("JSON payload");
    if data.get().len() > conn.app.max_event_payload_in_kb.saturating_mul(1024) {
        return conn.send_error(4009, "Event payload too large");
    }

    let forward = channel_event_json(&msg.event, channel, &data, user_id.as_deref());

    if let Some(wh) = state.webhooks.as_ref().and_then(|w| w.get(&conn.app.id)) {
        wh.send(WebhookEvent::client_event_json(
            channel,
            &msg.event,
            Box::<str>::from(data).into_string(),
            &conn.socket_id,
            user_id.as_deref(),
        ));
    }

    state
        .adapter
        .send_to_channel(
            &conn.app.id,
            channel,
            bytes::Bytes::from(forward),
            Some(&conn.socket_id),
        )
        .await;
}
