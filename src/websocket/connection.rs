use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;

use bytes::Bytes;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::app::App;
use crate::protocol::messages::ServerMessage;

pub struct WsConnection {
    pub socket_id: Arc<str>,
    pub app: Arc<App>,
    pub tx: mpsc::Sender<Bytes>,
    pub subscribed_channels: Mutex<HashSet<String>>,
    /// For presence channels: channel -> (user_id, user_info)
    pub presence: Mutex<HashMap<String, (String, serde_json::Value)>>,
    /// Authenticated user info (from pusher:signin)
    pub user: Mutex<Option<UserInfo>>,
    /// Whether a server ping has been sent and we're waiting for pong
    pinged: AtomicBool,
    /// An explicit user termination needs a final protocol error before closing.
    terminated: AtomicBool,
    force_close: CancellationToken,
}

#[derive(Debug, Clone)]
pub struct UserInfo {
    pub id: String,
    pub user_data: serde_json::Value,
}

impl WsConnection {
    pub fn new(socket_id: Arc<str>, app: Arc<App>, tx: mpsc::Sender<Bytes>) -> Self {
        Self {
            socket_id,
            app,
            tx,
            subscribed_channels: Mutex::new(HashSet::new()),
            presence: Mutex::new(HashMap::new()),
            user: Mutex::new(None),
            pinged: AtomicBool::new(false),
            terminated: AtomicBool::new(false),
            force_close: CancellationToken::new(),
        }
    }

    pub fn send(&self, msg: &ServerMessage) -> bool {
        self.send_raw(Bytes::from(msg.to_json()))
    }

    pub(crate) fn send_error(&self, code: u16, message: &str) {
        self.send(&ServerMessage::error(message, Some(code)));
    }

    pub fn send_raw(&self, json: Bytes) -> bool {
        self.send_raw_on(json, None)
    }

    pub(crate) fn send_raw_on(&self, json: Bytes, channel: Option<&str>) -> bool {
        let Err(err) = self.tx.try_send(json) else {
            return true;
        };
        if let mpsc::error::TrySendError::Full(_) = err
            && let Some(channel) = channel
            && !self.should_close()
        {
            tracing::warn!(
                socket_id = self.socket_id.as_ref(),
                channel,
                "Slow consumer: outbound buffer full, connection will be closed"
            );
        }
        self.force_close();
        false
    }

    /// Whether the connection should be forcefully closed (slow consumer or terminated).
    pub fn should_close(&self) -> bool {
        self.force_close.is_cancelled()
    }

    pub(crate) fn terminate(&self) {
        self.terminated.store(true, Ordering::Release);
        self.force_close();
    }

    pub(super) fn is_terminated(&self) -> bool {
        self.terminated.load(Ordering::Acquire)
    }

    /// Interrupt a pending write and wake the connection loop.
    pub fn force_close(&self) {
        self.force_close.cancel();
    }

    pub async fn closed(&self) {
        self.force_close.cancelled().await;
    }

    /// Mark that we sent a server ping and are waiting for pong.
    pub fn mark_pinged(&self) {
        self.pinged.store(true, Ordering::Relaxed);
    }

    /// Clear the pinged flag (received activity/pong).
    pub fn clear_pinged(&self) {
        self.pinged.store(false, Ordering::Relaxed);
    }

    /// Connection is stale if it was pinged but never responded.
    pub fn is_stale(&self) -> bool {
        self.pinged.load(Ordering::Relaxed)
    }

    pub fn add_channel(&self, channel: String) {
        self.subscribed_channels.lock().insert(channel);
    }

    pub fn remove_channel(&self, channel: &str) {
        self.subscribed_channels.lock().remove(channel);
    }

    pub fn is_subscribed(&self, channel: &str) -> bool {
        self.subscribed_channels.lock().contains(channel)
    }

    pub fn get_channels(&self) -> HashSet<String> {
        self.subscribed_channels.lock().clone()
    }

    pub(crate) fn take_channels(&self) -> HashSet<String> {
        std::mem::take(&mut *self.subscribed_channels.lock())
    }

    pub fn set_presence(&self, channel: String, user_id: String, user_info: serde_json::Value) {
        self.presence.lock().insert(channel, (user_id, user_info));
    }

    pub fn remove_presence(&self, channel: &str) -> Option<(String, serde_json::Value)> {
        self.presence.lock().remove(channel)
    }

    pub fn get_presence(&self, channel: &str) -> Option<(String, serde_json::Value)> {
        self.presence.lock().get(channel).cloned()
    }
}
