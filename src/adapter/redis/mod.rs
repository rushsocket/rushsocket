pub mod lua;
mod presence;
pub mod pubsub;
pub mod request_response;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, Weak};

use async_trait::async_trait;
use bytes::Bytes;
use dashmap::DashMap;
use redis::AsyncCommands;
use serde::{Deserialize, Serialize};
use tracing::{error, warn};

use super::local::LocalAdapter;
use super::{Adapter, Admit, ChannelInfo, PresenceError, map_quota_eval};
use crate::config::RedisConfig;
use crate::protocol::channels::ChannelKind;
use crate::websocket::connection::WsConnection;
use lua::QUOTA_LUA;
use pubsub::{RedisPubSub, RpcBatch};
use request_response::{RequestType, ResponsePayload};

const OCCUPANCY_TTL_SECS: i64 = 15;

/// Only a complete set of count replies can establish that a channel is empty.
fn peers_vacated(batch: &RpcBatch) -> Option<bool> {
    if !batch.has_all_responses() {
        return None;
    }
    batch
        .responses
        .iter()
        .try_fold(true, |empty, reply| match reply {
            ResponsePayload::Count { count } => Some(empty && *count == 0),
            ResponsePayload::Ack => None,
        })
}

#[derive(Serialize, Deserialize)]
struct AppStats {
    connections: usize,
    channels: HashMap<String, usize>,
}

type NodeStats = HashMap<String, AppStats>;
type AppLocks = DashMap<String, Arc<tokio::sync::Mutex<()>>>;

fn app_lock(locks: &AppLocks, app: &str) -> Arc<tokio::sync::Mutex<()>> {
    if let Some(lock) = locks.get(app) {
        return lock.clone();
    }
    locks.entry(app.to_owned()).or_default().clone()
}

pub struct RedisAdapter {
    local: LocalAdapter,
    pubsub: Arc<RedisPubSub>,
    node_id: String,
    prefix: String,
    cmd_conn: redis::aio::ConnectionManager,
    commands_ready: AtomicBool,
    tasks: OnceLock<tokio::task::JoinSet<()>>,
    heartbeat_lock: tokio::sync::Mutex<()>,
    /// Only channels whose first-local claim has run can be restored.
    occupancy_claims: tokio::sync::Mutex<HashSet<String>>,
    presence_locks: AppLocks,
    /// Serialize same-node quota admits/removes per app (snapshot → Lua → local).
    quota_locks: AppLocks,
}

impl RedisAdapter {
    pub async fn new(
        config: &RedisConfig,
        metrics: Arc<crate::metrics::Metrics>,
    ) -> Result<Self, redis::RedisError> {
        let node_id = uuid::Uuid::new_v4().to_string();
        let pubsub = Arc::new(RedisPubSub::new(config, &node_id, metrics).await?);
        let client = redis::Client::open(config.url.as_str())?;
        let cmd_conn = client.get_connection_manager().await?;

        Ok(Self {
            local: LocalAdapter::new(),
            pubsub,
            node_id,
            prefix: config.prefix.clone(),
            cmd_conn,
            commands_ready: AtomicBool::new(false),
            tasks: OnceLock::new(),
            heartbeat_lock: tokio::sync::Mutex::new(()),
            occupancy_claims: tokio::sync::Mutex::default(),
            presence_locks: DashMap::new(),
            quota_locks: DashMap::new(),
        })
    }

    fn connections_key(&self, app_id: &str) -> String {
        format!("{}:connections:{}", self.prefix, app_id)
    }

    /// Writes require the app's quota lock so count changes cannot overtake each other.
    async fn quota_eval(
        &self,
        app_id: &str,
        set_count: Option<i64>,
        limit: i64,
    ) -> Result<(bool, i64), redis::RedisError> {
        let key = self.connections_key(app_id);
        let stats_prefix = format!("{}:node_stats:", self.prefix);
        redis::cmd("EVAL")
            .arg(QUOTA_LUA)
            .arg(1)
            .arg(key)
            .arg(&self.node_id)
            .arg(set_count.unwrap_or(0))
            .arg(limit)
            .arg(i64::from(set_count.is_some()))
            .arg(stats_prefix)
            .query_async(&mut self.cmd_conn.clone())
            .await
    }

    fn occupancy_key(&self, app_id: &str, channel: &str) -> String {
        format!("{}:occupied:{}:{}", self.prefix, app_id, channel)
    }

    fn node_stats_key(&self, node_id: &str) -> String {
        format!("{}:node_stats:{}", self.prefix, node_id)
    }

    /// Collect local stats for this node (per-app connection counts and channel socket counts).
    fn collect_local_stats(&self) -> NodeStats {
        let mut apps = NodeStats::new();
        for app_id in self.local.get_app_ids() {
            let Some(ns) = self.local.get_ns(&app_id) else {
                continue;
            };
            let channels = ns
                .channels
                .iter()
                .map(|entry| (entry.key().clone(), entry.value().len()))
                .collect();
            apps.insert(
                app_id,
                AppStats {
                    connections: ns.get_connection_count(),
                    channels,
                },
            );
        }
        apps
    }

    fn remote_socket_count(stats: &[NodeStats], app_id: &str, channel: &str) -> usize {
        stats
            .iter()
            .filter_map(|node| node.get(app_id)?.channels.get(channel))
            .sum()
    }

    /// Read stats from all known remote nodes via Redis.
    async fn read_remote_stats(&self) -> Vec<NodeStats> {
        let node_ids = self.pubsub.get_known_node_ids();
        if node_ids.is_empty() {
            return vec![];
        }
        let keys: Vec<String> = node_ids.iter().map(|id| self.node_stats_key(id)).collect();
        let mut conn = self.cmd_conn.clone();
        let values: Vec<Option<Vec<u8>>> = match conn.mget(&keys).await {
            Ok(v) => v,
            Err(e) => {
                warn!("Failed to read remote stats from Redis: {}", e);
                return vec![];
            }
        };
        values
            .into_iter()
            .flatten()
            .filter_map(|s| serde_json::from_slice(&s).ok())
            .collect()
    }

    // Discovery also refreshes the lease so peers can count this node immediately.
    async fn refresh_heartbeat(&self) -> Result<(), redis::RedisError> {
        let _guard = self.heartbeat_lock.lock().await;
        let result = self.write_heartbeat().await;
        self.commands_ready.store(result.is_ok(), Ordering::Release);
        result
    }

    async fn write_heartbeat(&self) -> Result<(), redis::RedisError> {
        let stats = self.collect_local_stats();
        let mut conn = self.cmd_conn.clone();
        let data = serde_json::to_vec(&stats).expect("node stats contain only names and counts");
        conn.set_ex::<_, _, ()>(self.node_stats_key(&self.node_id), data, 15)
            .await?;
        for (app, snapshot) in &stats {
            self.refresh_presence(app, &snapshot.channels).await?;
            let _guard = app_lock(&self.quota_locks, app).lock_owned().await;
            // Re-read under the lock. A connection may have arrived during SETEX.
            let count = self.local.get_connection_count(app).await as i64;
            self.quota_eval(app, Some(count), -1).await?;
        }
        self.refresh_occupancy().await
    }

    async fn refresh_occupancy(&self) -> Result<(), redis::RedisError> {
        let keys: Vec<_> = self.occupancy_claims.lock().await.iter().cloned().collect();
        if keys.is_empty() {
            return Ok(());
        }
        let mut conn = self.cmd_conn.clone();
        let mut pipe = redis::pipe();
        for key in &keys {
            pipe.cmd("EXPIRE").arg(key).arg(OCCUPANCY_TTL_SECS);
        }
        let renewed: Vec<bool> = pipe.query_async(&mut conn).await?;
        if renewed.iter().all(|ok| *ok) {
            return Ok(());
        }

        // Redis may have lost the keys. Serialize only the repair with local
        // last leaves. NX preserves any newer token already claimed by a peer.
        let claims = self.occupancy_claims.lock().await;
        let mut repair = redis::pipe();
        for (key, ok) in keys.iter().zip(renewed) {
            if !ok && claims.contains(key) {
                repair
                    .cmd("SET")
                    .arg(key)
                    .arg(uuid::Uuid::new_v4().to_string())
                    .arg("EX")
                    .arg(OCCUPANCY_TTL_SECS)
                    .arg("NX")
                    .ignore();
            }
        }
        if !repair.is_empty() {
            repair.query_async::<()>(&mut conn).await?;
        }
        Ok(())
    }

    async fn stop_refreshing(&self, app: &str, channel: &str) {
        let mut claims = self.occupancy_claims.lock().await;
        if self.local.get_channel_socket_count(app, channel).await == 0 {
            claims.remove(&self.occupancy_key(app, channel));
        }
    }

    async fn stats_heartbeat_loop(adapter: Weak<Self>) {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            let Some(adapter) = adapter.upgrade() else {
                return;
            };
            if let Err(e) = adapter.refresh_heartbeat().await {
                warn!("Redis state heartbeat failed: {e}");
            }
        }
    }

    /// Start the listener once. Dropping the adapter aborts its background tasks.
    pub async fn start_listening(self: &Arc<Self>) {
        self.tasks.get_or_init(|| {
            let mut tasks = tokio::task::JoinSet::new();
            tasks.spawn(self.pubsub.clone().heartbeat_loop());
            tasks.spawn(Self::stats_heartbeat_loop(Arc::downgrade(self)));

            let adapter = Arc::downgrade(self);
            let pubsub = self.pubsub.clone();
            tasks.spawn(async move {
                loop {
                    pubsub.clone().listen_weak(adapter.clone()).await;
                    warn!("Redis pub/sub listen exited; restarting");
                }
            });
            tasks
        });
    }

    /// Handle an incoming broadcast message from another node.
    pub async fn handle_broadcast(&self, sender_node: &str, payload: &pubsub::BroadcastMessage) {
        if sender_node != self.node_id {
            self.deliver_broadcast(payload.clone()).await;
        }
    }

    async fn deliver_broadcast(&self, payload: pubsub::BroadcastMessage) {
        match payload {
            pubsub::BroadcastMessage::ChannelMessage {
                app_id,
                channel,
                message,
                excepting_id,
            } => {
                self.local
                    .send_to_channel(
                        &app_id,
                        &channel,
                        Bytes::from(message),
                        excepting_id.as_deref(),
                    )
                    .await;
            }
            pubsub::BroadcastMessage::TerminateUser { app_id, user_id } => {
                self.local
                    .terminate_user_connections(&app_id, &user_id)
                    .await;
            }
            pubsub::BroadcastMessage::Heartbeat => {
                // No-op — heartbeats are handled in the subscriber loop
            }
        }
    }

    /// Handle an incoming request from another node and produce a response.
    pub async fn handle_request(&self, request: &request_response::Request) -> ResponsePayload {
        match &request.request_type {
            RequestType::GetChannelSocketCount { app_id, channel } => {
                let count = self.local.get_channel_socket_count(app_id, channel).await;
                ResponsePayload::Count { count }
            }
            RequestType::TerminateUser { app_id, user_id } => {
                self.local.terminate_user_connections(app_id, user_id).await;
                ResponsePayload::Ack
            }
            RequestType::DiscoverPeers => ResponsePayload::Ack,
        }
    }
}

#[async_trait]
impl Adapter for RedisAdapter {
    async fn add_socket(&self, app_id: &str, conn: Arc<WsConnection>) {
        self.local.add_socket(app_id, conn).await;
    }

    async fn try_add_socket(&self, app_id: &str, conn: Arc<WsConnection>, limit: i64) -> Admit {
        let _guard = app_lock(&self.quota_locks, app_id).lock_owned().await;
        let local_count = self.local.get_connection_count(app_id).await as i64;
        let result = self
            .quota_eval(app_id, Some(local_count + 1), limit)
            .await
            .map(|(admitted, _)| admitted)
            .map_err(|e| warn!("Redis quota EVAL failed: {e}"));
        let admission = map_quota_eval(limit, result);
        if admission != Admit::Ok {
            return admission;
        }
        // A duplicate socket ID must leave the existing local socket and quota intact.
        let local = self.local.try_add_socket(app_id, conn, -1).await;
        if local != Admit::Ok
            && let Err(e) = self.quota_eval(app_id, Some(local_count), -1).await
        {
            warn!("Redis quota rollback failed: {e}");
        }
        local
    }

    async fn remove_socket(&self, app_id: &str, socket_id: &str) -> Vec<String> {
        let _guard = app_lock(&self.quota_locks, app_id).lock_owned().await;
        let vacated = self.local.remove_socket(app_id, socket_id).await;
        for channel in &vacated {
            self.stop_refreshing(app_id, channel).await;
        }
        let count = self.local.get_connection_count(app_id).await as i64;
        if let Err(e) = self.quota_eval(app_id, Some(count), -1).await {
            warn!("Redis quota HSET on remove failed: {e}");
        }
        vacated
    }

    async fn add_to_channel(&self, app_id: &str, socket_id: &str, channel: &str) -> bool {
        self.local.add_to_channel(app_id, socket_id, channel).await
    }

    async fn remove_from_channel(&self, app_id: &str, socket_id: &str, channel: &str) -> bool {
        let vacated = self
            .local
            .remove_from_channel(app_id, socket_id, channel)
            .await;
        if vacated {
            self.stop_refreshing(app_id, channel).await;
        }
        vacated
    }

    async fn send_to_channel(
        &self,
        app_id: &str,
        channel: &str,
        message: Bytes,
        excepting_id: Option<&str>,
    ) {
        if let Err(e) = self
            .try_send_to_channel(app_id, channel, message, excepting_id)
            .await
        {
            error!("Channel publish failed: {e}");
        }
    }

    async fn try_send_to_channel(
        &self,
        app_id: &str,
        channel: &str,
        message: Bytes,
        excepting_id: Option<&str>,
    ) -> anyhow::Result<()> {
        let broadcast = pubsub::BroadcastMessage::ChannelMessage {
            app_id,
            channel,
            message: std::str::from_utf8(&message)?,
            excepting_id,
        };
        let published = self
            .pubsub
            .publish_broadcast(self.node_id.as_str(), broadcast)
            .await;
        // Send to local sockets (Bytes refcount shared across recipients)
        self.local
            .send_to_channel(app_id, channel, message, excepting_id)
            .await;
        Ok(published?)
    }

    async fn get_connection_count(&self, app_id: &str) -> usize {
        match self.quota_eval(app_id, None, -1).await {
            Ok((_, sum)) => sum.max(0) as usize,
            Err(e) => {
                warn!("Redis quota GET failed: {e}");
                self.local.get_connection_count(app_id).await
            }
        }
    }

    async fn get_channels(&self, app_id: &str) -> Vec<String> {
        let mut all_channels: HashSet<_> =
            self.local.get_channels(app_id).await.into_iter().collect();
        for mut stats in self.read_remote_stats().await {
            if let Some(app) = stats.remove(app_id) {
                all_channels.extend(app.channels.into_keys());
            }
        }
        all_channels.into_iter().collect()
    }

    async fn get_channel_info(&self, app_id: &str, channel: &str) -> ChannelInfo {
        let subscription_count = self.get_channel_socket_count(app_id, channel).await;
        let kind = ChannelKind::from_name(channel);
        let user_count = if kind.is_presence() {
            Some(self.get_presence_user_count(app_id, channel).await)
        } else {
            None
        };
        ChannelInfo {
            occupied: subscription_count > 0,
            subscription_count,
            user_count,
        }
    }

    async fn get_channel_socket_count(&self, app_id: &str, channel: &str) -> usize {
        let remote_stats = self.read_remote_stats().await;
        let local = self.local.get_channel_socket_count(app_id, channel).await;
        local + Self::remote_socket_count(&remote_stats, app_id, channel)
    }

    async fn get_channel_socket_counts(
        &self,
        app_id: &str,
        channels: &[String],
    ) -> HashMap<String, usize> {
        if channels.is_empty() {
            return HashMap::new();
        }
        let remote_stats = self.read_remote_stats().await;
        let mut counts = self.local.get_channel_socket_counts(app_id, channels).await;
        for (channel, count) in &mut counts {
            *count += Self::remote_socket_count(&remote_stats, app_id, channel);
        }
        counts
    }

    async fn get_presence_members(
        &self,
        app_id: &str,
        channel: &str,
    ) -> HashMap<String, serde_json::Value> {
        match self.read_members(app_id, channel).await {
            Ok(members) => members,
            Err(e) => {
                warn!("Redis presence read failed: {e}");
                self.local.get_presence_members(app_id, channel).await
            }
        }
    }

    async fn add_presence_member(
        &self,
        app_id: &str,
        channel: &str,
        socket_id: &str,
        user_id: &str,
        user_info: &serde_json::Value,
    ) -> bool {
        self.try_add_presence_member(app_id, channel, socket_id, user_id, user_info, usize::MAX)
            .await
            .is_ok_and(|(is_new, _)| is_new)
    }

    async fn try_add_presence_member(
        &self,
        app_id: &str,
        channel: &str,
        socket_id: &str,
        user_id: &str,
        user_info: &serde_json::Value,
        max_members: usize,
    ) -> Result<(bool, HashMap<String, serde_json::Value>), PresenceError> {
        self.join_presence(app_id, channel, socket_id, user_id, user_info, max_members)
            .await
    }

    async fn remove_presence_member(
        &self,
        app_id: &str,
        channel: &str,
        socket_id: &str,
        user_id: &str,
    ) -> bool {
        self.leave_presence(app_id, channel, socket_id, user_id)
            .await
    }

    async fn get_presence_user_count(&self, app_id: &str, channel: &str) -> usize {
        match self
            .presence_command(app_id, channel, "count")
            .query_async(&mut self.cmd_conn.clone())
            .await
        {
            Ok(count) => count,
            Err(e) => {
                warn!("Redis presence count failed: {e}");
                self.local.get_presence_user_count(app_id, channel).await
            }
        }
    }

    async fn get_sockets_for_user(&self, app_id: &str, user_id: &str) -> Vec<Arc<WsConnection>> {
        // Only return local sockets (can't return remote Arc<WsConnection>)
        self.local.get_sockets_for_user(app_id, user_id).await
    }

    async fn terminate_user_connections(&self, app_id: &str, user_id: &str) {
        if let Err(e) = self.try_terminate_user_connections(app_id, user_id).await {
            warn!("Cluster termination incomplete: {e}");
        }
    }

    async fn try_terminate_user_connections(
        &self,
        app_id: &str,
        user_id: &str,
    ) -> anyhow::Result<()> {
        self.local.terminate_user_connections(app_id, user_id).await;
        anyhow::ensure!(self.is_ready(), "Redis adapter is recovering");
        let batch = self
            .pubsub
            .request(
                &self.node_id,
                RequestType::TerminateUser {
                    app_id: app_id.to_owned(),
                    user_id: user_id.to_owned(),
                },
            )
            .await?;
        anyhow::ensure!(batch.acknowledged(), "missing peer acknowledgement");
        Ok(())
    }

    async fn get_socket(&self, app_id: &str, socket_id: &str) -> Option<Arc<WsConnection>> {
        self.local.get_socket(app_id, socket_id).await
    }

    async fn get_local_connection_count(&self, app_id: &str) -> usize {
        self.local.get_connection_count(app_id).await
    }

    async fn get_local_channel_count(&self, app_id: &str) -> usize {
        self.local.get_local_channel_count(app_id).await
    }

    async fn get_local_channels(&self, app_id: &str) -> Vec<String> {
        self.local.get_channels(app_id).await
    }

    async fn add_user(&self, app_id: &str, user_id: &str, socket_id: &str) {
        self.local.add_user(app_id, user_id, socket_id).await;
        if !self.pubsub.is_subscribed()
            && let Some(socket) = self.local.get_socket(app_id, socket_id).await
        {
            socket.force_close();
        }
    }

    async fn remove_user(&self, app_id: &str, user_id: &str, socket_id: &str) {
        self.local.remove_user(app_id, user_id, socket_id).await;
    }

    async fn is_channel_globally_occupied(
        &self,
        app_id: &str,
        channel: &str,
        locally_occupied: bool,
    ) -> bool {
        if !locally_occupied {
            return false;
        }
        let key = self.occupancy_key(app_id, channel);
        let mut conn = self.cmd_conn.clone();
        let claim = redis::cmd("EVAL")
            .arg(lua::CLAIM_OCCUPANCY)
            .arg(1)
            .arg(&key)
            .arg(uuid::Uuid::new_v4().to_string())
            .arg(OCCUPANCY_TTL_SECS)
            .query_async(&mut conn)
            .await;
        {
            let mut claims = self.occupancy_claims.lock().await;
            if self.local.get_channel_socket_count(app_id, channel).await > 0 {
                claims.insert(key);
            }
        }
        match claim {
            Ok(first) => first,
            Err(e) => {
                warn!("Redis occupancy claim failed: {e}");
                false
            }
        }
    }

    async fn is_channel_globally_vacated(
        &self,
        app_id: &str,
        channel: &str,
        locally_vacated: bool,
    ) -> bool {
        if !locally_vacated {
            return false;
        }
        let key = self.occupancy_key(app_id, channel);
        let mut conn = self.cmd_conn.clone();
        let token = match conn.get::<_, Option<String>>(&key).await {
            Ok(Some(token)) => token,
            Ok(None) => return false,
            Err(e) => {
                warn!("Redis occupancy read failed: {e}");
                return false;
            }
        };
        // Heartbeat snapshots are too stale to decide when to release a claim.
        let local_count = self.local.get_channel_socket_count(app_id, channel).await;
        if local_count > 0 {
            return false;
        }
        let request = RequestType::GetChannelSocketCount {
            app_id: app_id.to_string(),
            channel: channel.to_string(),
        };
        let incomplete = &self.pubsub.metrics.vacate_rpc_incomplete;
        let batch = match self.pubsub.request(&self.node_id, request).await {
            Ok(batch) => batch,
            Err(e) => {
                incomplete.fetch_add(1, Ordering::Relaxed);
                warn!("Vacate RPC failed: {e}");
                return false;
            }
        };
        let Some(vacated) = peers_vacated(&batch) else {
            incomplete.fetch_add(1, Ordering::Relaxed);
            warn!(
                expected = batch.expected,
                received = batch.responses.len(),
                "Missing or invalid peer counts, keeping occupancy"
            );
            return false;
        };
        if !vacated {
            return false;
        }
        redis::cmd("EVAL")
            .arg(lua::RELEASE_OCCUPANCY)
            .arg(1)
            .arg(&key)
            .arg(token)
            .query_async(&mut conn)
            .await
            .unwrap_or_else(|e| {
                warn!("Redis occupancy release failed: {e}");
                false
            })
    }

    fn is_ready(&self) -> bool {
        self.pubsub.is_subscribed() && self.commands_ready.load(Ordering::Acquire)
    }

    async fn local_sockets(&self) -> Vec<Arc<WsConnection>> {
        self.local.local_sockets().await
    }
}

#[cfg(test)]
mod occupancy_tests {
    use super::{
        ResponsePayload::{Ack, Count},
        RpcBatch, peers_vacated,
    };

    #[test]
    fn no_peers_is_vacated() {
        assert_eq!(
            peers_vacated(&RpcBatch {
                expected: 0,
                complete: true,
                responses: vec![]
            }),
            Some(true)
        );
    }

    #[test]
    fn all_peer_counts_must_be_zero() {
        let mut batch = RpcBatch {
            expected: 2,
            complete: true,
            responses: vec![Count { count: 0 }, Count { count: 0 }],
        };
        assert_eq!(peers_vacated(&batch), Some(true));
        batch.responses[1] = Count { count: 1 };
        assert_eq!(peers_vacated(&batch), Some(false));
    }

    #[test]
    fn missing_and_unexpected_replies_keep_occupancy() {
        for expected in [0, 2] {
            let batch = RpcBatch {
                expected,
                complete: true,
                responses: vec![Count { count: 0 }],
            };
            assert_eq!(peers_vacated(&batch), None);
        }
    }

    #[test]
    fn acknowledgements_are_not_counts() {
        let batch = RpcBatch {
            expected: 1,
            complete: true,
            responses: vec![Ack],
        };
        assert_eq!(peers_vacated(&batch), None);
    }

    #[test]
    fn timeout_keeps_occupancy_even_if_the_number_of_replies_matches() {
        let batch = RpcBatch {
            expected: 1,
            complete: false,
            responses: vec![Count { count: 0 }],
        };
        assert_eq!(peers_vacated(&batch), None);
    }
}

#[cfg(test)]
mod live_tests {
    use redis::AsyncCommands;

    #[tokio::test]
    async fn quota_uses_absolute_counts_and_reaps_missing_peers() -> redis::RedisResult<()> {
        let Ok(url) = std::env::var("REDIS_URL") else {
            return Ok(());
        };
        let config = super::RedisConfig {
            url,
            prefix: uuid::Uuid::new_v4().to_string(),
            ..Default::default()
        };
        let adapter = super::RedisAdapter::new(&config, Default::default()).await?;
        let mut conn = adapter.cmd_conn.clone();
        let hash = adapter.connections_key("app");
        let live = adapter.node_stats_key("peer");
        conn.set_ex::<_, _, ()>(&live, "{}", 30).await?;
        conn.hset_multiple::<_, _, _, ()>(&hash, &[("peer", 2), ("stale", 99)])
            .await?;
        conn.expire::<_, ()>(&hash, 30).await?;

        let _guard = super::app_lock(&adapter.quota_locks, "app")
            .lock_owned()
            .await;
        let quota = |count, limit| adapter.quota_eval("app", count, limit);
        assert_eq!(quota(Some(2), 4).await?, (true, 4));
        assert!(!conn.hexists::<_, _, bool>(&hash, "stale").await?);
        assert_eq!(quota(Some(2), 4).await?, (true, 4));
        assert_eq!(quota(Some(3), 4).await?, (false, 5));
        assert_eq!(quota(None, -1).await?, (true, 4));
        assert_eq!(quota(Some(3), -1).await?, (true, 5));
        conn.del::<_, ()>(&live).await?;
        assert_eq!(quota(None, -1).await?, (true, 3));
        conn.del::<_, ()>(&hash).await?;
        Ok(())
    }
}
