pub mod local;
pub mod namespace;
pub mod redis;

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use bytes::Bytes;

use crate::websocket::connection::WsConnection;

/// Result of channel info queries.
#[derive(Debug, Clone, Default)]
pub struct ChannelInfo {
    pub occupied: bool,
    pub subscription_count: usize,
    pub user_count: Option<usize>,
}

/// Why a presence join could not be committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresenceError {
    Full,
    Unavailable,
}

impl std::fmt::Display for PresenceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Full => "Over presence member limit",
            Self::Unavailable => "Presence service unavailable",
        })
    }
}

impl std::error::Error for PresenceError {}

/// Result of atomic connection admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admit {
    Ok,
    OverQuota,
    Unavailable,
}

/// Map a quota EVAL outcome to admission. `Ok(true)` admitted, `Ok(false)` over quota.
/// `Err` on an unlimited app (`limit < 0`) admits; `Err` on a finite limit is unavailable.
pub fn map_quota_eval(limit: i64, eval: Result<bool, ()>) -> Admit {
    match eval {
        Ok(true) => Admit::Ok,
        Ok(false) => Admit::OverQuota,
        Err(()) if limit < 0 => Admit::Ok,
        Err(()) => Admit::Unavailable,
    }
}

/// The adapter trait abstracts single-node and multi-node storage.
#[async_trait]
pub trait Adapter: Send + Sync + 'static {
    /// Add a socket to an app namespace.
    async fn add_socket(&self, app_id: &str, conn: Arc<WsConnection>);

    /// Atomically check the connection limit and add a socket.
    /// A negative limit means unlimited. Redis EVAL failure on a finite limit is `Unavailable`.
    async fn try_add_socket(&self, app_id: &str, conn: Arc<WsConnection>, _limit: i64) -> Admit {
        self.add_socket(app_id, conn).await;
        Admit::Ok
    }

    /// Remove a socket from an app namespace. Returns list of channels it was in.
    async fn remove_socket(&self, app_id: &str, socket_id: &str) -> Vec<String>;

    /// Add a socket to a channel. Returns true if channel was just created (occupied).
    async fn add_to_channel(&self, app_id: &str, socket_id: &str, channel: &str) -> bool;

    /// Remove a socket from a channel. Returns true if channel is now empty (vacated).
    async fn remove_from_channel(&self, app_id: &str, socket_id: &str, channel: &str) -> bool;

    /// Send a pre-serialized message to all sockets in a channel, optionally excluding one socket.
    /// Takes `Bytes` so the caller serializes once and recipients share the refcount.
    async fn send_to_channel(
        &self,
        app_id: &str,
        channel: &str,
        message: Bytes,
        excepting_id: Option<&str>,
    );

    /// Report a publish failure to a caller that can return a retryable error.
    async fn try_send_to_channel(
        &self,
        app_id: &str,
        channel: &str,
        message: Bytes,
        excepting_id: Option<&str>,
    ) -> anyhow::Result<()> {
        self.send_to_channel(app_id, channel, message, excepting_id)
            .await;
        Ok(())
    }

    /// Get the connection count for an app.
    async fn get_connection_count(&self, app_id: &str) -> usize;

    /// Get all channel names for an app.
    async fn get_channels(&self, app_id: &str) -> Vec<String>;

    /// Get info about a specific channel.
    async fn get_channel_info(&self, app_id: &str, channel: &str) -> ChannelInfo;

    /// Get the number of sockets in a channel.
    async fn get_channel_socket_count(&self, app_id: &str, channel: &str) -> usize;

    /// Batch channel socket counts. Default loops `get_channel_socket_count`.
    async fn get_channel_socket_counts(
        &self,
        app_id: &str,
        channels: &[String],
    ) -> HashMap<String, usize> {
        let mut out = HashMap::new();
        for ch in channels {
            out.insert(ch.clone(), self.get_channel_socket_count(app_id, ch).await);
        }
        out
    }

    /// Get presence members for a channel: user_id -> user_info.
    async fn get_presence_members(
        &self,
        app_id: &str,
        channel: &str,
    ) -> HashMap<String, serde_json::Value>;

    /// Add a presence member. Returns true if user was newly added (not already present).
    async fn add_presence_member(
        &self,
        app_id: &str,
        channel: &str,
        socket_id: &str,
        user_id: &str,
        user_info: &serde_json::Value,
    ) -> bool;

    /// Atomically check presence member limit, add a member, and return the current members.
    /// Returns whether this is the first socket for the user and the updated roster.
    async fn try_add_presence_member(
        &self,
        app_id: &str,
        channel: &str,
        socket_id: &str,
        user_id: &str,
        user_info: &serde_json::Value,
        _max_members: usize,
    ) -> Result<(bool, HashMap<String, serde_json::Value>), PresenceError> {
        // Default: no atomic check, just add and fetch members
        let is_new = self
            .add_presence_member(app_id, channel, socket_id, user_id, user_info)
            .await;
        let members = self.get_presence_members(app_id, channel).await;
        Ok((is_new, members))
    }

    /// Remove a presence member. Returns true if user has no more sockets (should emit member_removed).
    async fn remove_presence_member(
        &self,
        app_id: &str,
        channel: &str,
        socket_id: &str,
        user_id: &str,
    ) -> bool;

    /// Get presence user count for a channel.
    async fn get_presence_user_count(&self, app_id: &str, channel: &str) -> usize;

    /// Get all sockets for a user across all channels in an app.
    async fn get_sockets_for_user(&self, app_id: &str, user_id: &str) -> Vec<Arc<WsConnection>>;

    /// Terminate all connections for a user in an app.
    async fn terminate_user_connections(&self, app_id: &str, user_id: &str);

    async fn try_terminate_user_connections(
        &self,
        app_id: &str,
        user_id: &str,
    ) -> anyhow::Result<()> {
        self.terminate_user_connections(app_id, user_id).await;
        Ok(())
    }

    /// Get a socket by its ID.
    async fn get_socket(&self, app_id: &str, socket_id: &str) -> Option<Arc<WsConnection>>;

    /// Get local-only connection count (no cluster fan-out).
    async fn get_local_connection_count(&self, app_id: &str) -> usize {
        self.get_connection_count(app_id).await
    }

    /// Get local-only channels (no cluster fan-out).
    async fn get_local_channels(&self, app_id: &str) -> Vec<String> {
        self.get_channels(app_id).await
    }

    /// Number of channels on this node. Metrics only need the count.
    async fn get_local_channel_count(&self, app_id: &str) -> usize {
        self.get_local_channels(app_id).await.len()
    }

    /// Track a user->socket mapping (for terminate API).
    async fn add_user(&self, _app_id: &str, _user_id: &str, _socket_id: &str) {}

    /// Remove a user->socket mapping (for terminate API cleanup).
    async fn remove_user(&self, _app_id: &str, _user_id: &str, _socket_id: &str) {}

    /// Check if a channel became globally occupied (first subscriber across all nodes).
    /// In local mode, `locally_occupied` is already globally correct.
    /// In Redis cluster mode, uses SETNX for deduplication.
    async fn is_channel_globally_occupied(
        &self,
        _app_id: &str,
        _channel: &str,
        locally_occupied: bool,
    ) -> bool {
        locally_occupied
    }

    /// Check if a channel became globally vacated (no subscribers across all nodes).
    /// In local mode, `locally_vacated` is already globally correct.
    /// In Redis cluster mode, checks global socket count and cleans up the occupancy key.
    async fn is_channel_globally_vacated(
        &self,
        _app_id: &str,
        _channel: &str,
        locally_vacated: bool,
    ) -> bool {
        locally_vacated
    }

    /// Whether the adapter is fully ready to serve traffic.
    /// Local adapter is always ready; Redis adapter is ready after subscriptions
    /// are live and peer discovery is complete.
    fn is_ready(&self) -> bool {
        true
    }

    /// Snapshot of sockets on this node (for drain).
    async fn local_sockets(&self) -> Vec<Arc<WsConnection>> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_quota_eval_unlimited_eval_err_is_ok() {
        assert_eq!(map_quota_eval(-1, Err(())), Admit::Ok);
    }

    #[test]
    fn map_quota_eval_finite_eval_err_is_unavailable() {
        assert_eq!(map_quota_eval(10, Err(())), Admit::Unavailable);
    }

    #[test]
    fn map_quota_eval_over_quota() {
        assert_eq!(map_quota_eval(10, Ok(false)), Admit::OverQuota);
        assert_eq!(map_quota_eval(-1, Ok(false)), Admit::OverQuota);
    }

    #[test]
    fn map_quota_eval_success() {
        assert_eq!(map_quota_eval(10, Ok(true)), Admit::Ok);
        assert_eq!(map_quota_eval(-1, Ok(true)), Admit::Ok);
    }
}
