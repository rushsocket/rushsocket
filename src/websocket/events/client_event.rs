use std::sync::Arc;

use crate::protocol::channels::ChannelKind;
use crate::protocol::messages::{ClientMessage, ServerMessage, channel_event_json};
use crate::state::AppState;
use crate::webhook::WebhookEvent;
use crate::websocket::connection::WsConnection;

pub async fn handle(state: &Arc<AppState>, conn: &Arc<WsConnection>, msg: &ClientMessage) {
    let is_members_only = match conn.app.client_event_mode.as_str() {
        "none" => {
            conn.send(&ServerMessage::error(
                "Client events are not enabled for this app",
                Some(4301),
            ));
            return;
        }
        "members" => true,
        "all" => false,
        other => {
            tracing::warn!(mode = other, "unknown client_event_mode; treating as none");
            conn.send(&ServerMessage::error(
                "Client events are not enabled for this app",
                Some(4301),
            ));
            return;
        }
    };

    // Must have a channel
    let channel = match msg.channel.as_deref() {
        Some(c) => c,
        None => {
            conn.send(&ServerMessage::error("No channel provided", Some(4009)));
            return;
        }
    };

    let kind = ChannelKind::from_name(channel);
    if !kind.allows_client_events() {
        conn.send(&ServerMessage::error(
            "Client events are only allowed on private and presence channels",
            Some(4009),
        ));
        return;
    }

    // Must be subscribed to the channel
    if !conn.is_subscribed(channel) {
        conn.send(&ServerMessage::error(
            "Not subscribed to channel",
            Some(4009),
        ));
        return;
    }

    // In "members" mode, only presence channel members can send client events
    let user_id = if kind.is_presence() {
        conn.presence.lock().get(channel).map(|(id, _)| id.clone())
    } else {
        None
    };
    if is_members_only && user_id.is_none() {
        conn.send(&ServerMessage::error(
            "Client events require presence channel membership",
            Some(4301),
        ));
        return;
    }

    // Rate limit check
    if !state
        .rate_limiter
        .check_client_event(&conn.socket_id, conn.app.max_client_events_per_sec)
    {
        conn.send(&ServerMessage::error("Rate limit exceeded", Some(4301)));
        return;
    }

    // Check event name length
    if msg.event.len() > conn.app.max_event_name_length {
        conn.send(&ServerMessage::error("Event name too long", Some(4009)));
        return;
    }

    // Measure the actual JSON payload and reuse it for forwarding and webhooks.
    let data = serde_json::value::to_raw_value(&msg.data).expect("JSON payload");
    if data.get().len() > conn.app.max_event_payload_in_kb.saturating_mul(1024) {
        conn.send(&ServerMessage::error("Event payload too large", Some(4009)));
        return;
    }

    let forward = channel_event_json(&msg.event, channel, &data, user_id.as_deref());

    // Webhook for client events (before send, captures even if no other subscribers)
    if let Some(wh) = state.webhooks.as_ref().and_then(|w| w.get(&conn.app.id)) {
        wh.send(WebhookEvent::client_event_json(
            channel,
            &msg.event,
            Box::<str>::from(data).into_string(),
            &conn.socket_id,
            user_id.as_deref(),
        ));
    }

    // Forward to channel excluding sender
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
