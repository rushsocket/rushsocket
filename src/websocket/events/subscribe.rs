use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;

use crate::auth;
use crate::protocol::channels::{self, ChannelKind};
use crate::protocol::messages::{ClientMessage, ServerMessage};
use crate::state::AppState;
use crate::webhook::WebhookEvent;
use crate::websocket::connection::WsConnection;

struct PresenceJoin {
    user_id: String,
    user_info: Value,
    is_new: bool,
    members: HashMap<String, Value>,
}

async fn join_presence(
    state: &AppState,
    conn: &WsConnection,
    channel: &str,
    raw: &str,
) -> Result<PresenceJoin, &'static str> {
    let mut data: Value = serde_json::from_str(raw).map_err(|_| "Invalid channel_data JSON")?;
    let user_id = data
        .get("user_id")
        .and_then(super::user_id)
        .ok_or("channel_data must contain user_id")?;
    if data.to_string().len() > conn.app.max_presence_member_size_in_kb.saturating_mul(1024) {
        return Err("Member data too large");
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
        .map_err(|_| "Over presence member limit")?;
    Ok(PresenceJoin {
        user_id,
        user_info,
        is_new,
        members,
    })
}

pub async fn handle(state: &Arc<AppState>, conn: &Arc<WsConnection>, msg: &ClientMessage) {
    let Some(data) = msg.data_object() else {
        conn.send(&ServerMessage::error("Invalid data", Some(4009)));
        return;
    };
    let Some(channel) = data.get("channel").and_then(Value::as_str) else {
        conn.send(&ServerMessage::error("No channel provided", Some(4009)));
        return;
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
                Err(message) => return reject(message, 403),
            }
        }
    }

    let occupied = state
        .adapter
        .add_to_channel(app_id, &conn.socket_id, channel)
        .await;
    conn.add_channel(channel.to_owned());
    if let Some(join) = &presence {
        conn.set_presence(
            channel.to_owned(),
            join.user_id.clone(),
            join.user_info.clone(),
        );
    } else {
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
        if join.is_new {
            let added = ServerMessage::member_added(channel, &join.user_id, &join.user_info);
            state
                .adapter
                .send_to_channel(
                    app_id,
                    channel,
                    added.to_json().into(),
                    Some(&conn.socket_id),
                )
                .await;
            if let Some(wh) = webhook {
                wh.send(WebhookEvent::member_added(channel, &join.user_id));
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
    let cache_key = format!("cache:{}:{}", conn.app.id, channel);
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
