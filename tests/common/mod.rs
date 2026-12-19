//! Shared local test server and Pusher wire helpers.
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Once};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use rushsocket::config::Config;
use rushsocket::server::build_app;
use rushsocket::state::AppState;
use serde_json::Value;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

pub type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

pub const SECRET: &str = "rushsocket-secret";
pub const KEY: &str = "rushsocket-key";
pub const APP_ID: &str = "rushsocket-id";

pub struct TestServer {
    pub http: String,
    pub ws: String,
    pub state: Arc<AppState>,
}

pub async fn spawn_server(cfg: Config) -> TestServer {
    static LOGGING: Once = Once::new();
    LOGGING.call_once(|| {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
            )
            .with_test_writer()
            .try_init();
    });
    let (app, state) = build_app(cfg).await.expect("build_app");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let service = app.into_make_service_with_connect_info::<SocketAddr>();
        axum::serve(listener, service).await.unwrap();
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        while !state.is_ready() {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .expect("test adapter readiness");
    TestServer {
        http: format!("http://{addr}"),
        ws: format!("ws://{addr}/app/{KEY}"),
        state,
    }
}

pub async fn recv_json_timeout(ws: &mut Ws, timeout: Duration) -> Value {
    let next = tokio::time::timeout(timeout, ws.next())
        .await
        .expect("recv timeout")
        .expect("stream closed")
        .expect("ws error");
    match next {
        Message::Text(t) => serde_json::from_str(&t).expect("json"),
        other => panic!("unexpected frame {other:?}"),
    }
}

pub fn socket_id_from_established(msg: &Value) -> String {
    let data = msg["data"].as_str().expect("double-encoded data");
    let inner: Value = serde_json::from_str(data).unwrap();
    inner["socket_id"].as_str().unwrap().to_string()
}

pub fn channel_auth(socket_id: &str, channel: &str, channel_data: Option<&str>) -> String {
    let msg = match channel_data {
        Some(d) => format!("{socket_id}:{channel}:{d}"),
        None => format!("{socket_id}:{channel}"),
    };
    let sig = rushsocket::auth::sign(SECRET, &msg);
    format!("{KEY}:{sig}")
}

pub fn sign_query(method: &str, path: &str, extra: &[(&str, String)]) -> String {
    let mut params = BTreeMap::new();
    params.insert("auth_key".to_string(), KEY.to_string());
    params.insert(
        "auth_timestamp".to_string(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            .to_string(),
    );
    params.insert("auth_version".to_string(), "1.0".to_string());
    for (k, v) in extra {
        params.insert((*k).to_string(), v.clone());
    }
    let qs: String = params
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");
    let sig = rushsocket::auth::sign_http_request(SECRET, method, path, &qs);
    format!("{qs}&auth_signature={sig}")
}
