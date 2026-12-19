# ⚡ rushsocket

**RushSocket** is a self-hosted WebSocket server written in Rust. Connect Pusher Channels protocol v7 clients, publish events through a signed HTTP API, and add Redis when you need multiple nodes.

[**Download v1.3.0**](https://github.com/rushsocket/rushsocket/releases/tag/v1.3.0) · [Release notes](CHANGELOG.md) · [Run locally](#run-locally) · [Separate the HTTP API](#private-http-api)

[![Website](https://img.shields.io/badge/website-rushsocket.xyz-00ff41)](https://rushsocket.xyz)
[![License: MIT/Apache-2.0](https://img.shields.io/badge/license-MIT%2FApache--2.0-blue)](LICENSE-MIT)
[![Rust](https://img.shields.io/badge/built%20with-Rust-orange)](https://www.rust-lang.org/)
[![Pusher Protocol](https://img.shields.io/badge/Pusher%20Protocol-v7-brightgreen)](https://pusher.com/docs/channels/library_auth_reference/pusher-websockets-protocol/)
[![WebSocket](https://img.shields.io/badge/WebSocket-RFC%206455-blue)](https://datatracker.ietf.org/doc/html/rfc6455)

---

## Run locally

With a current stable Rust toolchain, build and start the release from source on Linux or macOS. Skip the first two commands if you already have the repository open.

```bash
git clone --branch v1.3.0 --depth 1 https://github.com/rushsocket/rushsocket.git
cd rushsocket
cargo run --locked --release
```

The server starts on loopback using the local adapter. In a second terminal, check readiness and the local statistics snapshot.

```bash
curl -fsS http://127.0.0.1:6001/ready && echo
curl -fsS http://127.0.0.1:9100/stats && echo
```

Expect `OK` from readiness. Try [sending an event](#send-your-first-event) with the built-in development app. For production, use a configuration file with unique credentials.

## Upgrading to v1.3.0

If you run the v1.2.3 server, keep your existing TOML configuration, ports and TLS settings. The optional `api_listen` setting still controls whether REST uses a separate listener. Check the installed version with `rushsocket --version`.

- **Cache channels** now clear the previous event on publish when `cache_ttl = 0`. Connected clients still receive the live event. A later subscription gets `pusher:cache_miss`.
- **Presence subscriptions** report status `503` in `pusher:subscription_error` if Redis cannot process the join. A full channel returns `403`.
- **Rust library users** who implement `Adapter::try_add_presence_member` must return `adapter::PresenceError` on failure. `Namespace::channels` now holds `Arc` snapshots. Use `add_to_channel` and `remove_from_channel` to change membership.

### Upgrading from v1.2.2 or earlier

Review the REST changes introduced in v1.2.3 before switching the server binary.

| Change | What to check |
|---|---|
| Optional private HTTP listener | Existing installations keep one port. Configure [`api_listen`](#private-http-api) to move REST and readiness checks off the WebSocket listener. |
| Authentication responses | Unknown apps, bad signatures and invalid body digests now return the same `401`. Only authenticated requests can receive `403` for a disabled app. |
| Failed authentication limit | The default is 30 failures per minute per TCP peer. Check [proxy behavior and retry timing](#authentication-failures-and-browser-origins). |
| Browser access | REST CORS defaults to off. Use `api_cors_origins` for REST and `allowed_origins` for WebSockets. |
| Credentials | Blank app secrets fail validation. The Linux installer generates a 32-byte secret on a fresh install and preserves existing credentials on upgrade. |

## 📑 Table of Contents

- [Installation](#-installation) · [Configuration](#configuration) · [CLI usage](#-cli-usage)
- [HTTP REST API](#-http-rest-api) · [Private HTTP API](#private-http-api) · [Webhooks](#-webhooks)
- [Health and readiness](#-health--readiness) · [Stats](#-stats) · [Default ports](#-default-ports-reference)
- [Redis](#-horizontal-scaling-with-redis) · [TLS](#-tls--ssl) · [Cloudflare](#-cloudflare-wss-proxy)
- [Channel types](#-channel-types) · [Architecture](#-architecture) · [Project structure](#-project-structure) · [License](#-license)

## 🚀 Features

- **Realtime delivery** with public, private, presence, encrypted-private and cache channels, client events and user sign-in.
- **Backend controls** for signed single and batch events, connection counts, user termination and signed webhooks.
- **Single-node or clustered operation** with in-memory state by default and Redis for cross-node delivery, presence and connection quotas.
- **Operations** with built-in TLS, per-app limits, slow-consumer protection, health checks, metrics, systemd readiness and graceful shutdown.

---

## 📦 Installation

### Linux binaries and installer

The [v1.3.0 release](https://github.com/rushsocket/rushsocket/releases/tag/v1.3.0) provides Linux archives for [x86_64](https://github.com/rushsocket/rushsocket/releases/download/v1.3.0/rushsocket-linux-x86_64.tar.gz) and [ARM64](https://github.com/rushsocket/rushsocket/releases/download/v1.3.0/rushsocket-linux-aarch64.tar.gz), each with a SHA-256 checksum.

On a Linux host with systemd, download and review the [installer](install.sh), then install the pinned release. The script uses Bash, curl, tar, sha256sum and OpenSSL.

```bash
curl -fsSL https://raw.githubusercontent.com/rushsocket/rushsocket/v1.3.0/install.sh -o rushsocket-install.sh
sudo bash rushsocket-install.sh v1.3.0
```

Omit the version argument to install the latest published release. The script verifies the archive checksum, installs `/usr/local/bin/rushsocket`, enables the systemd unit and restarts the service. It supports Linux `x86_64` and `aarch64` only.

A fresh install creates `/etc/rushsocket/config.toml` with mode `0600`, app ID `rushsocket-id` and a randomly generated key and secret. **Use the credentials in that file** for the installed service. Upgrades preserve the file.

### 🔨 Build from Source

On macOS or Linux, run the following from the repository root. Windows is unsupported.

```bash
cargo build --locked --release
./target/release/rushsocket --version
./target/release/rushsocket --help
```

The executable is `target/release/rushsocket`. Use [CLI options](#-cli-usage) to choose a configuration file.

### 🐧 Systemd (Linux)

The service uses `Type=notify` and starts RushSocket with `--config /etc/rushsocket/config.toml`.

```bash
systemctl status rushsocket
sudo systemctl restart rushsocket
journalctl -u rushsocket -f
```

To stop the service and remove the binary and unit, run the [uninstaller](uninstall.sh). It keeps `/etc/rushsocket` by default. Pass `--purge` only if you want to permanently delete that directory and its credentials.

```bash
curl -fsSL https://raw.githubusercontent.com/rushsocket/rushsocket/v1.3.0/uninstall.sh -o rushsocket-uninstall.sh
sudo bash rushsocket-uninstall.sh
```

---

## Configuration

Running `rushsocket` without flags uses built-in development settings. The server binds to `127.0.0.1` and uses the same app credentials as [config/default.toml](config/default.toml). It reads a file only when given `--config`.

A TOML file needs at least one `[[apps]]` entry. Each app needs a unique `id`, a unique `key` and a nonblank `secret`. Supply the key to the client and keep the secret on your backend. Put server-wide options before the first TOML table.

The example below uses placeholder credentials. Replace them before deployment. Uncomment the optional settings only when needed.

### 📋 Full Configuration Reference

```toml
# =============================================================================
# rushsocket configuration
# =============================================================================
#
# Per-app rate limits and connection caps use -1 for unlimited.
# Load with: rushsocket --config /path/to/config.toml

# --- Server ---
host = "127.0.0.1"                  # IP literal for the main listener
port = 6001
metrics_host = "127.0.0.1"          # Independent metrics listener
auth_timestamp_grace_secs = 600     # Maximum clock skew in seconds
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
# cert_path = "/path/to/cert.pem"
# key_path = "/path/to/key.pem"

# --- Apps ---
[[apps]]
id = "my-app-id"
key = "my-app-key"
secret = "my-app-secret"
enabled = true
client_event_mode = "all"           # "all", "members", or "none"
enable_user_authentication = true
enable_cache_channels = true
allowed_origins = []                 # To restrict WebSocket origins, use ["https://app.example.com"]

# Webhooks
# webhook_url = "https://example.com/webhooks"
webhook_batch_ms = 1000              # Batching interval (ms), must be >= 1
enable_subscription_count_webhook = false

# Connection cap and per-second rate limits (-1 = unlimited)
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
| `host` | `"127.0.0.1"` | IP address for the main listener. `0.0.0.0` binds all IPv4 interfaces. |
| `port` | `6001` | Main listener for WebSockets and, by default, HTTP API and health checks |
| `api_listen` | unset | Optional private IP and port for REST and health checks. See [Private HTTP API](#private-http-api). |
| `api_cors_origins` | `[]` | Exact allowed HTTP(S) origins for REST responses. Empty disables cross-origin sharing. |
| `max_http_auth_failures_per_minute` | `30` | Failed REST authentications per TCP peer per node. Zero disables this limit. |
| `metrics_host` | `"127.0.0.1"` | Independent IP address for `/stats` and `/health`. Hostnames fail validation. |
| `metrics_enabled` | `true` | Enable the stats/health server |
| `metrics_port` | `9100` | Stats server port |
| `mode` | `"full"` | Label reported as `server.mode` in `/stats` |
| `debug` | `false` | Enable verbose debug logging |
| `max_http_event_body_kb` | `64` | Maximum request body for `/events` in KiB |
| `max_http_batch_body_kb` | `1280` | Maximum request body for `/batch_events` in KiB |
| `max_concurrent_http_requests` | `256` | Shared capacity across API routes. Excess requests receive `503`. Set to `0` for unlimited. Health checks are exempt. |

#### Adapter and TLS options

| Option | Default | Description |
|---|---|---|
| `adapter` | `"local"` | Select `"redis"` for multi-node delivery and shared caching. |
| `redis.url` | `"redis://127.0.0.1:6379"` | Redis endpoint used by the Redis adapter and cache. |
| `redis.prefix` | `"rushsocket"` | Namespace for keys and Pub/Sub channels. |
| `redis.request_timeout` | `5000` | Positive peer request timeout in milliseconds. |
| `ssl.enabled` | `false` | Enable TLS on the main and optional private listeners. |
| `ssl.cert_path` | unset | Path to a PEM certificate chain. Required when TLS is enabled. |
| `ssl.key_path` | unset | Path to the PEM private key. Required when TLS is enabled. |

#### ⏱️ Connection Lifecycle

| Option | Default | Description |
|---|---|---|
| `activity_timeout` | `120` | Timeout in seconds advertised in `pusher:connection_established` |
| `server_ping_interval` | `60` | Seconds of inactivity before the server sends a ping |
| `server_pong_timeout` | `15` | Seconds to wait for client activity after a ping before closing |
| `shutdown_drain_period` | `10` | Seconds to wait for WS connections to drain after SIGTERM |
| `shutdown_grace_period` | `6` | Hard timeout for in-flight HTTP requests after drain period |
| `auth_timestamp_grace_secs` | `600` | Maximum REST timestamp skew in seconds, past or future |

#### 🧠 Memory & Cache

| Option | Default | Description |
|---|---|---|
| `memory_threshold_percent` | `90.0` | On Linux, reject new connections when RushSocket’s resident memory reaches this percentage of total system memory. Set to `0` to disable. |
| `cache_ttl` | `3600` | Cache lifetime in seconds. With `0`, publishing clears the previous cached event and skips storing the new one. |

#### 🔧 Per-App Options

| Option | Default | Description |
|---|---|---|
| `id` | — | Unique app identifier |
| `key` | — | Public app key (used by clients) |
| `secret` | — | Private app secret (used for HMAC signing) |
| `enabled` | `true` | Enable or disable the app |
| `client_event_mode` | `"all"` | `"all"` permits subscribed clients on private and presence channels, including cache variants. `"members"` requires presence membership. `"none"` disables client events. Encrypted channels reject client events. |
| `enable_user_authentication` | `true` | Enable `pusher:signin` |
| `enable_cache_channels` | `true` | Enable cache channel replay for new subscribers |
| `allowed_origins` | `[]` | Empty allows all. A configured list requires an Origin header matching an entry (case-insensitive) or `"*"`. |
| `webhook_url` | — | URL to receive webhook POST requests |
| `webhook_batch_ms` | `1000` | Webhook batching interval in milliseconds, minimum 1. Batches also flush at 10 events. |
| `enable_subscription_count_webhook` | `false` | Enable `subscription_count` webhook events |
| `max_connections` | `-1` | Concurrent connections per app on this node or across the Redis deployment. Negative values remove the cap. |
| `max_backend_events_per_sec` | `-1` | Per-app signed write limit on each node. A multi-channel trigger or user termination costs one request. Each event in a batch counts separately. |
| `max_client_events_per_sec` | `-1` | Client events per second per socket |
| `max_read_req_per_sec` | `-1` | Authenticated HTTP reads per second per app on this node |
| `max_presence_members_per_channel` | `200` | Maximum unique users in a presence channel |
| `max_presence_member_size_in_kb` | `2` | Maximum serialized `channel_data` size per member in KiB |
| `max_channel_name_length` | `256` | Per-app channel name limit. The protocol validator also enforces a 200-character ceiling. |
| `max_event_channels_at_once` | `200` | Max channels per trigger request |
| `max_event_name_length` | `256` | Maximum event name length in bytes |
| `max_event_payload_in_kb` | `32` | Maximum event data size in KiB |
| `max_event_batch_size` | `20` | Max events per batch trigger request |
| `max_message_size_in_kb` | `40` | Size limit in KiB for an incoming WebSocket frame and a complete message |

---

## 💻 CLI Usage

```text
A Pusher Protocol v7 compatible WebSocket server written in Rust

Usage: rushsocket [OPTIONS]

Options:
  -c, --config <CONFIG>  Path to config file
  -h, --help             Print help
  -V, --version          Print version
```

```bash
# Start with the built-in local development app
rushsocket

# Start with a specific file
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

Channel detail returns an `occupied` boolean by default. Request `info=subscription_count` or, for presence channels, `info=user_count`. To get both, use `info=subscription_count,user_count`. On the channel list, `user_count` also requires a `filter_by_prefix` beginning with `presence-`.

For `POST /apps/{app_id}/events`, pass `name`, a string `data` and either `channel` or a `channels` array. Duplicate channels receive the event once. Set `socket_id` to exclude the sender. For structured payloads, serialize the data as a JSON string before encoding the outer request.

`POST /apps/{app_id}/batch_events` takes a `batch` array with at least one event. Each item specifies a single `channel`. The server checks the entire batch against the app's remaining quota before caching or publishing any event. If the quota is insufficient, the server returns HTTP 429 and the batch consumes no quota. Split batches larger than a full second's allowance into smaller requests.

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

Sign requests on your backend with the app secret. The signature covers the HTTP method, path and canonical query, separated by two newline characters.

```text
METHOD\n/apps/{app_id}/endpoint\ncanonical_query
```

1. Include `auth_key`, `auth_version=1.0` and `auth_timestamp` (Unix seconds). The server accepts timestamps within `auth_timestamp_grace_secs` of its clock in either direction.
2. For a nonempty POST body, include `body_md5` as the hexadecimal MD5 of the exact bytes you will send.
3. Exclude `auth_signature`. Sort all other query parameters by key and join the decoded `key=value` pairs with `&`. For example, sign `filter_by_prefix=%40foo` as `filter_by_prefix=@foo`.
4. Compute the hexadecimal HMAC-SHA256 of the signing string with the app secret. Add it as `auth_signature` and URL-encode the query for transport.

### Send your first event

Use the server from [Run locally](#run-locally) with its built-in development credentials. This example uses Node.js with a built-in `WebSocket` client and Python 3 with its standard library. The Linux service uses its own credentials.

**Subscribe** in a second terminal. Wait for `Subscribed to demo`.

```bash
node <<'JS'
const ws = new WebSocket("ws://127.0.0.1:6001/app/rushsocket-key?protocol=7");
ws.onmessage = ({ data }) => {
  const msg = JSON.parse(data);
  if (msg.event === "pusher:connection_established") {
    ws.send(JSON.stringify({ event: "pusher:subscribe", data: { channel: "demo" } }));
  } else if (msg.event === "pusher_internal:subscription_succeeded") {
    console.log("Subscribed to demo");
  } else if (msg.event === "pusher:ping") {
    ws.send(JSON.stringify({ event: "pusher:pong" }));
  } else if (msg.event === "greeting") {
    console.log(msg.data);
    ws.close();
  }
};
JS
```

**Publish** in a third terminal. Keep the secret in server-side code.

```bash
python3 - <<'PYTHON'
import hashlib, hmac, json, time
from urllib.parse import urlencode
from urllib.request import Request, urlopen

path = "/apps/rushsocket-id/events"
body = json.dumps({"name": "greeting", "channel": "demo", "data": "Hello from RushSocket"}).encode()
params = {
    "auth_key": "rushsocket-key",
    "auth_timestamp": str(int(time.time())),
    "auth_version": "1.0",
    "body_md5": hashlib.md5(body).hexdigest(),
}
query = "&".join(f"{k}={v}" for k, v in sorted(params.items()))
signed = f"POST\n{path}\n{query}".encode()
params["auth_signature"] = hmac.new(b"rushsocket-secret", signed, hashlib.sha256).hexdigest()
url = f"http://127.0.0.1:6001{path}?{urlencode(params)}"
req = Request(url, data=body, headers={"Content-Type": "application/json"})
with urlopen(req, timeout=5) as response:
    print(response.status, response.read().decode())
PYTHON
```

The publisher prints `200 {}`. The subscriber prints `Hello from RushSocket` and disconnects. If you configured `api_listen`, send the Python request to the private address and leave the WebSocket on the main port.

---

## 🪝 Webhooks

Set `webhook_url` inside an app entry to receive signed event batches at your server.

### 📬 Delivery

Each configured app queues up to 4,096 events and runs up to four concurrent deliveries. Batches flush every `webhook_batch_ms` (default 1,000 ms) or when they reach 10 events.

Each attempt has a five-second timeout. A non-2xx response or network error triggers up to two retries after delays of two and four seconds. Redirects are never followed. A full queue or an exhausted retry budget increments `drops.webhook_events`.

### 📋 Headers

| Header | Description |
|---|---|
| `Content-Type` | `application/json` |
| `X-Pusher-Key` | The public app key |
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
| `client_event` | Client sends a `client-*` event on a private or presence channel | `{"name": "client_event", "channel": "presence-chat", "event": "client-typing", "data": "...", "socket_id": "1.1", "user_id": "user-42"}` |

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

Verify the signature against the original HTTP body bytes before parsing JSON.

```python
import hmac, hashlib

def verify_webhook(secret: str, signature: str, body: bytes) -> bool:
    expected = hmac.new(secret.encode(), body, hashlib.sha256).hexdigest()
    return hmac.compare_digest(expected, signature)
```

```php
$expected = hash_hmac('sha256', $body, $secret);
$valid = hash_equals($expected, $signature);
```

---

## 💚 Health & Readiness

Check the main HTTP port by default or the private port when `api_listen` is set. These endpoints require no signature and stay outside the API concurrency and authentication limits.

| Endpoint | HTTP 200 | HTTP 503 |
|---|---|---|
| `GET /` | Listener is serving requests | — |
| `GET /ready` | Adapter is ready and the server is accepting connections | Adapter lost readiness or shutdown started |
| `GET /accept-traffic` | Shutdown has not started | Shutdown started |

Use `/ready` for load balancer checks. Startup waits for the adapter before serving requests. After startup, a Redis disconnection can make `/ready` return `503` while `/accept-traffic` still returns `200`.

## 📊 Stats

When `metrics_enabled = true`, a separate HTTP listener binds to `metrics_host:metrics_port` (default `127.0.0.1:9100`). It serves plain HTTP even when TLS is enabled for WebSocket and REST traffic. Keep this listener private.

`GET /health` returns `{"status":"ok"}` for the metrics listener. `GET /stats` returns a JSON snapshot refreshed every two seconds. It can return `{}` before the first sample.

| Field | Meaning |
|---|---|
| `server` | Version, adapter, mode, uptime and shutdown state |
| `connections`, `channels`, `apps` | Node-local counts, including live connections and channels per app |
| `messages` | WebSocket messages and REST calls, including API errors |
| `http_auth.failures` | HTTP 401 responses from API handlers |
| `http_auth.throttled` | Requests blocked by the failed authentication limiter |
| `network` | WebSocket and REST body bytes, with totals. REST counters exclude headers, health checks and WebSocket upgrades. |
| `drops` | Dropped Redis broadcasts and webhook events |
| `process`, `system` | Process and host measurements. Detailed `/proc` data is available on Linux. |

Authentication counters accumulate for the lifetime of the process. A warning records when a peer exhausts its budget. Debug logs report failure categories without signed URLs or credentials.

---

## 🔴 Horizontal Scaling with Redis

Use the Redis adapter for cross-node event delivery, shared presence, connection quotas and cached events. Set `adapter` at the root of the TOML file and update the existing `[redis]` table. All nodes in a deployment should share the same Redis database, prefix and app credentials.

```toml
adapter = "redis"

[redis]
url = "redis://127.0.0.1:6379"
prefix = "rushsocket"
request_timeout = 5000
```

The example uses a local Redis instance. Set `url` to the deployment's Redis endpoint and choose a separate prefix for each environment. `request_timeout` is the peer request timeout in milliseconds and must be positive. Restart each node after updating its configuration.

### 🗃️ Redis Data Model

The configured `prefix` namespaces both keys and Pub/Sub channels.

| Key Pattern | Type | Purpose | TTL |
|---|---|---|---|
| `{prefix}:occupied:{app}:{channel}` | String | 🏠 Channel occupancy token | 15s (refreshed every 5s by every node with local subscribers) |
| `{prefix}:presence_nodes:{app}:{channel}` | Set | Keys of nodes with members on this channel | 20s, refreshed by active nodes |
| `{prefix}:presence_nodes:{app}:{channel}:{node_id}` | String | This node’s current presence members | 20s |
| `{prefix}:connections:{app}` | Hash | Cluster connection quota with a count per node. Quota operations remove stale peer entries after `node_stats` expires. | None |
| `{prefix}:node_stats:{node_id}` | String | 📊 Node stats JSON (connections, channels) | 15s |
| `{prefix}:cache:{app}:{channel}` | String | 💾 Last cache-channel event (via RedisCache; prefix applied inside the driver) | `cache_ttl` |
| `{prefix}#broadcast` | Pub/Sub | 📡 Channel messages, heartbeats | — |
| `{prefix}#request` | Pub/Sub | 📨 Cross-node RPC requests | — |
| `{prefix}#response:{node_id}` | Pub/Sub | 📩 Cross-node RPC responses | — |

### 🔧 Cluster Features

**Upgrading a Redis deployment from v1.1.0 or earlier.** Drain and stop all old RushSocket nodes before starting this build. The presence key format and the termination RPC changed. Clients rebuild presence on reconnect. Any legacy presence and psock hashes left by earlier crashes are ignored. Preserve the Redis cache keys.

**Event publishing.** A Redis publish failure returns HTTP 503. Local recipients or earlier items in a batch may already have received the event. Use an application event ID for deduplication when retrying.

**Global presence.** Redis merges live node rosters and checks the channel member limit atomically. Multiple sockets belonging to one user occupy one member slot. When a join fails, the WebSocket `pusher:subscription_error` payload reports status `403` for a full channel or `503` if Redis cannot process the join. A Redis restart triggers restoration from connected clients on each node. Lease expiry cleans up crash state without generating a member-removed webhook.

**User termination.** The HTTP endpoint returns 503 when the cluster cannot confirm the request. A successful request means the live target nodes have marked the user’s existing connections for closure. Callers can retry an incomplete request. A node that loses its revocation subscription closes its signed-in connections. Those clients must reconnect and sign in again.

**Counts and freshness.** Each node publishes a stats snapshot every five seconds with a 15-second TTL. Channel lists and subscription counts combine local state with these peer snapshots. The signed `/connections` endpoint reads the cluster quota hash and falls back to a local count if that read fails. Presence counts come from distinct IDs across live rosters, so Redis can return a count without transferring the full roster.

**🏠 Distributed occupancy** uses a 15-second token to deduplicate `channel_occupied` and `channel_vacated` webhooks across the cluster. The first local subscriber on each node changes the token. A vacate can clear only the token it checked. Every five seconds, nodes with subscribers renew the token. If Redis loses the token, a heartbeat restores it without sending another `channel_occupied` webhook.

The last node to see all subscribers leave checks the count with every peer. A timeout or missing reply suppresses `channel_vacated`. In that case the key may expire after 15 seconds and the next join can emit `channel_occupied` without a matching `channel_vacated`.

### ⚙️ Redis Adapter Behavior

- **Discovery and recovery.** The node announces itself, waits for each expected peer to acknowledge discovery and refreshes its state before reporting readiness. It repeats discovery and state restoration on reconnect. With the default request timeout, startup waits up to ten seconds for readiness.
- **Peer liveness.** Nodes send a Pub/Sub heartbeat every 30 seconds. A subscriber reconnects after 45 seconds of silence. Peers age out of the registry after 60 seconds.
- **Connection quotas.** Redis enforces `max_connections` across nodes. If the quota operation fails, unlimited apps can still admit clients. Apps with a finite limit reject the connection with code `4009`. Exceeding a known quota returns `4004`.
- **Traffic separation.** Redis uses separate connections for event broadcasts and peer requests. Both the local and Redis adapters apply REST and client event rate limits on each node.

---

## 🔒 TLS / SSL

RushSocket can serve TLS directly with Rustls. A reverse proxy is optional. Set `[ssl]` in your TOML file to the paths of the PEM certificate chain and private key.

```toml
[ssl]
enabled = true
cert_path = "/etc/letsencrypt/live/yourdomain.com/fullchain.pem"
key_path = "/etc/letsencrypt/live/yourdomain.com/privkey.pem"
```

Use `wss://` for WebSocket connections and `https://` for REST and readiness checks. They share the main port by default. If you set [`api_listen`](#private-http-api), both listeners use this certificate. Connect using a hostname covered by it and restart RushSocket after renewal. The metrics listener remains plain HTTP.

---

## ☁️ Cloudflare (WSS Proxy)

Use a TLS reverse proxy for the public WebSocket endpoint and keep the [HTTP API private](#private-http-api).

1. Enable the Cloudflare proxy for your WebSocket hostname. Set [Full (strict)](https://developers.cloudflare.com/ssl/origin-configuration/ssl-modes/full-strict/) and configure a valid certificate for the origin hostname on the reverse proxy.
2. Forward only `/app/{key}` WebSocket upgrades to the main listener on loopback. Keep `/apps/*`, the health routes and metrics off the public hostname. Restrict direct access to the origin.
3. With `pusher-js` loaded, use your public hostname and app key. Set `cluster` as required by the SDK and `wsHost` to your proxy.

```js
const pusher = new Pusher('your-app-key', {
    cluster: 'mt1',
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

The channel name determines the authorization and caching rules. Names must be nonempty and fit both the app limit and the 200-byte protocol limit. They may contain ASCII letters, digits and the characters `-_=@,.;`. A leading `#` is optional and must be followed by at least one character.

| Channel Prefix | Type | Description |
|---|---|---|
| *(none)* | 📢 **Public** | Anyone can subscribe, no authentication required |
| `private-` | 🔒 **Private** | Requires server-side authentication before subscribing |
| `presence-` | 👥 **Presence** | Private + tracks who is subscribed with user info |
| `private-encrypted-` | 🔐 **Encrypted Private** | Requires private authorization. The publishing and subscribing clients handle encryption and decryption. |
| `cache-` | 💾 **Cache (public)** | Replays the last cached REST event while its TTL is valid |
| `private-cache-` | 💾 **Cache + private** | Pusher v7 form. Legacy `cache-private-` is also accepted as a **different** channel name |
| `presence-cache-` | 💾 **Cache + presence** | Pusher v7 form. Legacy `cache-presence-` is also accepted as a **different** channel name |
| `private-encrypted-cache-` | 💾 **Cache + encrypted** | Pusher v7 form. Legacy `cache-private-encrypted-` is also accepted as a **different** channel name |

Use `filter_by_prefix=presence-` for `presence-cache-*` channels. The legacy `cache-presence-*` names have a different prefix and independent cache keys.

With caching enabled, a new subscription gets the cached event after its subscription acknowledgement or a `pusher:cache_miss` WebSocket event if the cache is empty. Resubscribing on the same socket repeats the acknowledgement without another replay.

---

## 🏗️ Architecture

### 🔄 Connection Lifecycle

1. The client opens `/app/{key}`. The server returns HTTP `503` before upgrade when it is unavailable.
2. RushSocket checks the app, origin, memory threshold and connection quota. A successful client receives `pusher:connection_established` with a `socket_id` and `activity_timeout`.
3. The client subscribes to a channel. Private and presence subscriptions require authorization from the application backend.
4. After `server_ping_interval` seconds of inactivity, the server sends `pusher:ping`. Clients should respond with `pusher:pong`. If activity does not resume within `server_pong_timeout`, the server closes with code `4201`.
5. On shutdown, the server stops admitting connections, signals connected clients with code `4200` and drains work within the configured time limits.

### 🔌 Adapter Model

The local adapter stores app and channel state in process memory. It reserves connection slots atomically and checks presence limits while holding the channel entry lock. The Redis adapter keeps local socket handles and coordinates delivery, occupancy, quotas and presence across nodes.

### Delivery and backpressure

Multi-channel REST requests encode the data string once. Each channel gets its own event frame, shared across local recipients through reference-counted bytes. The server snapshots recipients before enqueueing. When a socket's 512-message outbound queue fills, the server closes that slow connection.

On Linux, a background sampler divides the process’s resident memory (`VmRSS`) by total system memory (`MemTotal`). It updates the admission check every two seconds, even when the metrics listener is disabled.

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
│       ├── lua.rs       # Connection quota and occupancy scripts
│       ├── presence.lua # Atomic membership and distinct user counts
│       ├── presence.rs  # Presence leases and snapshots
│       ├── pubsub.rs    # Pub/sub, heartbeats, peer discovery
│       └── request_response.rs # Cross-node RPC types
├── app/             # 📱 App management and lookup
├── auth/            # 🔑 HTTP, channel and sign-in signatures
├── cache/           # 💾 Cache drivers (memory + Redis)
├── config/          # ⚙️ Configuration loading and defaults
├── http/            # 🌐 Pusher HTTP REST API
│   ├── auth.rs      #   HTTP request signature and body MD5 verification
│   ├── metrics.rs   #   HTTP request and byte counters
│   ├── throttle.rs  #   Failed authentication limits per TCP peer
│   ├── mod.rs       #   Routes, CORS and concurrency limits
│   └── routes/      #   Endpoint handlers
├── metrics/         # 📊 Atomic counters for real-time stats
├── protocol/        # 📡 Pusher protocol messages, channel types, error codes
├── rate_limit/      # 🛡️ Per-app and per-socket rate limits
├── webhook/         # 🪝 Webhook delivery (batching, HMAC signing, retries)
├── websocket/       # 🔌 WebSocket handler and event processing
│   ├── mod.rs       #   Connection handler, admission control
│   ├── connection.rs #  Per-connection state and outbound queue
│   ├── lifecycle.rs #   Message routing and disconnect cleanup
│   ├── socket_id.rs #   Socket ID generation
│   └── events/      #   Event handlers (subscribe, unsubscribe, signin, client events, ping/pong)
├── server.rs        # 🚀 Server orchestration, startup, sd-notify, stats computation
├── state.rs         # 🏗️ Shared application state
├── util.rs          # 🧠 Process and system statistics from Linux /proc
├── lib.rs           # 📦 Module exports
└── main.rs          # 🏁 CLI entry point
```

---

## 🔌 Default Ports Reference

| Listener | Default address | Routes |
|---|---|---|
| Main | `127.0.0.1:6001` | `/app/{key}` plus REST and readiness unless split |
| Private HTTP API | Disabled | When `api_listen` is set, serves `/apps/*`, `/`, `/ready` and `/accept-traffic` |
| Metrics | `127.0.0.1:9100` | `/stats` and `/health` when `metrics_enabled = true` |

---

## 🤝 Contributing

Run the checks below from the repository root. Provide a disposable local Redis instance to exercise the live Redis tests. The recovery test starts a separate temporary instance when `redis-server` is on your path.

```bash
cargo fmt --all -- --check
cargo check --locked --all-targets --all-features
cargo clippy --locked --all-targets --all-features -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --locked --all-features --no-deps
REDIS_URL=redis://127.0.0.1:6379 cargo test --locked
cargo test --locked --release --test tls
```

To run the two 5,000-connection simulations, use a disposable Redis instance and a host with enough file descriptors for both ends of the WebSocket connections.

```bash
REDIS_URL=redis://127.0.0.1:6379 cargo test --locked --release --test sim -- --ignored --test-threads=1
```

The [GitHub Actions workflow](.github/workflows/release.yml) runs tests and a dependency audit on pushes to `main` and version tags, on pull requests and on manual runs. Pushing a `v*` tag also builds both Linux archives and their checksums. If a draft release already exists for that tag, the maintainer can verify and upload the build artifacts before publishing it. Otherwise, Actions publishes the release automatically.

---

## 📜 License

rushsocket is dual-licensed under [MIT](LICENSE-MIT) and [Apache 2.0](LICENSE-APACHE).

---

## 🔗 Links

- 🌐 **Website:** [rushsocket.xyz](https://rushsocket.xyz)
- 📧 **Email:** [dev@rushsocket.xyz](mailto:dev@rushsocket.xyz)
- 🐙 **GitHub:** [github.com/rushsocket/rushsocket](https://github.com/rushsocket/rushsocket)
