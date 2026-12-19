use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;

use crate::adapter::PresenceError;
use crate::auth;
use crate::protocol::channels::{self, ChannelKind};
use crate::protocol::messages::{ClientMessage, ServerMessage};
use crate::state::AppState;
use crate::webhook::WebhookEvent;
use crate::websocket::connection::WsConnection;

struct PresenceJoin {
    members: HashMap<String, Value>,
    added: Option<(String, bytes::Bytes)>,
}

async fn join_presence(
    state: &AppState,
    conn: &WsConnection,
    channel: &str,
    raw: &str,
) -> Result<PresenceJoin, ServerMessage> {
    let invalid = |message| ServerMessage::subscription_error(channel, message, 403);
    let mut data: Value =
        serde_json::from_str(raw).map_err(|_| invalid("Invalid channel_data JSON"))?;
    let user_id = data
        .get("user_id")
        .and_then(super::user_id)
        .ok_or_else(|| invalid("channel_data must contain user_id"))?;
    if data.to_string().len() > conn.app.max_presence_member_size_in_kb.saturating_mul(1024) {
        return Err(invalid("Member data too large"));
    }
    let user_info = data
        .get_mut("user_info")
        .map(Value::take)
        .unwrap_or_else(|| serde_json::json!({}));
    let (is_new, members) = state
        .adapter
        .try_add_presence_member(
            &conn.app.id,
            channel,
            &conn.socket_id,
            &user_id,
            &user_info,
            conn.app.max_presence_members_per_channel,
        )
        .await
        .map_err(|err| {
            let status = match err {
                PresenceError::Full => 403,
                PresenceError::Unavailable => 503,
            };
            ServerMessage::subscription_error(channel, &err.to_string(), status)
        })?;
    let added = is_new.then(|| {
        let event = ServerMessage::member_added(channel, &user_id, &user_info);
        (user_id.clone(), event.to_json().into())
    });
    conn.set_presence(channel.to_owned(), user_id, user_info);
    Ok(PresenceJoin { members, added })
}

pub async fn handle(state: &Arc<AppState>, conn: &Arc<WsConnection>, msg: &ClientMessage) {
    let Some(data) = msg.data_object() else {
        return conn.send_error(4009, "Invalid data");
    };
    let Some(channel) = data.get("channel").and_then(Value::as_str) else {
        return conn.send_error(4009, "No channel provided");
    };
    let reject = |message, status| {
        conn.send(&ServerMessage::subscription_error(channel, message, status));
    };
    if !channels::is_valid_channel_name(channel) || channel.len() > conn.app.max_channel_name_length
    {
        return reject("Invalid channel name", 403);
    }

    let kind = ChannelKind::from_name(channel);
    let app_id = &conn.app.id;

    // Re-ack existing subscriptions without repeating joins, webhooks or replay.
    if conn.is_subscribed(channel) {
        if kind.is_presence() {
            let members = state.adapter.get_presence_members(app_id, channel).await;
            conn.send(&ServerMessage::presence_snapshot(channel, &members));
        } else {
            conn.send(&ServerMessage::subscription_succeeded(channel));
        }
        return;
    }

    let mut presence = None;
    if kind.requires_auth() {
        let Some(auth) = data.get("auth").and_then(Value::as_str) else {
            return reject("Authorization required", 401);
        };
        let channel_data = if kind.is_presence() {
            let Some(raw) = data.get("channel_data").and_then(Value::as_str) else {
                return reject("Presence channel requires channel_data", 403);
            };
            Some(raw)
        } else {
            None
        };
        if !auth::verify_channel_auth(
            &conn.app.key,
            &conn.app.secret,
            &conn.socket_id,
            channel,
            channel_data,
            auth,
        ) {
            return reject("Authorization failed", 401);
        }
        if let Some(raw) = channel_data {
            match join_presence(state, conn, channel, raw).await {
                Ok(join) => presence = Some(join),
                Err(error) => {
                    conn.send(&error);
                    return;
                }
            }
        }
    }

    let occupied = state
        .adapter
        .add_to_channel(app_id, &conn.socket_id, channel)
        .await;
    // Custom adapters may leave subscription tracking to the protocol layer.
    if !conn.is_subscribed(channel) {
        conn.add_channel(channel.to_owned());
    }
    if presence.is_none() {
        conn.send(&ServerMessage::subscription_succeeded(channel));
    }

    let webhook = state.webhooks.as_ref().and_then(|w| w.get(app_id));
    if state
        .adapter
        .is_channel_globally_occupied(app_id, channel, occupied)
        .await
        && let Some(wh) = webhook
    {
        wh.send(WebhookEvent::channel_occupied(channel));
    }

    if let Some(join) = presence {
        conn.send(&ServerMessage::presence_snapshot(channel, &join.members));
        if let Some((user_id, event)) = join.added {
            state
                .adapter
                .send_to_channel(app_id, channel, event, Some(&conn.socket_id))
                .await;
            if let Some(wh) = webhook {
                wh.send(WebhookEvent::member_added(channel, &user_id));
            }
        }
    } else {
        crate::webhook::send_subscription_count(
            state,
            app_id,
            channel,
            conn.app.enable_subscription_count_webhook,
        )
        .await;
    }

    if kind.is_cache() {
        replay_cache(state, conn, channel).await;
    }
}

/// Replay the last cached event for a cache channel, or send cache_miss.
async fn replay_cache(state: &Arc<AppState>, conn: &Arc<WsConnection>, channel: &str) {
    if !conn.app.enable_cache_channels {
        return;
    }
    let cache_key = crate::cache::channel_key(&conn.app.id, channel);
    match state.cache.get(&cache_key).await {
        Some(cached) => {
            conn.send_raw(bytes::Bytes::from(cached));
        }
        None => {
            conn.send(&ServerMessage::cache_miss(channel));
            if let Some(wh) = state.webhooks.as_ref().and_then(|w| w.get(&conn.app.id)) {
                wh.send(WebhookEvent::cache_miss(channel));
            }
        }
    }
}
