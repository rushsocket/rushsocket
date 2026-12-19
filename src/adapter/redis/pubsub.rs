use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use anyhow::Context;
use dashmap::DashMap;
use futures_util::StreamExt;
use redis::AsyncCommands;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{self, error::TrySendError};
use tokio::task::JoinSet;
use tracing::{debug, error, info, warn};

use super::RedisAdapter;
use super::request_response::{Request, RequestType, Response, ResponsePayload};
use crate::config::RedisConfig;
use crate::metrics::Metrics;

const HEARTBEAT_INTERVAL: u64 = 30;
// Close signed-in sessions before peers age this node out after two missed heartbeats.
const SUBSCRIBER_TIMEOUT: u64 = HEARTBEAT_INTERVAL + 15;

/// Receivers own strings while queued. Publishers can serialize borrowed fields
/// directly, including a full event frame, using the same wire format.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum BroadcastMessage<S = String> {
    ChannelMessage {
        app_id: S,
        channel: S,
        message: S,
        excepting_id: Option<S>,
    },
    TerminateUser {
        app_id: S,
        user_id: S,
    },
    /// Periodic heartbeat to keep Redis pub/sub connections alive.
    Heartbeat,
}

/// Envelope for all pub/sub messages.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PubSubEnvelope<S = String> {
    pub sender_node: S,
    pub payload: PubSubPayload<S>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum PubSubPayload<S = String> {
    Broadcast(BroadcastMessage<S>),
    Request(Request),
    Response(Response),
}

/// Remove the reply channel even if the HTTP request is cancelled.
struct PendingRequest<'a> {
    id: String,
    pending: &'a DashMap<String, mpsc::Sender<Response>>,
}

impl Drop for PendingRequest<'_> {
    fn drop(&mut self) {
        self.pending.remove(&self.id);
    }
}

pub struct RpcBatch {
    pub expected: usize,
    pub complete: bool,
    pub responses: Vec<ResponsePayload>,
}

impl RpcBatch {
    pub(super) fn has_all_responses(&self) -> bool {
        self.complete && self.responses.len() == self.expected
    }

    pub(super) fn acknowledged(&self) -> bool {
        self.has_all_responses()
            && self
                .responses
                .iter()
                .all(|r| matches!(r, ResponsePayload::Ack))
    }
}

pub struct RedisPubSub {
    client: redis::Client,
    // A broadcast burst must not delay peer requests or replies.
    broadcast_conn: redis::aio::ConnectionManager,
    control_conn: redis::aio::ConnectionManager,
    broadcast_channel: String,
    request_channel: String,
    response_prefix: String,
    request_timeout: Duration,
    pending: DashMap<String, mpsc::Sender<Response>>,
    node_id: String,
    known_nodes: DashMap<String, std::time::Instant>,
    subscribed: AtomicBool,
    pub(crate) metrics: Arc<Metrics>,
}

struct ResponseWork {
    target_node: String,
    response: Response,
}

impl RedisPubSub {
    pub async fn new(
        config: &RedisConfig,
        node_id: &str,
        metrics: Arc<Metrics>,
    ) -> Result<Self, redis::RedisError> {
        let client = redis::Client::open(config.url.as_str())?;
        let broadcast_conn = client.get_connection_manager().await?;
        let control_conn = client.get_connection_manager().await?;

        Ok(Self {
            client,
            broadcast_conn,
            control_conn,
            broadcast_channel: format!("{}#broadcast", config.prefix),
            request_channel: format!("{}#request", config.prefix),
            response_prefix: format!("{}#response:", config.prefix),
            request_timeout: Duration::from_millis(config.request_timeout),
            pending: DashMap::new(),
            node_id: node_id.to_string(),
            known_nodes: DashMap::new(),
            subscribed: AtomicBool::new(false),
            metrics,
        })
    }

    fn response_channel(&self, node: &str) -> String {
        format!("{}{node}", self.response_prefix)
    }

    /// Publish a broadcast message to all nodes.
    pub async fn publish(
        &self,
        sender_node: &str,
        message: &BroadcastMessage,
    ) -> Result<(), redis::RedisError> {
        self.publish_broadcast(sender_node.to_owned(), message.clone())
            .await
    }

    pub(super) async fn publish_broadcast<S: Serialize>(
        &self,
        sender_node: S,
        message: BroadcastMessage<S>,
    ) -> Result<(), redis::RedisError> {
        let envelope = PubSubEnvelope {
            sender_node,
            payload: PubSubPayload::Broadcast(message),
        };
        let json = serde_json::to_vec(&envelope).expect("serializable broadcast");
        self.broadcast_conn
            .clone()
            .publish(&self.broadcast_channel, json)
            .await
    }

    /// Count subscribers at publication and require a distinct response from
    /// each known peer as well. A missing subscriber or lost response fails closed.
    pub async fn request(
        &self,
        sender_node: &str,
        request_type: RequestType,
    ) -> Result<RpcBatch, redis::RedisError> {
        let mut required: HashSet<_> = if matches!(request_type, RequestType::DiscoverPeers) {
            HashSet::new()
        } else {
            self.get_known_node_ids().into_iter().collect()
        };
        required.insert(self.node_id.clone());
        let pending = PendingRequest {
            id: uuid::Uuid::new_v4().to_string(),
            pending: &self.pending,
        };
        let (tx, mut rx) = mpsc::channel(required.len().max(64));
        self.pending.insert(pending.id.clone(), tx);
        let envelope = PubSubEnvelope {
            sender_node,
            payload: PubSubPayload::Request(Request {
                request_id: pending.id.clone(),
                sender_node: sender_node.to_string(),
                request_type,
            }),
        };
        let json = serde_json::to_string(&envelope).expect("serializable RPC request");
        let subscribers: usize = self
            .control_conn
            .clone()
            .publish(&self.request_channel, json)
            .await?;
        let expected = subscribers.max(required.len());
        let mut responses = HashMap::new();
        let complete = tokio::time::timeout(self.request_timeout, async {
            while responses.len() < expected || !required.is_empty() {
                let Some(response) = rx.recv().await else {
                    return false;
                };
                required.remove(&response.responder_node);
                responses.insert(response.responder_node, response.payload);
            }
            true
        })
        .await
        .unwrap_or(false);
        responses.remove(&self.node_id);
        Ok(RpcBatch {
            expected: expected.saturating_sub(1),
            complete,
            responses: responses.into_values().collect(),
        })
    }

    async fn send_response(
        &self,
        target_node: &str,
        response: Response,
    ) -> Result<(), redis::RedisError> {
        let channel = self.response_channel(target_node);
        let envelope = PubSubEnvelope {
            sender_node: self.node_id.as_str(),
            payload: PubSubPayload::Response(response),
        };
        let json = serde_json::to_string(&envelope).expect("serializable RPC response");
        self.control_conn.clone().publish(channel, json).await
    }

    /// Record that a peer node is alive (called on any message from that node).
    fn record_peer(&self, node_id: &str) {
        let now = std::time::Instant::now();
        if let Some(mut seen) = self.known_nodes.get_mut(node_id) {
            *seen = now;
        } else {
            self.known_nodes.insert(node_id.to_owned(), now);
        }
    }

    /// Whether this node's Redis subscriptions are live and peer discovery is complete.
    pub fn is_subscribed(&self) -> bool {
        self.subscribed.load(Ordering::Acquire)
    }

    /// Get IDs of all known peer nodes (excluding self).
    pub fn get_known_node_ids(&self) -> Vec<String> {
        let stale_threshold = Duration::from_secs(HEARTBEAT_INTERVAL * 2);
        let now = std::time::Instant::now();
        self.known_nodes
            .retain(|_, last_seen| now.duration_since(*last_seen) < stale_threshold);
        self.known_nodes.iter().map(|e| e.key().clone()).collect()
    }

    /// Subscribe and listen for messages. Returns when worker senders are Closed.
    /// Subscribe-socket death reconnects inside this call with the same senders.
    pub async fn listen(self: Arc<Self>, adapter: Arc<RedisAdapter>) {
        self.listen_weak(Arc::downgrade(&adapter)).await;
    }

    pub(super) async fn listen_weak(self: Arc<Self>, adapter: Weak<RedisAdapter>) {
        let (fanout_tx, mut fanout_rx) = mpsc::channel::<BroadcastMessage>(1024);
        let (resp_tx, mut resp_rx) = mpsc::channel::<ResponseWork>(1024);

        // Workers survive a reconnect, but are cancelled with this listener.
        let mut workers = JoinSet::new();
        let adapter_fan = adapter.clone();
        workers.spawn(async move {
            while let Some(work) = fanout_rx.recv().await {
                let Some(adapter) = adapter_fan.upgrade() else {
                    return;
                };
                adapter.deliver_broadcast(work).await;
            }
        });
        let responder = self.clone();
        workers.spawn(async move {
            while let Some(work) = resp_rx.recv().await {
                if let Err(e) = responder
                    .send_response(&work.target_node, work.response)
                    .await
                {
                    warn!("Failed to send response: {}", e);
                }
            }
        });

        loop {
            let result = self.subscribe_loop(&adapter, &fanout_tx, &resp_tx).await;
            if self.subscribed.swap(false, Ordering::AcqRel)
                && let Some(adapter) = adapter.upgrade()
            {
                adapter.local.close_signed_in_sockets();
            }
            let Err(e) = result else { return };
            error!("Redis subscription failed, reconnecting in 1s: {e}");
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    async fn announce(&self) {
        if let Err(e) = self
            .publish_broadcast(self.node_id.as_str(), BroadcastMessage::Heartbeat)
            .await
        {
            warn!("Redis heartbeat failed: {e}");
        }
    }

    pub(crate) async fn heartbeat_loop(self: Arc<Self>) {
        loop {
            tokio::time::sleep(Duration::from_secs(HEARTBEAT_INTERVAL)).await;
            self.announce().await;
        }
    }

    async fn discover(&self, adapter: &Weak<RedisAdapter>) -> anyhow::Result<()> {
        let batch = self
            .request(&self.node_id, RequestType::DiscoverPeers)
            .await?;
        anyhow::ensure!(batch.acknowledged(), "peer discovery incomplete");
        adapter
            .upgrade()
            .context("adapter dropped")?
            .refresh_heartbeat()
            .await?;
        self.subscribed.store(true, Ordering::Release);
        Ok(())
    }

    async fn subscribe_loop(
        &self,
        adapter: &Weak<RedisAdapter>,
        fanout_tx: &mpsc::Sender<BroadcastMessage>,
        resp_tx: &mpsc::Sender<ResponseWork>,
    ) -> anyhow::Result<()> {
        let mut pubsub = self.client.get_async_pubsub().await?;
        let response_channel = self.response_channel(&self.node_id);
        pubsub
            .subscribe(&[
                &self.broadcast_channel,
                &self.request_channel,
                &response_channel,
            ])
            .await?;
        info!("Redis pub/sub connected");
        self.announce().await;

        // Discovery needs replies from this stream. A disconnect must cancel
        // discovery before it can mark a new subscription ready.
        let discovery = self.discover(adapter);
        tokio::pin!(discovery);
        let mut discovering = true;
        let mut messages = pubsub.on_message();
        let timeout = Duration::from_secs(SUBSCRIBER_TIMEOUT);
        loop {
            let msg = tokio::select! {
                result = &mut discovery, if discovering => {
                    result?;
                    discovering = false;
                    continue;
                }
                msg = tokio::time::timeout(timeout, messages.next()) => {
                    msg.context("Redis subscriber timed out")?.context("Redis stream ended")?
                }
            };

            let envelope: PubSubEnvelope = match serde_json::from_slice(msg.get_payload_bytes()) {
                Ok(envelope) => envelope,
                Err(e) => {
                    warn!("Invalid Redis pub/sub message: {e}");
                    continue;
                }
            };
            if envelope.sender_node != self.node_id {
                self.record_peer(&envelope.sender_node);
            } else if matches!(envelope.payload, PubSubPayload::Broadcast(_)) {
                continue;
            }

            match envelope.payload {
                PubSubPayload::Broadcast(BroadcastMessage::Heartbeat) => {
                    debug!("Heartbeat received from {}", envelope.sender_node);
                }
                PubSubPayload::Broadcast(broadcast) => match fanout_tx.try_send(broadcast) {
                    Ok(()) => {}
                    Err(TrySendError::Full(_)) => {
                        self.metrics
                            .pubsub_broadcast_dropped
                            .fetch_add(1, Ordering::Relaxed);
                    }
                    Err(TrySendError::Closed(_)) => return Ok(()),
                },
                PubSubPayload::Request(request) => {
                    let Some(adapter) = adapter.upgrade() else {
                        return Ok(());
                    };
                    let payload = adapter.handle_request(&request).await;
                    let work = ResponseWork {
                        target_node: request.sender_node,
                        response: Response {
                            request_id: request.request_id,
                            responder_node: self.node_id.clone(),
                            payload,
                        },
                    };
                    match resp_tx.try_send(work) {
                        Ok(()) => {}
                        Err(TrySendError::Full(_)) => warn!("Redis RPC response queue full"),
                        Err(TrySendError::Closed(_)) => return Ok(()),
                    }
                }
                PubSubPayload::Response(response) => {
                    if let Some(tx) = self.pending.get(&response.request_id)
                        && let Err(TrySendError::Full(_)) = tx.try_send(response)
                    {
                        warn!("Redis RPC reply queue full");
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_and_termination_require_every_peer_to_acknowledge() {
        let mut batch = RpcBatch {
            expected: 1,
            complete: true,
            responses: vec![],
        };
        assert!(!batch.acknowledged());
        batch.responses.push(ResponsePayload::Count { count: 0 });
        assert!(!batch.acknowledged());
        batch.responses[0] = ResponsePayload::Ack;
        assert!(batch.acknowledged());
        batch.complete = false;
        assert!(!batch.acknowledged());
    }

    #[test]
    fn borrowed_broadcast_matches_the_cluster_wire_format() {
        let message = r#"{"event":"greeting","data":"a \"quote\" and café"}"#;
        let envelope = PubSubEnvelope {
            sender_node: "node-1",
            payload: PubSubPayload::Broadcast(BroadcastMessage::ChannelMessage {
                app_id: "app",
                channel: "private-example",
                message,
                excepting_id: Some("1.2"),
            }),
        };
        let data = serde_json::to_vec(&envelope).unwrap();
        let decoded: PubSubEnvelope = serde_json::from_slice(&data).unwrap();
        assert_eq!(
            serde_json::to_value(decoded).unwrap(),
            serde_json::json!({
                "sender_node": "node-1",
                "payload": {
                    "kind": "Broadcast",
                    "type": "ChannelMessage",
                    "app_id": "app",
                    "channel": "private-example",
                    "message": message,
                    "excepting_id": "1.2"
                }
            })
        );
    }
}
