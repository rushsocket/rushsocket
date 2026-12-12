pub mod client_event;
pub mod ping_pong;
pub mod signin;
pub mod subscribe;
pub mod unsubscribe;

fn user_id(value: &serde_json::Value) -> Option<String> {
    value
        .as_str()
        .map(str::to_owned)
        .or_else(|| value.as_i64().map(|n| n.to_string()))
}
