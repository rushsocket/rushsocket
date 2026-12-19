# Changelog

## 1.3.0 - 2026-12-19

- Publishing to a cache channel with `cache_ttl = 0` clears its previous event in memory and Redis. Redis cache failures are logged.
- Redis peer discovery and user termination now require an acknowledgement from every expected peer.
- A duplicate socket ID leaves the existing connection and quota intact. Redis keeps the occupancy token when a peer count is missing or invalid.
- Presence subscriptions return `pusher:subscription_error` with status `503` when Redis is unavailable and `403` when the channel is full.
- Broadcasts share a snapshot of channel members. The server reuses the connection’s subscription list for cleanup and counts local channels without copying their names.
- `rushsocket --version` prints the Cargo package version without starting the server.
- Configuration files are read once as TOML. The TLS listener and webhook client share one Rustls provider.
- Rate limit checks avoid an extra reference count update per request. Redis subscribes to all three channels in one command.

**Rust library migration.** Implementations of `Adapter::try_add_presence_member` now return `adapter::PresenceError` in the error case. The values in `Namespace::channels` are now `Arc` snapshots. Use `add_to_channel` and `remove_from_channel` to keep membership in sync.

## 1.2.3 - 2026-12-17

- Set `api_listen` to move the REST API and health checks to a private listener. Both listeners share the TLS configuration. Existing configurations keep one port.
- Failed REST authentication now returns a generic HTTP 401, including unknown app IDs and missing or incorrect body digests. Disabled apps return HTTP 403 only after successful authentication.
- Failed authentication is limited to 30 attempts per minute per TCP peer by default. Throttled requests receive HTTP 429 with `Retry-After`. The stats endpoint reports failures and throttled requests separately.
- REST CORS is now off by default. Set `api_cors_origins` for browser integrations that need cross-origin responses. WebSocket origin settings are unchanged.
- Blank app secrets are rejected. New Linux installations generate 32-byte secrets. Upgrades preserve existing credentials.

## 1.2.2 - 2026-12-12

- REST broadcasts encode the payload once across all target channels. WebSocket delivery and presence replies copy less data.
- Redis returns distinct presence counts without sending the full member roster to the server.
- The local adapter no longer retains empty rosters when a zero member limit rejects a presence subscription.
- WebSocket disconnects and unsubscribes now share cleanup logic. Single and batch REST events share validation and delivery logic.

## 1.2.1 - 2026-12-12

- Updated `serde_json` to 1.0.157 and replaced withdrawn versions of Serde and `pin-project-lite`.
- WebSocket rejections, user termination, shutdown, idle timeouts and oversized messages now send matching Pusher errors and WebSocket close codes.
- The backend event limit counts every event in a batch. Over-quota batches return HTTP 429 before delivery or cache writes. Empty batches return HTTP 400.
- Redis heartbeats restore missing occupancy tokens for active channels after a restart. Dropped adapters stop renewing presence leases.
- HTTP statistics include API reads, error responses and streamed body bytes.
- Failed startup releases the metrics listener. Dropping an in-memory cache releases its entries. Programmatic server setup validates configuration before constructing the router.

## 1.2.0 - 2026-11-28

**Redis upgrade:** Drain and stop all v1.1.0 or earlier nodes before starting v1.2.0. The presence key format and termination protocol have changed. Clients rebuild presence when they reconnect. Preserve Redis cache keys.

- Fixed the built-in TLS listener abort when both rustls crypto providers are linked. Updated the locked dependencies.
- Redis connections recover after a restart. Readiness waits for peer discovery and state restoration. Crashed nodes’ presence rosters expire and concurrent joins protect the occupancy claim.
- Cluster termination waits for peer acknowledgements. A node that loses its revocation subscription closes signed-in sockets. Incomplete termination or event publication returns HTTP 503.
- Bounded WebSocket reads, writes, webhook backlog and delivery concurrency. Queued webhooks can drain during shutdown. HTTP API routes share the configured concurrency limit.
- Protected generated credentials, removed sensitive URLs from logs, and fixed systemd startup notification and installer restarts on upgrade.

## 1.1.0 - 2026-08-23

### Performance
- Channel fan-out snapshots connection handles and drops the DashMap shard guard before `send_raw`.
- Redis adapter commands clone the multiplexed connection instead of holding a mutex across RTT; publish reconnect is a generation slot-swap.
- Redis subscriber loop is parse+dispatch only: incoming RPC responses stay on the reader, broadcasts go to a bounded worker, occupancy replies are unbounded.
- `GET /channels` and REST `info=subscription_count` use one `node_stats` MGET for the count pass, not one per channel.
- Webhook queue is bounded (4096); HTTP retries run off the batch loop. `/stats` reports `drops.pubsub_broadcast` and `drops.webhook_events`.

### Fixed
- Cross-node vacate RPC count replies serialize as `Count { count }` so peers can deserialize the integer (internally tagged `Count(usize)` was `{"type":"Count"}` with no value, so vacate saw `received=0`).
- REST `auth_timestamp` window is symmetric `|now-ts|` (future timestamps no longer replay forever).
- Invalid `metrics_host` (e.g. `localhost`) fails config load instead of inheriting the public WS bind.
- Webhook HTTP client does not follow redirects (HMAC headers stay on the configured URL).
- Webhook worker flushes on interval under load and at a batch cap of 10; `webhook_batch_ms` must be >= 1.
- `/batch_events` enforces `max_event_name_length` like `/events`.
- Redis connection admission: EVAL errors on unlimited apps admit with a warning; finite apps get `pusher:error` 4009 `"Connection unavailable"` (not 4004).
- Vacate RPC timeout/partial/`Err` no longer treats missing peers as zero subscribers (no false `channel_vacated`).
- Occupancy keys use `SET NX EX 15` and are refreshed by every local occupant from the stats heartbeat.
- Presence `channel_occupied` uses the same global SETNX path as public/private.
- Rate-limit values above `u32::MAX` clamp instead of aborting the process.
- Repeat `pusher:signin` with a different user id removes the previous user→socket mapping.
- `install.sh` refuses Darwin (and non-Linux) before architecture detection; Intel macOS no longer downloads a Linux binary.
- GET `/channels/{name}` honors `info` (default occupied-only).
- REST HMAC still signs decoded query values; percent-encoded `@`/`,` on the wire verify.
- Handle `pusher:pong` without emitting `pusher:error` 4009.
- Recognize Pusher v7 cache prefixes (`private-cache-`, `presence-cache-`, `private-encrypted-cache-`). Legacy `cache-private-*` names still work as **separate** channel names.
- Per-channel subscribe failures now emit `pusher:subscription_error` instead of a connection-level 4009.
- Connection quota rejection uses close/error code **4004** (do not reconnect immediately) instead of 4100.
- Re-subscribe on an already-joined channel re-sends `subscription_succeeded`.
- Client events are rejected on public and encrypted channels; unknown `client_event_mode` is fail-closed.
- REST HMAC requires `auth_timestamp` (default 600s window), `auth_version=1.0`, matching `auth_key`, `body_md5` on nonempty POST, `app.enabled`, and constant-time compare.
- Empty `channels: []` and invalid channel names return HTTP 400 on trigger.
- Graceful shutdown wakes connections via `watch` and sends `pusher:error` 4200; READY waits for Redis discovery (`from_millis(max(2*request_timeout, request_timeout+2000))`); WS handshake is 503 when not ready or closing.
- Redis presence add/remove is one Lua eval each (live TOCTOU only). Cluster connection quota is a per-app HASH SET-absolute with a per-app mutex; `GET /connections` reads the same HASH; crashed-node fields are reaped when `node_stats` expires.
- `RedisCache` applies `redis.prefix` inside the driver (`{prefix}:cache:{app}:{channel}`). **Breaking:** unprefixed keys miss until TTL.
- Config load fails on unknown keys (e.g. `ssl.enable` typo), unknown `adapter` / `client_event_mode`, duplicate app id/key, `ssl.enabled` without paths, and empty `[[apps]]`.
- Default bind is `127.0.0.1`; metrics bind separately (`metrics_host`). `install.sh` generates key/secret. Supported platforms: Linux and macOS only (Windows is not supported).

### Removed
- Unused ping/pong constructors, dead metrics aggregation RPC, `GetChannelSockets` self-RPC, unused cache `forget`, unused occupancy/metrics helpers, unused crates (`axum-extra`, `hyper`, `url`, `tokio-stream`, `async-stream`).

Redis integration tests that need a server skip unless `REDIS_URL` is set (CI: `REDIS_URL=redis://127.0.0.1:6379 cargo test`).
