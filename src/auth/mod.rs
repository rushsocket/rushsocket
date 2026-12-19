use std::collections::BTreeMap;

use hmac::{Hmac, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

fn new_mac(secret: &str) -> HmacSha256 {
    HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length")
}

fn verify_mac(mac: HmacSha256, signature: &str) -> bool {
    // Compare the exact lowercase wire representation without allocating a String.
    let mut expected = [0; 64];
    hex::encode_to_slice(mac.finalize().into_bytes(), &mut expected).expect("SHA-256 hex length");
    expected.as_slice().ct_eq(signature.as_bytes()).into()
}

fn signature<'a>(auth: &'a str, key: &str) -> Option<&'a str> {
    auth.strip_prefix(key)?.strip_prefix(':')
}

/// Sign a message with HMAC-SHA256 and return hex-encoded signature.
pub fn sign(secret: &str, message: &str) -> String {
    let mut mac = new_mac(secret);
    mac.update(message.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

/// Verify a channel subscription auth token.
/// Expected format: `"{app_key}:{signature}"`.
/// The signed string is `"{socket_id}:{channel}"` (or with channel_data for presence).
pub fn verify_channel_auth(
    app_key: &str,
    app_secret: &str,
    socket_id: &str,
    channel: &str,
    channel_data: Option<&str>,
    auth: &str,
) -> bool {
    let Some(signature) = signature(auth, app_key) else {
        return false;
    };
    let mut mac = new_mac(app_secret);
    mac.update(socket_id.as_bytes());
    mac.update(b":");
    mac.update(channel.as_bytes());
    if let Some(data) = channel_data {
        mac.update(b":");
        mac.update(data.as_bytes());
    }
    verify_mac(mac, signature)
}

/// Verify a user signin auth token.
/// The signed string is `"{socket_id}::user::{user_data}"`.
pub fn verify_signin_auth(
    app_key: &str,
    app_secret: &str,
    socket_id: &str,
    user_data: &str,
    auth: &str,
) -> bool {
    let Some(signature) = signature(auth, app_key) else {
        return false;
    };
    let mut mac = new_mac(app_secret);
    mac.update(socket_id.as_bytes());
    mac.update(b"::user::");
    mac.update(user_data.as_bytes());
    verify_mac(mac, signature)
}

fn http_mac(secret: &str, method: &str, path: &str) -> HmacSha256 {
    let mut mac = new_mac(secret);
    mac.update(method.as_bytes());
    mac.update(b"\n");
    mac.update(path.as_bytes());
    mac.update(b"\n");
    mac
}

/// Sign an HTTP API request using Pusher's signature scheme.
pub fn sign_http_request(secret: &str, method: &str, path: &str, query_params: &str) -> String {
    let mut mac = http_mac(secret, method, path);
    mac.update(query_params.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

/// Stream the sorted, decoded query into the MAC without allocating a string per field.
pub fn verify_http_signature(
    secret: &str,
    method: &str,
    path: &str,
    query_params: &BTreeMap<String, String>,
    auth_signature: &str,
) -> bool {
    let mut mac = http_mac(secret, method, path);
    let fields = query_params
        .iter()
        .filter(|(key, _)| *key != "auth_signature");
    for (index, (key, value)) in fields.enumerate() {
        if index != 0 {
            mac.update(b"&");
        }
        mac.update(key.as_bytes());
        mac.update(b"=");
        mac.update(value.as_bytes());
    }
    verify_mac(mac, auth_signature)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sign_deterministic() {
        let sig1 = sign("secret", "hello");
        let sig2 = sign("secret", "hello");
        assert_eq!(sig1, sig2);
    }

    #[test]
    fn test_sign_different_messages() {
        let sig1 = sign("secret", "hello");
        let sig2 = sign("secret", "world");
        assert_ne!(sig1, sig2);
    }

    #[test]
    fn test_sign_different_secrets() {
        let sig1 = sign("secret1", "hello");
        let sig2 = sign("secret2", "hello");
        assert_ne!(sig1, sig2);
    }

    #[test]
    fn test_sign_produces_hex() {
        let sig = sign("secret", "hello");
        assert!(sig.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(sig.len(), 64); // SHA-256 = 32 bytes = 64 hex chars
    }

    #[test]
    fn test_verify_channel_auth_public() {
        let secret = "app-secret";
        let key = "app-key";
        let socket_id = "123.456";
        let channel = "private-chat";

        let string_to_sign = format!("{}:{}", socket_id, channel);
        let sig = sign(secret, &string_to_sign);
        let auth = format!("{}:{}", key, sig);

        assert!(verify_channel_auth(
            key, secret, socket_id, channel, None, &auth
        ));
    }

    #[test]
    fn test_verify_channel_auth_with_channel_data() {
        let secret = "app-secret";
        let key = "app-key";
        let socket_id = "123.456";
        let channel = "presence-room";
        let channel_data = r#"{"user_id":"1","user_info":{}}"#;

        let string_to_sign = format!("{}:{}:{}", socket_id, channel, channel_data);
        let sig = sign(secret, &string_to_sign);
        let auth = format!("{}:{}", key, sig);

        assert!(verify_channel_auth(
            key,
            secret,
            socket_id,
            channel,
            Some(channel_data),
            &auth
        ));
    }

    #[test]
    fn test_verify_channel_auth_wrong_signature() {
        assert!(!verify_channel_auth(
            "app-key",
            "app-secret",
            "123.456",
            "private-chat",
            None,
            "app-key:wrong_signature"
        ));
    }

    #[test]
    fn test_verify_channel_auth_wrong_key_prefix() {
        let sig = sign("app-secret", "123.456:private-chat");
        let auth = format!("wrong-key:{}", sig);
        assert!(!verify_channel_auth(
            "app-key",
            "app-secret",
            "123.456",
            "private-chat",
            None,
            &auth
        ));
    }

    #[test]
    fn test_verify_signin_auth() {
        let secret = "app-secret";
        let key = "app-key";
        let socket_id = "123.456";
        let user_data = r#"{"id":"user1","name":"Test"}"#;

        let string_to_sign = format!("{}::user::{}", socket_id, user_data);
        let sig = sign(secret, &string_to_sign);
        let auth = format!("{}:{}", key, sig);

        assert!(verify_signin_auth(key, secret, socket_id, user_data, &auth));
    }

    #[test]
    fn test_verify_signin_auth_wrong_sig() {
        assert!(!verify_signin_auth(
            "app-key",
            "app-secret",
            "123.456",
            r#"{"id":"user1"}"#,
            "app-key:bad_signature"
        ));
    }

    #[test]
    fn test_sign_http_request() {
        let sig = sign_http_request(
            "secret",
            "POST",
            "/apps/123/events",
            "auth_key=key&auth_timestamp=1234",
        );
        assert_eq!(sig.len(), 64);
        // Verify it matches signing the concatenated string
        let expected = sign(
            "secret",
            "POST\n/apps/123/events\nauth_key=key&auth_timestamp=1234",
        );
        assert_eq!(sig, expected);
    }
}
