# ⚡ rushsocket

**Stop paying for Pusher. One Rust binary, full Pusher Protocol v7, every client SDK just works. Deploy in seconds, scale with Redis, own your real-time infrastructure.**

[![Website](https://img.shields.io/badge/website-rushsocket.xyz-00ff41)](https://rushsocket.xyz)
[![License: MIT/Apache-2.0](https://img.shields.io/badge/license-MIT%2FApache--2.0-blue)](LICENSE-MIT)
[![Rust](https://img.shields.io/badge/built%20with-Rust-orange)](https://www.rust-lang.org/)
[![Pusher Protocol](https://img.shields.io/badge/Pusher%20Protocol-v7-brightgreen)](https://pusher.com/docs/channels/library_auth_reference/pusher-websockets-protocol/)
[![WebSocket](https://img.shields.io/badge/WebSocket-RFC%206455-blue)](https://datatracker.ietf.org/doc/html/rfc6455)

---

## 📑 Table of Contents

- [Why rushsocket?](#-why-rushsocket)
- [Features](#-features)
- [Installation](#-installation)
- [Configuration](#%EF%B8%8F-configuration)
- [CLI Usage](#-cli-usage)
- [HTTP REST API](#-http-rest-api)
- [Webhooks](#-webhooks)
- [Health & Readiness](#-health--readiness)
- [Stats](#-stats)
- [Horizontal Scaling with Redis](#-horizontal-scaling-with-redis)
- [TLS / SSL](#-tls--ssl)
- [Cloudflare (WSS Proxy)](#-cloudflare-wss-proxy)
- [Channel Types](#-channel-types)
- [Architecture](#-architecture)
- [Project Structure](#-project-structure)
- [License](#-license)

---

## 🤔 Why rushsocket?

Built in Rust. No garbage collector, no runtime, no bloat. One binary that handles thousands of concurrent WebSocket connections while barely touching your RAM. Your Pusher SDK already works with it — just change the host and you're done.

| Feature | **rushsocket** | Pusher (cloud) |
|---|---|---|
| Language | Rust 🦀 | Proprietary |
| Single binary | ✅ | N/A |
| Pusher Protocol v7 | ✅ | ✅ |
| Webhooks | ✅ | ✅ |
| Redis scaling | ✅ | N/A |
| Encrypted channels | ✅ | ✅ |
| Cache channels | ✅ | ✅ |
| TLS/SSL built-in | ✅ | ✅ |
| Self-hosted | ✅ | ❌ |
| Cost | 🆓 Free | 💰 Paid |

---

## 🚀 Features

- 🦀 **Written in Rust** — single binary deployment, uses jemalloc on Linux for optimal memory performance
- 📡 **Pusher Protocol v7** — fully compatible with every Pusher client SDK (JavaScript, PHP, Python, Ruby, Go, etc.)
- 🔄 **Drop-in replacement** — swap out Pusher with zero client-side changes
- 📢 **All channel types** — public, private, presence, encrypted-private, and cache channels
- 🌐 **HTTP REST API** — trigger events, batch events, query channels, manage connections, with body MD5 integrity verification
- 🪝 **Webhooks** — Pusher-compatible webhook delivery with HMAC-SHA256 signing, batching, and retries
- 🛡️ **Rate limiting** — per-app limits on connections, events/sec, and read requests/sec
- 📈 **Horizontal scaling** — Redis adapter with pub/sub broadcasting, global presence with expiring per-node rosters, and stats heartbeats
- 🔒 **TLS/SSL** — built-in via rustls, no external proxy required
- 🐧 **Systemd support** — Type=notify integration with sd-notify for reliable service management
- 📊 **Rich stats endpoint** — server, process, system, and per-app metrics
- 💚 **Health & readiness endpoints** — `/health` for liveness, `/ready` for traffic readiness (adapter-aware), `/accept-traffic` for graceful shutdown
- 🛑 **Graceful shutdown** — configurable drain and grace periods to close connections cleanly
- 🧠 **Memory protection** — configurable memory threshold to reject new connections before OOM
- 💾 **Cache channels** — configurable TTL for replaying the last event to new subscribers
- 👤 **User authentication** — `pusher:signin` support with server-side user tracking and terminate API
- 🐢 **Slow consumer protection** — connections that can't keep up are automatically disconnected
- ⚛️ **Atomic admission control** — race-free connection and presence member limits using lock-free CAS operations
- 🔐 **Lock safety** — uses `parking_lot::Mutex` (non-poisoning) for per-connection state

---

## 📦 Installation

### ⚡ Quick Install (Recommended)

One command — downloads the latest pre-built binary, installs it, sets up config, and enables the systemd service:

```bash
curl -sSfL https://raw.githubusercontent.com/rushsocket/rushsocket/main/install.sh | sudo bash
```

To install a specific version:

```bash
curl -sSfL https://raw.githubusercontent.com/rushsocket/rushsocket/main/install.sh | sudo bash -s -- v1.2.3
```

Supported platforms: **Linux** and **macOS** only. Windows is not supported.

Pre-built binaries are available for **x86_64** and **aarch64** Linux. No Rust toolchain required. `install.sh` refuses Darwin (and non-Linux) and prints a cargo-from-source recipe. On macOS, build from source (`cargo build --release` or `cargo run`).

### 🔨 Build from Source

For unsupported architectures or custom builds:

```bash
git clone https://github.com/rushsocket/rushsocket.git
cd rushsocket
cargo build --release
sudo cp target/release/rushsocket /usr/local/bin/
```

### 🐧 Systemd (Linux)

The install script automatically sets up systemd with `Type=notify` for reliable readiness signaling. To manage the service:

```bash
systemctl status rushsocket     # Check status
systemctl restart rushsocket    # Restart
journalctl -u rushsocket -f     # View logs
```

To uninstall (stops service, removes binary and service file):

```bash
curl -sSfL https://raw.githubusercontent.com/rushsocket/rushsocket/main/uninstall.sh | sudo bash
```

To also remove the config directory (`/etc/rushsocket`):

```bash
curl -sSfL https://raw.githubusercontent.com/rushsocket/rushsocket/main/uninstall.sh | sudo bash -s -- --purge
```

The install script will:
- 📥 Download the correct binary for your architecture (or build from source)
- 📁 Install it to `/usr/local/bin/rushsocket`
- 📝 Create a default config at `/etc/rushsocket/config.toml` (preserves existing)
- ⚙️ Register and enable the systemd service

---

## ⚙️ Configuration

Running `rushsocket` without flags binds loopback (`127.0.0.1`) and injects a built-in default app (key `rushsocket-key`). The process log does not print the secret. `--config` with an empty `apps` list exits nonzero. Use `--config` to load a custom config file.

### 📋 Full Configuration Reference

```toml
# =============================================================================
# rushsocket configuration
# =============================================================================
#
# Use -1 for unlimited on rate limits and connection caps.
# Load with: rushsocket --config /path/to/config.toml

# --- Server ---
host = "127.0.0.1"                  # IP literal only (not a hostname). Use 0.0.0.0 to listen publicly.
port = 6001
metrics_host = "127.0.0.1"          # IP literal only. Hostnames like "localhost" fail load (do not inherit host).
auth_timestamp_grace_secs = 600     # Max |now - auth_timestamp| for REST HMAC
metrics_enabled = true
metrics_port = 9100
mode = "full"
debug = false

# --- HTTP hardening ---
# api_listen = "127.0.0.1:6002"      # Optional private REST and health listener
api_cors_origins = []                # Exact browser origins for REST
max_http_auth_failures_per_minute = 30
max_http_event_body_kb = 64          # Body limit for POST /events (KB)
max_http_batch_body_kb = 1280        # Body limit for POST /batch_events (KB)
max_concurrent_http_requests = 256   # Max concurrent API requests (0 = unlimited)

# --- Connection lifecycle ---
activity_timeout = 120
server_ping_interval = 60
server_pong_timeout = 15
shutdown_drain_period = 10           # Seconds to drain WS connections after SIGTERM
shutdown_grace_period = 6            # Hard timeout for in-flight HTTP after drain

# --- Memory ---
memory_threshold_percent = 90.0

# --- Cache ---
cache_ttl = 3600

# --- Adapter (horizontal scaling) ---
adapter = "local"    # "local" or "redis"

[redis]
url = "redis://127.0.0.1:6379"
prefix = "rushsocket"
request_timeout = 5000

# --- TLS / SSL ---
[ssl]
enabled = false
cert_path = "/path/to/cert.pem"
key_path = "/path/to/key.pem"

# --- Apps ---
[[apps]]
id = "my-app-id"
key = "my-app-key"
secret = "my-app-secret"
enabled = true
client_event_mode = "all"           # "all", "members", or "none"
enable_user_authentication = true
enable_cache_channels = true
allowed_origins = [                  # empty = allow all
    "https://example.com",
    "https://app.example.com",
    "http://localhost:3000",
]

# Webhooks
webhook_url = "https://example.com/webhooks"
webhook_batch_ms = 1000              # Batching interval (ms), must be >= 1
enable_subscription_count_webhook = false

# Rate limits (per second, -1 = unlimited)
max_connections = -1
max_backend_events_per_sec = -1
max_client_events_per_sec = -1
max_read_req_per_sec = -1

# Size limits
max_presence_members_per_channel = 200
max_presence_member_size_in_kb = 2
max_channel_name_length = 256
max_event_channels_at_once = 200
max_event_name_length = 256
max_event_payload_in_kb = 32
max_event_batch_size = 20
max_message_size_in_kb = 40
```

### 📖 Configuration Option Reference

#### 🖥️ Server Options

| Option | Default | Description |
|---|---|---|
| `host` | `"127.0.0.1"` | Bind address (IP literal only, not a hostname). Use `0.0.0.0` to listen on all interfaces. |
| `port` | `6001` | Main listener for WebSockets and, by default, HTTP API and health checks |
| `api_listen` | unset | Optional private IP and port for REST and health checks. See [Private HTTP API](#private-http-api). |
| `api_cors_origins` | `[]` | Exact allowed HTTP(S) origins for REST responses. Empty disables cross-origin sharing. |
| `max_http_auth_failures_per_minute` | `30` | Failed REST authentications per TCP peer per node. Zero disables this limit. |
| `metrics_host` | `"127.0.0.1"` | Stats/health bind (IP literal only, independent of WS `host`). `"localhost"` fails load. |
| `metrics_enabled` | `true` | Enable the stats/health server |
| `metrics_port` | `9100` | Stats server port |
| `mode` | `"full"` | Server mode |
| `debug` | `false` | Enable verbose debug logging |
| `max_http_event_body_kb` | `64` | Max POST body size for `/events` (KB) |
| `max_http_batch_body_kb` | `1280` | Max POST body size for `/batch_events` (KB) |
| `max_concurrent_http_requests` | `256` | Max concurrent API requests; 0 = unlimited. Health routes are never limited. |

#### ⏱️ Connection Lifecycle

| Option | Default | Description |
|---|---|---|
| `activity_timeout` | `120` | Keepalive timeout advertised to clients in `pusher:connection_established` (not a server idle close) |
| `server_ping_interval` | `60` | How often the server sends pings (seconds) |
| `server_pong_timeout` | `15` | Seconds to wait for a pong before closing |
| `shutdown_drain_period` | `10` | Seconds to wait for WS connections to drain after SIGTERM |
| `shutdown_grace_period` | `6` | Hard timeout for in-flight HTTP requests after drain period |
| `auth_timestamp_grace_secs` | `600` | Max `|now - auth_timestamp|` in seconds for REST HMAC |

#### 🧠 Memory & Cache

| Option | Default | Description |
|---|---|---|
| `memory_threshold_percent` | `90.0` | Reject new connections above this memory usage %. Sampled every 2s from `/proc` on Linux. macOS: admission is a no-op (no `/proc`). Windows is not supported. |
| `cache_ttl` | `3600` | Cache channel TTL in seconds |

#### 🔧 Per-App Options

| Option | Default | Description |
|---|---|---|
| `id` | — | Unique app identifier |
| `key` | — | Public app key (used by clients) |
| `secret` | — | Private app secret (used for HMAC signing) |
| `enabled` | `true` | Enable or disable the app |
| `client_event_mode` | `"all"` | Allow client events: `"all"` (any subscribed client), `"members"` (only presence channel members), or `"none"` (disabled) |
| `enable_user_authentication` | `true` | Enable `pusher:signin` |
| `enable_cache_channels` | `true` | Enable cache channel replay for new subscribers |
| `allowed_origins` | `[]` | WebSocket handshake origin allowlist. Empty allows all. |
| `webhook_url` | — | URL to receive webhook POST requests |
| `webhook_batch_ms` | `1000` | Webhook batching interval in milliseconds (must be ≥ 1). Also flushes at 10 events. |
| `enable_subscription_count_webhook` | `false` | Enable `subscription_count` webhook events |
| `max_connections` | `-1` | Max concurrent connections (-1 = unlimited). Local adapter: this node. Redis adapter: cluster-wide HASH. |
| `max_backend_events_per_sec` | `-1` | Per-app event rate limit on each node. Each event in a batch counts separately. |
| `max_client_events_per_sec` | `-1` | Client-to-server event rate limit |
| `max_read_req_per_sec` | `-1` | HTTP GET request rate limit |
| `max_presence_members_per_channel` | `200` | Maximum unique users in a presence channel |
| `max_presence_member_size_in_kb` | `2` | Max size of a single presence member's channel_data JSON |
| `max_channel_name_length` | `256` | Per-app channel name limit. The protocol validator also enforces a 200-character ceiling. |
| `max_event_channels_at_once` | `200` | Max channels per trigger request |
| `max_event_name_length` | `256` | Maximum event name length |
| `max_event_payload_in_kb` | `32` | Max event data payload size |
| `max_event_batch_size` | `20` | Max events per batch trigger request |
| `max_message_size_in_kb` | `40` | Max WebSocket message frame size |

---

## 💻 CLI Usage

```
rushsocket [OPTIONS]

Options:
  -c, --config <PATH>  Path to config file
  -h, --help           Print help
```

**Examples:**

```bash
# Use default config lookup
rushsocket

# Use a specific config file
rushsocket --config /etc/rushsocket/config.toml
```

---

## 🌐 HTTP REST API

The Pusher-compatible REST API requires HMAC-SHA256 signatures on all `/apps/` routes. By default it shares the WebSocket port. Use [a private listener](#private-http-api) to restrict access to backend services.

| Method | Endpoint | Description |
|---|---|---|
| `POST` | `/apps/{app_id}/events` | 📤 Trigger a single event |
| `POST` | `/apps/{app_id}/batch_events` | 📦 Trigger multiple events in one request |
| `GET` | `/apps/{app_id}/channels` | 📋 List all active channels |
| `GET` | `/apps/{app_id}/channels/{channel}` | 🔍 Channel occupancy; counts only with `?info=` |
| `GET` | `/apps/{app_id}/channels/{channel}/users` | 👥 List presence channel members |
| `GET` | `/apps/{app_id}/connections` | 🔗 Get total connection count |
| `POST` | `/apps/{app_id}/users/{user_id}/terminate_connections` | ⛔ Disconnect a user by ID |

`GET /apps/{app_id}/channels/{channel}` returns `{"occupied": true|false}` unless you request attributes: `?info=subscription_count` and, for presence channels, `?info=user_count` (same opt-in as the list endpoint).

`POST /apps/{app_id}/batch_events` requires at least one event. The server checks the entire batch against the app's remaining quota before caching or publishing any event. If the quota is insufficient, the server returns HTTP 429 and the batch consumes no quota. Split batches larger than a full second's allowance into smaller requests.

### Private HTTP API

For a public WebSocket deployment, keep the signed REST API on a private interface. With a reverse proxy and backend on the same machine, add these root settings above any TOML tables. Keep your existing app settings.

```toml
host = "127.0.0.1"
port = 6001
api_listen = "127.0.0.1:6002"
metrics_host = "127.0.0.1"
api_cors_origins = []
max_http_auth_failures_per_minute = 30
```

- Forward WebSocket upgrades for `/app/{key}` to port 6001. In this mode the main port serves only WebSockets.
- Point the backend publisher and REST SDK at port 6002. Move probes for `/`, `/ready` and `/accept-traffic` there too. Keep the separate metrics port private.
- For a remote backend, bind the API to an RFC 1918 IPv4 address or IPv6 unique local address. Restrict access to the trusted services in your firewall. Both listeners use the same `[ssl]` settings. For TLS, connect with a hostname covered by the certificate.
- Startup fails if either configured port cannot bind. Omitting `api_listen` restores the shared listener. When using the library in split mode, serve `http::create_router(state)` separately from the router returned by `server::build_app`.
- Keep app secrets in server configuration. Replace sample credentials before deployment. The browser needs only the public app key. Use private channels and server-side subscription authorization for restricted data.

### Authentication failures and browser origins

Unauthenticated requests to API handlers receive the same HTTP 401 response for unknown apps, incorrect signatures, invalid timestamps and body digest failures. A correctly authenticated request for a disabled app receives HTTP 403. Signed requests still undergo normal payload validation.

The failure budget starts full and refills continuously. At the default of 30 failures per minute, one attempt becomes available every two seconds. Once exhausted, requests from that peer receive HTTP 429 with `Retry-After` before authentication, including legitimate requests until capacity returns. Successful requests consume no failure budget. WebSockets and health checks are independent.

The limiter uses the TCP peer IP and ignores forwarding headers. Clients behind one proxy share a budget. Apply per-client limits at the proxy and keep backend traffic on the private listener. Embedded servers should use `into_make_service_with_connect_info::<SocketAddr>()`. Requests without peer information share a fallback budget. Each router tracks up to 16,384 peer addresses, then uses the fallback for additional peers until space is available.

REST CORS is off by default. To permit a specific browser origin, set `api_cors_origins = ["https://console.example.org"]` at the root of the file. Use exact origins with no path, trailing slash or wildcard. This setting controls browser access to responses. It does not grant API permissions. WebSocket origin checks use the separate per-app `allowed_origins` setting.

### 🔑 Authentication

All requests must include query parameters: `auth_key`, `auth_timestamp`, `auth_version`, `auth_signature`, and `body_md5` (for POST requests with a body). The signature is computed as:

```
HMAC-SHA256(secret, "METHOD\n/apps/{app_id}/endpoint\n{sorted_decoded_query_params}")
```

`sorted_decoded_query_params` is `k=v` joined with `&` over percent-**decoded** values (Pusher PHP/Python SDKs). A wire query of `filter_by_prefix=%40foo` is signed as `filter_by_prefix=@foo`. POST requests with a nonempty body require `body_md5`; GET and empty-body POST do not. `auth_timestamp` must be unix seconds with `|now - ts| <= auth_timestamp_grace_secs` (default 600) — both past and future skew. `auth_version` must be `1.0`. Disabled apps return `403`; unknown apps `404`; bad signatures `401`.

### 📤 Trigger an Event

```bash
curl -X POST "http://localhost:6001/apps/my-app-id/events?auth_key=...&auth_signature=..." \
  -H "Content-Type: application/json" \
  -d '{
    "name": "my-event",
    "channel": "my-channel",
    "data": "{\"message\": \"Hello, world!\"}"
  }'
```

Any existing Pusher server SDK works out of the box — just point it at your rushsocket host.

---

## 🪝 Webhooks

rushsocket sends Pusher-compatible webhook notifications to your server when events occur. Configure a `webhook_url` per app to receive them.

### 📬 Delivery

- 📦 Events are batched by `webhook_batch_ms` (default 1000ms, must be ≥ 1) and flushed when the batch hits 10 events
- 🔏 Each request is signed with HMAC-SHA256 using the app's secret
- 🔁 Failed deliveries are retried up to 3 attempts total with backoff (2s, then 4s). Redirects are not followed.
- ⚡ Webhook delivery is non-blocking — it never slows down the WebSocket hot path

### 📋 Headers

| Header | Description |
|---|---|
| `Content-Type` | `application/json` |
| `X-Pusher-Key` | The app key |
| `X-Pusher-Signature` | HMAC-SHA256 hex digest of the request body, signed with the app secret |

### 📄 Payload Format

```json
{
  "time_ms": 1700000000000,
  "events": [
    { "name": "channel_occupied", "channel": "my-channel" }
  ]
}
```

### 📡 Event Types

#### 🏠 Channel Existence Events

| Event | Trigger | Payload |
|---|---|---|
| `channel_occupied` | First subscriber joins a channel | `{"name": "channel_occupied", "channel": "my-channel"}` |
| `channel_vacated` | Last subscriber leaves a channel | `{"name": "channel_vacated", "channel": "my-channel"}` |

In Redis cluster mode, these are deduplicated globally (a 15-second occupancy claim, refreshed from the 5s stats heartbeat). `channel_vacated` fires only when every known peer answers with zero subscribers — timeout or missing replies do **not** fire vacated. See [Distributed Occupancy](#-horizontal-scaling-with-redis).

#### 💾 Cache Channel Events

| Event | Trigger | Payload |
|---|---|---|
| `cache_miss` | Client subscribes to a cache channel with no cached message | `{"name": "cache_miss", "channel": "cache-my-channel"}` |

#### 👥 Presence Events

| Event | Trigger | Payload |
|---|---|---|
| `member_added` | New user subscribes to a presence channel | `{"name": "member_added", "channel": "presence-room", "user_id": "user-42"}` |
| `member_removed` | User unsubscribes from a presence channel (all sockets disconnected) | `{"name": "member_removed", "channel": "presence-room", "user_id": "user-42"}` |

In Redis mode each node refreshes its presence rosters every five seconds. A crashed node’s memberships expire within 20 seconds of its last refresh. A user is considered "removed" only when they have no sockets on any node.

#### 💬 Client Events

| Event | Trigger | Payload |
|---|---|---|
| `client_event` | Client sends a `client-*` event on a private or presence channel | `{"name": "client_event", "channel": "private-chat", "event": "client-typing", "data": "...", "socket_id": "1.1", "user_id": "user-42"}` |

The `user_id` field is only present for presence channels. The `socket_id` identifies the sending connection.

#### 🔢 Subscription Count Events

| Event | Trigger | Payload |
|---|---|---|
| `subscription_count` | Subscriber count changes on a non-presence channel | `{"name": "subscription_count", "channel": "my-channel", "subscription_count": 5}` |

Subscription count webhooks are **disabled by default**. Enable per-app with:

```toml
enable_subscription_count_webhook = true
```

Per the Pusher specification, this event is not sent for presence channels.

### ✅ Signature Verification

To verify webhooks on your server:

```python
import hmac, hashlib

def verify_webhook(secret, signature, body):
    expected = hmac.new(secret.encode(), body.encode(), hashlib.sha256).hexdigest()
    return hmac.compare_digest(expected, signature)
```

```php
$expected = hash_hmac('sha256', $body, $secret);
$valid = hash_equals($expected, $signature);
```

---

## 💚 Health & Readiness

Health and readiness endpoints follow the REST API to `api_listen` when configured. Otherwise they use the main port.

### `GET /`

🟢 Liveness check. Always returns `200 OK`.

### `GET /ready`

🔍 Readiness check for load balancers and orchestration (e.g., Kubernetes readiness probes).

- **Local adapter:** Always returns `200 OK` immediately.
- **Redis adapter:** Returns `503 Not ready` until Redis subscriptions are established and peer discovery is complete. Returns `503` again if the node is shutting down or if the Redis connection drops (readiness drops on disconnect and recovers after resubscribe + re-discovery).

### `GET /accept-traffic`

🚦 Returns `200 OK` unless the server is in graceful shutdown, in which case it returns `503`. Useful for draining traffic before termination.

---

## 📊 Stats

The stats server runs on a separate port (`9100` by default, configurable via `metrics_port`). Only available when `metrics_enabled = true`.

### `GET /health`

Returns `{"status": "ok"}`.

### `GET /stats`

Returns rich JSON metrics including:

- 🖥️ **Server info** — version, uptime, adapter mode
- 🔗 **Connections** — current, total, total disconnections
- 📢 **Channels** — active channels per app
- 💬 **Messages** — WebSocket messages sent/received, HTTP calls
- 🌐 **Network** — bytes in/out (WebSocket and HTTP, broken down and totaled)
- ⚙️ **Process** — PID, RSS memory, virtual memory, peak memory, CPU user/system/total ms, thread count, open FDs, context switches
- 🖥️ **System** — CPU cores, load average (1m/5m/15m), total/available memory, system uptime
- 📱 **Per-app breakdown** — all metrics segmented by app ID

Stats are computed every 2 seconds in a background task. Process and system metrics are read via `spawn_blocking` to avoid blocking the async runtime.

`http_auth.failures` counts HTTP 401 responses. `http_auth.throttled` counts requests blocked by the authentication failure limiter. Both counters are cumulative per process. The server logs a warning when a peer exhausts its budget. Debug logging records failure categories without credentials or signed URLs.

`messages.http_calls` counts requests to the REST API, including errors. The HTTP byte counters measure request and response body data as the server reads and writes it. They exclude headers, health checks and WebSocket upgrades.

---

## 🔴 Horizontal Scaling with Redis

For multi-node deployments, rushsocket uses Redis for cross-node coordination: pub/sub for event broadcasting, leased per-node presence rosters, and key-value pairs for stats aggregation.

**1️⃣ Set up Redis** (version 6+ recommended).

**2️⃣ Update your config:**

```toml
adapter = "redis"

[redis]
url = "redis://your-redis-host:6379"
prefix = "rushsocket"
request_timeout = 5000
```

**3️⃣ Restart all rushsocket nodes.** Events triggered on any node are automatically broadcast to all connected clients across the cluster. The cache driver automatically uses Redis when the adapter is set to `"redis"`.

### 🗃️ Redis Data Model

rushsocket stores the following keys in Redis (all prefixed with the configured `prefix`):

| Key Pattern | Type | Purpose | TTL |
|---|---|---|---|
| `{prefix}:occupied:{app}:{channel}` | String | 🏠 Channel occupancy token | 15s (refreshed every 5s by every node with local subscribers) |
| `{prefix}:presence_nodes:{app}:{channel}` | Set | Keys of nodes with members on this channel | 20s, refreshed by active nodes |
| `{prefix}:presence_nodes:{app}:{channel}:{node_id}` | String | This node’s current presence members | 20s |
| `{prefix}:connections:{app}` | Hash | 🔗 Cluster connection quota: `node_id` -> local count (SET-absolute; reaped when `node_stats` expires) | None |
| `{prefix}:node_stats:{node_id}` | String | 📊 Node stats JSON (connections, channels) | 15s |
| `{prefix}:cache:{app}:{channel}` | String | 💾 Last cache-channel event (via RedisCache; prefix applied inside the driver) | `cache_ttl` |
| `{prefix}#broadcast` | Pub/Sub | 📡 Channel messages, heartbeats | — |
| `{prefix}#request` | Pub/Sub | 📨 Cross-node RPC requests | — |
| `{prefix}#response:{node_id}` | Pub/Sub | 📩 Cross-node RPC responses | — |

### 🔧 Cluster Features

**Upgrading a Redis deployment from v1.1.0 or earlier.** Drain and stop all old RushSocket nodes before starting this build. The presence key format and the termination RPC changed. Clients rebuild presence on reconnect. Any legacy presence and psock hashes left by earlier crashes are ignored. Preserve the Redis cache keys.

**Event publishing.** A Redis publish failure returns HTTP 503. Local recipients or earlier items in a batch may already have received the event. Use an application event ID for deduplication when retrying.

**Global presence.** Redis merges live node rosters and checks the channel member limit atomically. Multiple sockets belonging to one user occupy one member slot. A Redis restart triggers restoration from connected clients on each node. Lease expiry cleans up crash state without generating a member-removed webhook.

**User termination.** The HTTP endpoint returns 503 when the cluster cannot confirm the request. A successful request means the live target nodes have marked the user’s existing connections for closure. Callers can retry an incomplete request. A node that loses its revocation subscription closes its signed-in connections. Those clients must reconnect and sign in again.

**📊 Node Stats Heartbeats:** Every 5 seconds, each node writes its local stats (per-app connection counts and channel socket counts) to a Redis key with a 15-second TTL. Stats queries (`get_connection_count`, `get_channels`, `get_channel_socket_count`) read fresh local data plus cached remote data via `MGET` — no cross-node broadcasting needed. If a node crashes, its stats expire in 15 seconds.

**🏠 Distributed occupancy** uses a 15-second token to deduplicate `channel_occupied` and `channel_vacated` webhooks across the cluster. The first local subscriber on each node changes the token. A vacate can clear only the token it checked. Every five seconds, nodes with subscribers renew the token. If Redis loses the token, a heartbeat restores it without sending another `channel_occupied` webhook.

The last node to see all subscribers leave checks the count with every peer. A timeout or missing reply suppresses `channel_vacated`. In that case the key may expire after 15 seconds and the next join can emit `channel_occupied` without a matching `channel_vacated`.

### ⚙️ Redis Adapter Behavior

- 🔍 **Peer discovery:** On startup (and after each reconnect), each node publishes an announce heartbeat and sends a discovery request to all peers. Peers respond, populating the node's peer registry. The `/ready` endpoint returns `503` until this completes.
- 💓 **Heartbeats:** Each node publishes a heartbeat every 30 seconds to keep connections alive and maintain the peer registry. Peers not seen for 60 seconds are pruned.
- 🔄 **Reconnect handling:** If the Redis subscriber connection drops, the node marks itself not-ready, reconnects, resubscribes, and re-discovers peers before accepting traffic again. Readiness returns after peer discovery and a successful command heartbeat restore the node’s state.
- 🔀 **Connection splitting:** Broadcast traffic (channel messages, heartbeats) and control traffic (cross-node requests/responses) use separate Redis connections to prevent head-of-line blocking.
- 📏 **Cluster connection quota:** With the Redis adapter, `max_connections` is enforced cluster-wide via a per-app HASH (`HSET` this node's local count, sum `HVALS`). Fields for crashed nodes are reaped when their `node_stats` key expires. If Redis EVAL fails: unlimited apps (`max_connections = -1`) still admit; finite apps get `pusher:error` **4009** `"Connection unavailable"` (not 4004). Presence limits count unique users across unexpired node rosters. Local adapter quotas stay per-process.
- ⏰ **Subscriber timeout:** If no message is received on the subscriber for 45 seconds (including heartbeats), the connection is assumed dead and a reconnect is forced.

---

## 🔒 TLS / SSL

rushsocket has built-in TLS support via **rustls** — no external reverse proxy needed.

**1️⃣ Obtain certificates** (e.g., via Let's Encrypt / certbot).

**2️⃣ Update your config:**

```toml
[ssl]
enabled = true
cert_path = "/etc/letsencrypt/live/yourdomain.com/fullchain.pem"
key_path  = "/etc/letsencrypt/live/yourdomain.com/privkey.pem"
```

**3️⃣ Update your client to use `wss://` and `forceTLS: true`.**

For certificate renewal, restart rushsocket after renewing to reload the new certificates.

---

## ☁️ Cloudflare (WSS Proxy)

Use a TLS reverse proxy for the public WebSocket endpoint and keep the [HTTP API private](#private-http-api).

1. Enable the Cloudflare proxy for your WebSocket hostname. Set [Full (strict)](https://developers.cloudflare.com/ssl/origin-configuration/ssl-modes/full-strict/) and configure a valid certificate for the origin hostname on the reverse proxy.
2. Forward only `/app/{key}` WebSocket upgrades to the main listener on loopback. Keep `/apps/*`, the health routes and metrics off the public hostname. Restrict direct access to the origin.
3. Configure the browser to use WSS.

```js
const pusher = new Pusher('your-app-key', {
    wsHost: 'ws.yourdomain.com',
    wsPort: 443,
    wssPort: 443,
    forceTLS: true,
    enabledTransports: ['ws', 'wss'],
    disableStats: true,
});
```

Set `server_ping_interval` below any idle timeouts on the proxy path.

---

## 📢 Channel Types

rushsocket supports all Pusher channel types out of the box:

| Channel Prefix | Type | Description |
|---|---|---|
| *(none)* | 📢 **Public** | Anyone can subscribe, no authentication required |
| `private-` | 🔒 **Private** | Requires server-side authentication before subscribing |
| `presence-` | 👥 **Presence** | Private + tracks who is subscribed with user info |
| `private-encrypted-` | 🔐 **Encrypted Private** | End-to-end encrypted payload, server cannot read messages |
| `cache-` | 💾 **Cache (public)** | Replays the last event to new subscribers |
| `private-cache-` | 💾 **Cache + private** | Pusher v7 form. Legacy `cache-private-` is also accepted as a **different** channel name |
| `presence-cache-` | 💾 **Cache + presence** | Pusher v7 form. Legacy `cache-presence-` is also accepted as a **different** channel name |
| `private-encrypted-cache-` | 💾 **Cache + encrypted** | Pusher v7 form. Legacy `cache-private-encrypted-` is also accepted as a **different** channel name |

HTTP `filter_by_prefix=presence-` matches Pusher `presence-cache-*` names. Legacy `cache-presence-*` does not match that prefix (the names are not aliases).

---

## 🏗️ Architecture

### 🔄 Connection Lifecycle

1. 🔌 Client connects via WebSocket at `/app/{key}`
2. ✅ Server validates the app key, checks connection limits (atomic CAS) and memory threshold (cached, non-blocking)
3. 📨 On success, sends `pusher:connection_established` with a unique `socket_id`
4. 🏓 Server sends periodic pings; client must respond with pongs within the configured timeout
5. 🐢 Slow consumers (clients whose outbound buffer is full) are automatically force-closed

### 🔌 Adapter Model

rushsocket uses an adapter pattern to abstract single-node vs. multi-node operation:

- **Local adapter:** All state is in-memory using lock-free `DashMap` structures. Suitable for single-node deployments.
- **Redis adapter:** Wraps the local adapter and adds Redis for cross-node coordination. Channel messages are broadcast via pub/sub. Presence state is stored in expiring per-node rosters. Stats are exchanged via periodic heartbeat keys with TTL. A request/response protocol is used for real-time vacate completeness checks.

### 🧠 Key Design Decisions

- ⚛️ **Atomic admission control:** Connection limits use `AtomicUsize` with CAS loops — no TOCTOU races between checking the limit and inserting the socket.
- ⚛️ **Atomic presence limits:** Presence member limits are checked and enforced while holding the DashMap entry guard, preventing over-admission races.
- 📋 **Zero-copy fan-out:** Channel messages are serialized once into `bytes::Bytes` (reference-counted), then shared across all recipients without per-socket copies.
- 🧠 **Non-blocking memory checks:** Memory usage is sampled every 2 seconds by a background task and cached in an `AtomicU64`. The WebSocket handshake reads a single atomic — no `/proc` I/O on the hot path.
- ⚡ **Non-blocking webhooks:** Each app queues up to 4,096 webhook events and runs up to four concurrent deliveries. A full queue drops new events and increments the webhook drop counter. The WebSocket handler never waits for HTTP delivery.
- 🔄 **Redis readiness:** Each subscription owns its discovery operation. Reconnecting cancels pending discovery and refreshes the command heartbeat before the node accepts new connections.
- 🔐 **Lock safety:** Per-connection state uses `parking_lot::Mutex` which never poisons. A panicked thread cannot cascade into server-wide lock failures.
- 🛡️ **Body integrity:** POST requests with a `body_md5` query parameter are verified against the actual request body, catching tampering or corruption in transit.

---

## 📁 Project Structure

```
src/
├── adapter/         # 🔌 Storage abstraction layer
│   ├── mod.rs       #   Adapter trait definition
│   ├── local.rs     #   Single-node in-memory adapter
│   ├── namespace.rs #   Per-app state (sockets, channels, presence)
│   └── redis/       #   Multi-node Redis adapter
│       ├── mod.rs   #     Redis adapter (presence rosters, stats heartbeats, occupancy)
│       ├── pubsub.rs#     Pub/sub, heartbeats, peer discovery
│       └── request_response.rs # Cross-node RPC types
├── app/             # 📱 App management and lookup
├── auth/            # 🔑 HMAC-SHA256 channel and signin authentication
├── cache/           # 💾 Cache drivers (memory + Redis)
├── config/          # ⚙️ Configuration loading and defaults
├── http/            # 🌐 Pusher HTTP REST API
│   ├── auth.rs      #   HTTP request signature and body MD5 verification
│   ├── mod.rs       #   Router setup
│   └── routes/      #   Endpoint handlers
├── metrics/         # 📊 Atomic counters for real-time stats
├── protocol/        # 📡 Pusher protocol messages, channel types, error codes
├── rate_limit/      # 🛡️ Per-app rate limiting
├── webhook/         # 🪝 Webhook delivery (batching, HMAC signing, retries)
├── websocket/       # 🔌 WebSocket handler and event processing
│   ├── mod.rs       #   Connection handler, admission control
│   ├── connection.rs#   Per-connection state (parking_lot::Mutex)
│   ├── lifecycle.rs #   Message routing and disconnect cleanup
│   ├── socket_id.rs #   Socket ID generation
│   └── events/      #   Event handlers (subscribe, unsubscribe, signin, client events, ping/pong)
├── server.rs        # 🚀 Server orchestration, startup, sd-notify, stats computation
├── state.rs         # 🏗️ Shared application state
├── util.rs          # 🧠 Memory usage sampling (Linux /proc; macOS no-op)
├── lib.rs           # 📦 Module exports
└── main.rs          # 🏁 CLI entry point
```

---

## 🔌 Default Ports Reference

| Port | Purpose |
|---|---|
| `6001` | 🔌 WebSockets, plus REST and health checks unless moved to `api_listen` |
| `9100` | 📊 Stats (`/stats`) and health check (`/health`) — only when `metrics_enabled = true` |

---

## 🤝 Contributing

Contributions are welcome. Please open an issue or pull request.

---

## 📜 License

rushsocket is dual-licensed under [MIT](LICENSE-MIT) and [Apache 2.0](LICENSE-APACHE).

---

## 🔗 Links

- 🌐 **Website:** [rushsocket.xyz](https://rushsocket.xyz)
- 📧 **Email:** [dev@rushsocket.xyz](mailto:dev@rushsocket.xyz)
- 🐙 **GitHub:** [github.com/rushsocket/rushsocket](https://github.com/rushsocket/rushsocket)
