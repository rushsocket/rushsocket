//! In-process protocol and REST tests (local adapter).

mod common;

use std::time::Duration;

use common::{
    APP_ID, KEY, SECRET, Ws, channel_auth, recv_json_timeout, sign_query,
    socket_id_from_established, spawn_server,
};
use futures_util::{SinkExt, StreamExt};
use rushsocket::config::Config;
use rushsocket::server::build_app;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

async fn connect_ws(url: &str) -> (Value, Ws) {
    let (mut ws, _) = connect_async(url).await.expect("ws connect");
    let msg = recv_json(&mut ws).await;
    assert_eq!(msg["event"], "pusher:connection_established");
    (msg, ws)
}

async fn recv_json(ws: &mut Ws) -> Value {
    recv_json_timeout(ws, Duration::from_secs(3)).await
}

async fn assert_error_and_close(ws: &mut Ws, expected: u16) -> Value {
    let message = recv_json(ws).await;
    assert_eq!(message["event"], "pusher:error");
    let data: Value = serde_json::from_str(message["data"].as_str().unwrap()).unwrap();
    assert_eq!(data["code"], expected);

    let frame = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("close timeout")
        .expect("missing close frame")
        .expect("ws error");
    let Message::Close(Some(close)) = frame else {
        panic!("expected close code {expected}, got {frame:?}");
    };
    assert_eq!(u16::from(close.code), expected);
    data
}

#[tokio::test]
async fn binary_json_and_text_share_dispatch_and_metrics() {
    let srv = spawn_server(Config::default()).await;
    let (_, mut ws) = connect_ws(&srv.ws).await;
    let ping = r#"{"event":"pusher:ping"}"#;
    ws.send(Message::binary(vec![0xff])).await.unwrap();
    ws.send(Message::binary(ping.as_bytes())).await.unwrap();
    ws.send(Message::text(ping)).await.unwrap();
    for _ in 0..2 {
        assert_eq!(recv_json(&mut ws).await["event"], "pusher:pong");
    }
    let metrics = &srv.state.metrics;
    let ordering = std::sync::atomic::Ordering::Relaxed;
    assert_eq!(metrics.ws_messages_received.load(ordering), 3);
    assert_eq!(
        metrics.ws_bytes_received.load(ordering),
        1 + 2 * ping.len() as u64
    );
}

#[tokio::test]
async fn pong_is_not_unknown_event() {
    let srv = spawn_server(Config::default()).await;
    let (_est, mut ws) = connect_ws(&srv.ws).await;
    ws.send(Message::Text(r#"{"event":"pusher:pong"}"#.into()))
        .await
        .unwrap();
    ws.send(Message::Text(
        r#"{"event":"pusher:subscribe","data":{"channel":"public-ok"}}"#.into(),
    ))
    .await
    .unwrap();
    let msg = recv_json(&mut ws).await;
    assert_eq!(msg["event"], "pusher_internal:subscription_succeeded");
    assert_eq!(msg["channel"], "public-ok");
}

#[tokio::test]
async fn subscribe_private_without_auth_is_subscription_error_not_4009() {
    let srv = spawn_server(Config::default()).await;
    let (_est, mut ws) = connect_ws(&srv.ws).await;
    ws.send(Message::Text(
        r#"{"event":"pusher:subscribe","data":{"channel":"private-secret"}}"#.into(),
    ))
    .await
    .unwrap();
    let err = recv_json(&mut ws).await;
    assert_eq!(err["event"], "pusher:subscription_error");
    assert_eq!(err["channel"], "private-secret");
    ws.send(Message::Text(
        r#"{"event":"pusher:subscribe","data":{"channel":"public-ok"}}"#.into(),
    ))
    .await
    .unwrap();
    let ok = recv_json(&mut ws).await;
    assert_eq!(ok["event"], "pusher_internal:subscription_succeeded");
}

#[tokio::test]
async fn resubscribe_reacks_without_error() {
    let srv = spawn_server(Config::default()).await;
    let (_est, mut ws) = connect_ws(&srv.ws).await;
    let sub = r#"{"event":"pusher:subscribe","data":{"channel":"public-ok"}}"#;
    ws.send(Message::Text(sub.into())).await.unwrap();
    let first = recv_json(&mut ws).await;
    assert_eq!(first["event"], "pusher_internal:subscription_succeeded");
    ws.send(Message::Text(sub.into())).await.unwrap();
    let second = recv_json(&mut ws).await;
    assert_eq!(second["event"], "pusher_internal:subscription_succeeded");
}

#[tokio::test]
async fn connection_quota_uses_4004() {
    let mut cfg = Config::default();
    cfg.apps[0].max_connections = 1;
    let srv = spawn_server(cfg).await;
    let (_est, _hold) = connect_ws(&srv.ws).await;
    let (mut ws2, _) = connect_async(&srv.ws).await.expect("second connect");
    assert_error_and_close(&mut ws2, 4004).await;
}

#[tokio::test]
async fn unknown_and_disabled_apps_have_distinct_close_codes() {
    let mut cfg = Config::default();
    cfg.apps[0].enabled = false;
    let srv = spawn_server(cfg).await;
    let (mut unknown, _) = connect_async(srv.ws.replace(KEY, "missing")).await.unwrap();
    assert_error_and_close(&mut unknown, 4001).await;
    let (mut disabled, _) = connect_async(&srv.ws).await.unwrap();
    assert_error_and_close(&mut disabled, 4003).await;
    assert_eq!(srv.state.adapter.get_connection_count(APP_ID).await, 0);
}

#[tokio::test]
async fn memory_threshold_rejects_without_reserving_a_connection() {
    let srv = spawn_server(Config::default()).await;
    srv.state
        .set_memory_percent(srv.state.config.memory_threshold_percent);
    let (mut ws, _) = connect_async(&srv.ws).await.unwrap();
    let data = assert_error_and_close(&mut ws, 4009).await;
    assert_eq!(data["message"], "Memory usage too high");
    assert_eq!(srv.state.adapter.get_connection_count(APP_ID).await, 0);
    srv.state.set_memory_percent(0.0);
    let (_, _connected) = connect_ws(&srv.ws).await;
    assert_eq!(srv.state.adapter.get_connection_count(APP_ID).await, 1);
}

#[tokio::test]
async fn client_event_on_public_is_rejected() {
    let srv = spawn_server(Config::default()).await;
    let (_est, mut ws) = connect_ws(&srv.ws).await;
    ws.send(Message::Text(
        r#"{"event":"pusher:subscribe","data":{"channel":"public-ok"}}"#.into(),
    ))
    .await
    .unwrap();
    assert_eq!(
        recv_json(&mut ws).await["event"],
        "pusher_internal:subscription_succeeded"
    );
    ws.send(Message::Text(
        r#"{"event":"client-hello","channel":"public-ok","data":{}}"#.into(),
    ))
    .await
    .unwrap();
    let err = recv_json(&mut ws).await;
    assert_eq!(err["event"], "pusher:error");
}

#[tokio::test]
async fn client_event_on_private_is_forwarded() {
    let srv = spawn_server(Config::default()).await;
    let (est_a, mut a) = connect_ws(&srv.ws).await;
    let (est_b, mut b) = connect_ws(&srv.ws).await;
    let sid_a = socket_id_from_established(&est_a);
    let sid_b = socket_id_from_established(&est_b);
    let auth_a = channel_auth(&sid_a, "private-chat", None);
    let auth_b = channel_auth(&sid_b, "private-chat", None);
    a.send(Message::Text(
        format!(
            r#"{{"event":"pusher:subscribe","data":{{"channel":"private-chat","auth":"{auth_a}"}}}}"#
        )
        .into(),
    ))
    .await
    .unwrap();
    b.send(Message::Text(
        format!(
            r#"{{"event":"pusher:subscribe","data":{{"channel":"private-chat","auth":"{auth_b}"}}}}"#
        )
        .into(),
    ))
    .await
    .unwrap();
    assert_eq!(
        recv_json(&mut a).await["event"],
        "pusher_internal:subscription_succeeded"
    );
    assert_eq!(
        recv_json(&mut b).await["event"],
        "pusher_internal:subscription_succeeded"
    );
    a.send(Message::Text(
        r#"{"event":"client-hello","channel":"private-chat","data":"hi"}"#.into(),
    ))
    .await
    .unwrap();
    let fwd = recv_json(&mut b).await;
    assert_eq!(fwd["event"], "client-hello");
    assert_eq!(fwd["channel"], "private-chat");
    assert_eq!(fwd["data"], "hi");

    let event = json!({"event":"client-update", "channel":"private-chat",
                        "data":{"list":[false, null, "hi\n\"there\"", 3]}});
    a.send(Message::text(event.to_string())).await.unwrap();
    assert_eq!(recv_json(&mut b).await, event);
}

#[tokio::test]
async fn multi_channel_trigger_preserves_data_exclusion_and_cache_replay() {
    let srv = spawn_server(Config::default()).await;
    let (_, mut a) = connect_ws(&srv.ws).await;
    let (est, mut b) = connect_ws(&srv.ws).await;
    let room = json!({"channel":"room"}).to_string();
    for ws in [&mut a, &mut b] {
        let sub = json!({"event":"pusher:subscribe","data":room});
        ws.send(Message::text(sub.to_string())).await.unwrap();
        assert_eq!(
            recv_json(ws).await["event"],
            "pusher_internal:subscription_succeeded"
        );
    }

    let data = "quotes \" \n and \\ and 雪";
    let body = json!({
        "name":"test", "data":data, "channels":["room","cache-other","room"],
        "socket_id":socket_id_from_established(&est), "info":"subscription_count, user_count"
    });
    let result = post(&srv.http, "events", &body.to_string(), &[])
        .await
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(
        result,
        json!({"channels":{"room":{"subscription_count":2},"cache-other":{"subscription_count":0}}})
    );
    assert_eq!(
        recv_json(&mut a).await,
        json!({"event":"test","channel":"room","data":data})
    );

    // Pongs must be next on both sockets, with no duplicate or excluded event.
    for ws in [&mut a, &mut b] {
        let unsub = json!({"event":"pusher:unsubscribe","data":room});
        ws.send(Message::text(unsub.to_string())).await.unwrap();
        ws.send(Message::text(r#"{"event":"pusher:ping"}"#))
            .await
            .unwrap();
        assert_eq!(recv_json(ws).await["event"], "pusher:pong");
    }
    assert_eq!(
        srv.state
            .adapter
            .get_channel_socket_count(APP_ID, "room")
            .await,
        0
    );
    a.send(Message::text(
        r#"{"event":"pusher:subscribe","data":{"channel":"cache-other"}}"#,
    ))
    .await
    .unwrap();
    assert_eq!(
        recv_json(&mut a).await["event"],
        "pusher_internal:subscription_succeeded"
    );
    assert_eq!(
        recv_json(&mut a).await,
        json!({"event":"test","channel":"cache-other","data":data})
    );
}

#[tokio::test]
async fn batch_info_preserves_order_and_per_event_overrides() {
    let srv = spawn_server(Config::default()).await;
    let body = json!({"batch":[
        {"name":"first","channel":"public","data":"one"},
        {"name":"second","channel":"public","data":"two","info":"user_count"},
        {"name":"third","channel":"presence-room","data":"three","info":"user_count"}
    ]})
    .to_string();
    let query = [("info", "subscription_count".to_owned())];
    let result = post(&srv.http, "batch_events", &body, &query)
        .await
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(
        result,
        json!({"batch":[{"subscription_count":0},{},{"user_count":0}]})
    );
    let result = post(&srv.http, "batch_events", &body, &[])
        .await
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(result, json!({"batch":[{},{},{"user_count":0}]}));
}

#[tokio::test]
async fn cache_name_families_are_independent_keys() {
    let srv = spawn_server(Config::default()).await;
    let body_a = r#"{"name":"e","channel":"private-cache-foo","data":"{\"v\":1}"}"#;
    let body_b = r#"{"name":"e","channel":"cache-private-foo","data":"{\"v\":2}"}"#;
    trigger(&srv.http, body_a).await;
    trigger(&srv.http, body_b).await;

    let (est, mut ws) = connect_ws(&srv.ws).await;
    let sid = socket_id_from_established(&est);
    let auth = channel_auth(&sid, "private-cache-foo", None);
    ws.send(Message::Text(
        format!(
            r#"{{"event":"pusher:subscribe","data":{{"channel":"private-cache-foo","auth":"{auth}"}}}}"#
        )
        .into(),
    ))
    .await
    .unwrap();
    let sub = recv_json(&mut ws).await;
    assert_eq!(sub["event"], "pusher_internal:subscription_succeeded");
    let replay = recv_json(&mut ws).await;
    assert_eq!(replay["event"], "e");
    assert_eq!(replay["channel"], "private-cache-foo");
}

#[tokio::test]
async fn closing_emits_4200() {
    let srv = spawn_server(Config::default()).await;
    let (_est, mut ws) = connect_ws(&srv.ws).await;
    srv.state.set_closing();
    assert_error_and_close(&mut ws, 4200).await;
}

#[tokio::test]
async fn oversized_frame_reports_the_limit_before_closing() {
    let mut cfg = Config::default();
    cfg.apps[0].max_message_size_in_kb = 1;
    let srv = spawn_server(cfg).await;
    let (_, mut ws) = connect_ws(&srv.ws).await;
    ws.send(Message::Text("x".repeat(1025).into()))
        .await
        .unwrap();
    let data = assert_error_and_close(&mut ws, 4009).await;
    assert_eq!(data["message"], "Message too large");
}

#[tokio::test]
async fn unanswered_ping_closes_with_4201() {
    let srv = spawn_server(Config {
        server_ping_interval: 1,
        server_pong_timeout: 1,
        ..Config::default()
    })
    .await;
    let (_, mut ws) = connect_ws(&srv.ws).await;
    assert_eq!(recv_json(&mut ws).await["event"], "pusher:ping");
    assert_error_and_close(&mut ws, 4201).await;
}

#[tokio::test]
async fn closing_rejects_new_ws_with_503() {
    let srv = spawn_server(Config::default()).await;
    srv.state.set_closing();
    let err = connect_async(&srv.ws).await.unwrap_err();
    let tokio_tungstenite::tungstenite::Error::Http(response) = err else {
        panic!("expected an HTTP rejection, got {err}");
    };
    assert_eq!(response.status(), 503);
}

#[tokio::test]
async fn rest_empty_channels_is_400() {
    let srv = spawn_server(Config::default()).await;
    let body = r#"{"name":"e","channels":[],"data":"{}"}"#;
    let resp = trigger_status(&srv.http, body).await;
    assert_eq!(resp, 400);
}

#[tokio::test]
async fn rest_invalid_channel_name_is_400() {
    let srv = spawn_server(Config::default()).await;
    let body = r#"{"name":"e","channel":"has spaces","data":"{}"}"#;
    let resp = trigger_status(&srv.http, body).await;
    assert_eq!(resp, 400);
}

#[tokio::test]
async fn rest_missing_timestamp_is_401() {
    let srv = spawn_server(Config::default()).await;
    let url = format!(
        "{}/apps/{APP_ID}/channels?auth_key={KEY}&auth_version=1.0&auth_signature=00",
        srv.http
    );
    let status = reqwest::get(&url).await.unwrap().status();
    assert_eq!(status.as_u16(), 401);
}

fn encode_query_values_for_wire(qs: &str) -> String {
    qs.split('&')
        .map(|pair| {
            let mut parts = pair.splitn(2, '=');
            let k = parts.next().unwrap_or("");
            let v = parts.next().unwrap_or("");
            format!("{k}={}", v.replace('@', "%40").replace(',', "%2C"))
        })
        .collect::<Vec<_>>()
        .join("&")
}

#[tokio::test]
async fn rest_hmac_accepts_percent_encoded_query_signed_over_decoded() {
    let srv = spawn_server(Config::default()).await;
    let path = format!("/apps/{APP_ID}/channels");
    let qs = sign_query(
        "GET",
        &path,
        &[("filter_by_prefix", "@foo,bar".to_string())],
    );
    assert!(
        qs.contains("filter_by_prefix=@foo,bar"),
        "sign over decoded values: {qs}"
    );
    let wire = encode_query_values_for_wire(&qs);
    assert!(
        wire.contains("filter_by_prefix=%40foo%2Cbar"),
        "wire must percent-encode: {wire}"
    );
    let status = reqwest::get(format!("{}{path}?{wire}", srv.http))
        .await
        .unwrap()
        .status();
    assert_eq!(status.as_u16(), 200);
}

#[tokio::test]
async fn rest_batch_event_name_too_long_is_400() {
    let srv = spawn_server(Config::default()).await;
    let long_name = "e".repeat(300);
    let body = format!(r#"{{"batch":[{{"name":"{long_name}","channel":"c","data":"{{}}"}}]}}"#);
    assert_eq!(post_status(&srv.http, "batch_events", &body).await, 400);
}

#[tokio::test]
async fn batch_quota_is_per_event_and_rejection_is_atomic() {
    let mut cfg = Config::default();
    cfg.apps[0].max_backend_events_per_sec = 1;
    let srv = spawn_server(cfg).await;
    let event = r#"{"name":"e","channel":"cache-room","data":"ok"}"#;
    let batch = format!(r#"{{"batch":[{event},{event}]}}"#);
    assert_eq!(post_status(&srv.http, "batch_events", &batch).await, 429);
    assert!(
        srv.state
            .cache
            .get(&format!("cache:{APP_ID}:cache-room"))
            .await
            .is_none()
    );
    assert_eq!(trigger_status(&srv.http, event).await, 200);
}

#[tokio::test]
async fn rest_empty_batch_is_400() {
    let srv = spawn_server(Config::default()).await;
    assert_eq!(
        post_status(&srv.http, "batch_events", r#"{"batch":[]}"#).await,
        400
    );
}

#[tokio::test]
async fn rest_get_channel_default_is_occupied_only() {
    let srv = spawn_server(Config::default()).await;
    let (_est, mut ws) = connect_ws(&srv.ws).await;
    ws.send(Message::Text(
        r#"{"event":"pusher:subscribe","data":{"channel":"pub-info"}}"#.into(),
    ))
    .await
    .unwrap();
    assert_eq!(
        recv_json(&mut ws).await["event"],
        "pusher_internal:subscription_succeeded"
    );

    let path = format!("/apps/{APP_ID}/channels/pub-info");
    let qs = sign_query("GET", &path, &[]);
    let body: Value = reqwest::get(format!("{}{path}?{qs}", srv.http))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body["occupied"], true);
    assert!(body.get("subscription_count").is_none());
    assert!(body.get("user_count").is_none());

    let qs_info = sign_query("GET", &path, &[("info", "subscription_count".to_string())]);
    let body_info: Value = reqwest::get(format!("{}{path}?{qs_info}", srv.http))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(body_info["occupied"], true);
    assert_eq!(body_info["subscription_count"], 1);
}

fn signin_frame(socket_id: &str, user_id: &str) -> String {
    signin_with_data(socket_id, &json!({"id": user_id}).to_string())
}

fn signin_with_data(socket_id: &str, user_data: &str) -> String {
    let sig = rushsocket::auth::sign(SECRET, &format!("{socket_id}::user::{user_data}"));
    serde_json::json!({
        "event": "pusher:signin",
        "data": { "auth": format!("{KEY}:{sig}"), "user_data": user_data }
    })
    .to_string()
}

#[tokio::test]
async fn terminate_sends_error_and_close_to_signed_in_socket() {
    let srv = spawn_server(Config::default()).await;
    let (est, mut ws) = connect_ws(&srv.ws).await;
    ws.send(Message::Text(
        signin_frame(&socket_id_from_established(&est), "alice").into(),
    ))
    .await
    .unwrap();
    assert_eq!(recv_json(&mut ws).await["event"], "pusher:signin_success");
    assert_eq!(
        post_status(&srv.http, "users/alice/terminate_connections", "{}").await,
        200
    );
    assert_error_and_close(&mut ws, 4009).await;
}

#[tokio::test]
async fn signin_removes_previous_user_mapping_when_id_changes() {
    let srv = spawn_server(Config::default()).await;
    let (est, mut ws) = connect_ws(&srv.ws).await;
    let socket_id = socket_id_from_established(&est);

    let adapter = &srv.state.adapter;
    for user in ["user-a", "user-a", "user-b"] {
        ws.send(Message::text(signin_frame(&socket_id, user)))
            .await
            .unwrap();
        assert_eq!(recv_json(&mut ws).await["event"], "pusher:signin_success");
        assert_eq!(adapter.get_sockets_for_user(APP_ID, user).await.len(), 1);
    }
    assert!(
        adapter
            .get_sockets_for_user(APP_ID, "user-a")
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn rejected_signin_preserves_the_existing_session() {
    let srv = spawn_server(Config::default()).await;
    let (est, mut ws) = connect_ws(&srv.ws).await;
    let socket_id = socket_id_from_established(&est);
    ws.send(Message::text(signin_frame(&socket_id, "alice")))
        .await
        .unwrap();
    assert_eq!(recv_json(&mut ws).await["event"], "pusher:signin_success");

    for (frame, reason) in [
        (
            signin_frame("different-socket", "bob"),
            "Signin authentication failed",
        ),
        (signin_with_data(&socket_id, "{"), "Invalid user_data JSON"),
        (
            signin_with_data(&socket_id, "{}"),
            "user_data must contain id",
        ),
    ] {
        ws.send(Message::text(frame)).await.unwrap();
        let msg = recv_json(&mut ws).await;
        assert_eq!(msg["event"], "pusher:error");
        let data: Value = serde_json::from_str(msg["data"].as_str().unwrap()).unwrap();
        assert_eq!(data, json!({"message": reason, "code": 4009}));
    }

    let adapter = &srv.state.adapter;
    assert!(adapter.get_sockets_for_user(APP_ID, "bob").await.is_empty());
    let active = adapter.get_sockets_for_user(APP_ID, "alice").await;
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].socket_id.as_ref(), socket_id);
}

async fn trigger(base: &str, body: &str) {
    let status = trigger_status(base, body).await;
    assert_eq!(status, 200, "trigger {body}");
}

async fn trigger_status(base: &str, body: &str) -> u16 {
    post_status(base, "events", body).await
}

async fn post_status(base: &str, route: &str, body: &str) -> u16 {
    post(base, route, body, &[]).await.status().as_u16()
}

async fn post(base: &str, route: &str, body: &str, extra: &[(&str, String)]) -> reqwest::Response {
    let path = format!("/apps/{APP_ID}/{route}");
    let md5 = rushsocket::http::auth::body_md5(body.as_bytes());
    let mut params = extra.to_vec();
    params.push(("body_md5", md5));
    let qs = sign_query("POST", &path, &params);
    reqwest::Client::new()
        .post(format!("{base}{path}?{qs}"))
        .header("content-type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn api_routes_share_capacity_while_health_remains_available() {
    use axum::body::{Body, Bytes};
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    let cfg = Config {
        max_concurrent_http_requests: 1,
        ..Config::default()
    };
    let (app, _) = build_app(cfg).await.unwrap();
    let (reading_tx, reading_rx) = tokio::sync::oneshot::channel();
    let (finish_tx, finish_rx) = tokio::sync::oneshot::channel();
    let body = Body::from_stream(futures_util::stream::once(async move {
        reading_tx.send(()).unwrap();
        finish_rx.await.unwrap();
        Ok::<_, std::io::Error>(Bytes::from_static(b"{}"))
    }));
    let post = Request::post(format!("/apps/{APP_ID}/events"))
        .body(body)
        .unwrap();
    let pending = tokio::spawn(app.clone().oneshot(post));
    tokio::time::timeout(Duration::from_secs(3), reading_rx)
        .await
        .unwrap()
        .unwrap();

    let get = |path: &str| Request::get(path).body(Body::empty()).unwrap();
    let result = app
        .clone()
        .oneshot(get(&format!("/apps/{APP_ID}/channels")))
        .await
        .unwrap();
    assert_eq!(result.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        app.clone().oneshot(get("/ready")).await.unwrap().status(),
        StatusCode::OK
    );
    finish_tx.send(()).unwrap();
    pending.await.unwrap().unwrap();
    assert_eq!(
        app.oneshot(get(&format!("/apps/{APP_ID}/channels")))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn api_metrics_count_reads_errors_and_chunked_posts_once() {
    use std::sync::atomic::Ordering::Relaxed;
    let srv = spawn_server(Config::default()).await;
    let client = reqwest::Client::new();
    let path = format!("/apps/{APP_ID}/channels");
    let qs = sign_query("GET", &path, &[]);
    let read = client
        .get(format!("{}{path}?{qs}", srv.http))
        .send()
        .await
        .unwrap();
    assert_eq!(read.status(), 200);
    let mut bytes_out = read.bytes().await.unwrap().len();

    let denied = client
        .get(format!("{}{path}", srv.http))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 401);
    bytes_out += denied.bytes().await.unwrap().len();

    let path = format!("/apps/{APP_ID}/events");
    let body = r#"{"name":"ping","channel":"room","data":"one"}"#;
    let md5 = rushsocket::http::auth::body_md5(body.as_bytes());
    let qs = sign_query("POST", &path, &[("body_md5", md5)]);
    let stream = futures_util::stream::iter(body.as_bytes().chunks(9).map(Ok::<_, std::io::Error>));
    let post = client
        .post(format!("{}{path}?{qs}", srv.http))
        .body(reqwest::Body::wrap_stream(stream))
        .send()
        .await
        .unwrap();
    assert_eq!(post.status(), 200);
    bytes_out += post.bytes().await.unwrap().len();
    let health = client
        .get(format!("{}/ready", srv.http))
        .send()
        .await
        .unwrap();
    assert_eq!(health.status(), 200);

    let metrics = &srv.state.metrics;
    assert_eq!(metrics.http_calls.load(Relaxed), 3);
    assert_eq!(metrics.http_bytes_received.load(Relaxed), body.len() as u64);
    assert_eq!(metrics.http_bytes_sent.load(Relaxed), bytes_out as u64);
}

#[tokio::test]
async fn rest_auth_errors_hide_app_state_and_validation_details() {
    let mut config = Config::default();
    let mut disabled = config.apps[0].clone();
    disabled.id = "disabled".into();
    disabled.key = "disabled-key".into();
    disabled.enabled = false;
    config.apps.push(disabled);
    let srv = spawn_server(config).await;
    let client = reqwest::Client::new();
    for id in [APP_ID, "disabled", "unknown"] {
        let path = format!("/apps/{id}/channels");
        let mut invalid = sign_query("GET", &path, &[]);
        invalid.push('0');
        for query in ["", "auth_signature=missing", &invalid] {
            let response = client
                .get(format!("{}{path}?{query}", srv.http))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 401);
            assert_eq!(
                response.json::<Value>().await.unwrap(),
                json!({"error":"Authentication failed"})
            );
        }
    }
    let path = format!("/apps/{APP_ID}/events");
    let qs = sign_query("POST", &path, &[]);
    let response = client
        .post(format!("{}{path}?{qs}", srv.http))
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":"Authentication failed"})
    );
}

#[tokio::test]
async fn failed_auth_throttle_uses_the_peer_across_routes_and_keeps_health_available() {
    use axum::body::Body;
    use axum::extract::ConnectInfo;
    use axum::http::Request;
    use std::net::SocketAddr;
    use std::sync::atomic::Ordering::Relaxed;
    use tower::ServiceExt;

    let (app, state) = build_app(Config {
        max_http_auth_failures_per_minute: 2,
        ..Default::default()
    })
    .await
    .unwrap();
    let request = |ip: u8, port: u16, method: &str, path: &str| {
        let peer = SocketAddr::from(([192, 0, 2, ip], port));
        let req = Request::builder()
            .method(method)
            .uri(path)
            .extension(ConnectInfo(peer))
            .header("x-forwarded-for", format!("192.0.2.{port}"))
            .body(Body::empty())
            .unwrap();
        app.clone().oneshot(req)
    };
    let path = format!("/apps/{APP_ID}/channels");
    let signed = format!("{path}?{}", sign_query("GET", &path, &[]));
    assert_eq!(request(1, 1, "GET", &path).await.unwrap().status(), 401);
    assert_eq!(request(1, 2, "GET", &signed).await.unwrap().status(), 200);
    assert_eq!(
        request(1, 3, "POST", "/apps/missing/events")
            .await
            .unwrap()
            .status(),
        401
    );
    let blocked = request(1, 4, "GET", &path).await.unwrap();
    assert_eq!(blocked.status(), 429);
    assert!(blocked.headers().contains_key("retry-after"));
    assert_eq!(request(1, 5, "GET", "/ready").await.unwrap().status(), 200);
    assert_eq!(request(2, 6, "GET", &signed).await.unwrap().status(), 200);
    assert_eq!(state.metrics.http_auth_failures.load(Relaxed), 2);
    assert_eq!(state.metrics.http_auth_throttled.load(Relaxed), 1);
    assert_eq!(state.metrics.http_calls.load(Relaxed), 5);
}

#[tokio::test]
async fn cors_defaults_closed_and_only_allows_exact_configured_origins() {
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    let origin = "https://console.example.org";
    let (default, _) = build_app(Config::default()).await.unwrap();
    let (allowed, _) = build_app(Config {
        api_cors_origins: vec![origin.into()],
        ..Default::default()
    })
    .await
    .unwrap();
    for method in ["GET", "OPTIONS"] {
        for (router, site, expect) in [
            (&default, origin, None),
            (&allowed, origin, Some(origin)),
            (&allowed, "https://console.example.org.example.net", None),
            (&allowed, "null", None),
        ] {
            let req = Request::builder()
                .method(method)
                .uri(format!("/apps/{APP_ID}/channels"))
                .header("origin", site)
                .header("access-control-request-method", "GET")
                .body(Body::empty())
                .unwrap();
            let response = router.clone().oneshot(req).await.unwrap();
            if method == "GET" {
                assert_eq!(response.status(), 401);
            }
            assert_eq!(
                response
                    .headers()
                    .get("access-control-allow-origin")
                    .map(|v| v.to_str().unwrap()),
                expect
            );
        }
    }
}

#[tokio::test]
async fn private_api_serves_signed_requests_and_shares_websocket_state() -> anyhow::Result<()> {
    use std::time::Duration;
    use tokio::time::{sleep, timeout};
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let public = listener.local_addr()?;
    let private = TcpListener::bind("127.0.0.1:0").await?.local_addr()?;
    drop(listener);
    let config = Config {
        port: public.port(),
        api_listen: Some(private),
        metrics_enabled: false,
        ..Default::default()
    };
    let server = tokio::spawn(rushsocket::server::run(config));
    timeout(Duration::from_secs(5), async {
        while tokio::net::TcpStream::connect(private).await.is_err() {
            assert!(!server.is_finished());
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    let http = format!("http://{private}");
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()?;
    for path in [
        "/",
        "/ready",
        "/accept-traffic",
        "/apps/rushsocket-id/channels",
    ] {
        assert_eq!(
            client
                .get(format!("http://{public}{path}"))
                .send()
                .await?
                .status(),
            404
        );
    }
    assert_eq!(
        client.get(format!("{http}/ready")).send().await?.status(),
        200
    );
    assert_eq!(
        client
            .get(format!("{http}/app/{KEY}"))
            .send()
            .await?
            .status(),
        404
    );
    let (_, mut ws) = connect_ws(&format!("ws://{public}/app/{KEY}")).await;
    ws.send(Message::text(
        r#"{"event":"pusher:subscribe","data":{"channel":"example"}}"#,
    ))
    .await?;
    assert_eq!(
        recv_json(&mut ws).await["event"],
        "pusher_internal:subscription_succeeded"
    );
    let body = r#"{"name":"test","channel":"example","data":"message"}"#;
    assert_eq!(trigger_status(&format!("http://{public}"), body).await, 404);
    trigger(&http, body).await;
    assert_eq!(recv_json(&mut ws).await["data"], "message");
    server.abort();
    assert!(server.await.unwrap_err().is_cancelled());
    Ok(())
}
