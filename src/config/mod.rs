use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AppConfig {
    pub id: String,
    pub key: String,
    pub secret: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_client_event_mode")]
    pub client_event_mode: String,
    #[serde(default = "default_true")]
    pub enable_user_authentication: bool,
    #[serde(default = "unlimited")]
    pub max_connections: i64,
    #[serde(default = "unlimited")]
    pub max_backend_events_per_sec: i64,
    #[serde(default = "unlimited")]
    pub max_client_events_per_sec: i64,
    #[serde(default = "unlimited")]
    pub max_read_req_per_sec: i64,
    #[serde(default = "default_max_presence_members_per_channel")]
    pub max_presence_members_per_channel: i64,
    #[serde(default = "default_max_presence_member_size_in_kb")]
    pub max_presence_member_size_in_kb: usize,
    #[serde(default = "default_max_channel_name_length")]
    pub max_channel_name_length: usize,
    #[serde(default = "default_max_event_channels_at_once")]
    pub max_event_channels_at_once: i64,
    #[serde(default = "default_max_event_name_length")]
    pub max_event_name_length: usize,
    #[serde(default = "default_max_event_payload_in_kb")]
    pub max_event_payload_in_kb: usize,
    #[serde(default = "default_max_event_batch_size")]
    pub max_event_batch_size: i64,
    #[serde(default = "default_true")]
    pub enable_cache_channels: bool,
    #[serde(default)]
    pub allowed_origins: Vec<String>,
    #[serde(default = "default_max_message_size_in_kb")]
    pub max_message_size_in_kb: usize,
    #[serde(default)]
    pub webhook_url: Option<String>,
    #[serde(default = "default_webhook_batch_ms")]
    pub webhook_batch_ms: u64,
    #[serde(default)]
    pub enable_subscription_count_webhook: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default = "Config::file_defaults", deny_unknown_fields)]
pub struct Config {
    pub host: String,
    pub port: u16,
    /// When set, only this private listener serves HTTP API and health routes.
    pub api_listen: Option<std::net::SocketAddr>,
    /// Exact browser origins permitted to read REST responses. Empty disables CORS.
    pub api_cors_origins: Vec<String>,
    /// Failed REST authentications per TCP peer. Zero disables throttling.
    pub max_http_auth_failures_per_minute: u32,
    pub metrics_port: u16,
    pub metrics_enabled: bool,

    pub ssl: SslConfig,

    pub activity_timeout: u64,
    pub server_ping_interval: u64,
    pub server_pong_timeout: u64,
    pub shutdown_grace_period: u64,

    pub apps: Vec<AppConfig>,

    pub adapter: String,

    pub redis: RedisConfig,

    pub mode: String,

    pub debug: bool,

    pub memory_threshold_percent: f64,

    pub cache_ttl: u64,

    /// Server-level ceiling for /events POST body size (KB).
    pub max_http_event_body_kb: usize,

    /// Server-level ceiling for /batch_events POST body size (KB).
    pub max_http_batch_body_kb: usize,

    /// Max concurrent API requests (0 = unlimited). Health routes are never limited.
    pub max_concurrent_http_requests: usize,

    /// Seconds to wait for WS connections to drain after SIGTERM, before stopping HTTP.
    pub shutdown_drain_period: u64,

    /// Max |now - auth_timestamp| in seconds for REST HMAC (Pusher default 600).
    pub auth_timestamp_grace_secs: u64,

    /// Bind address for the metrics listener. Defaults to loopback.
    pub metrics_host: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SslConfig {
    pub enabled: bool,
    pub cert_path: Option<String>,
    pub key_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct RedisConfig {
    pub url: String,
    pub prefix: String,
    pub request_timeout: u64,
}

impl Default for RedisConfig {
    fn default() -> Self {
        Self {
            url: "redis://127.0.0.1:6379".to_string(),
            prefix: "rushsocket".to_string(),
            request_timeout: 5000,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            apps: vec![AppConfig::default()],
            ..Self::file_defaults()
        }
    }
}

impl Config {
    // Only the no-file development config gets a built-in app.
    fn file_defaults() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 6001,
            api_listen: None,
            api_cors_origins: Vec::new(),
            max_http_auth_failures_per_minute: 30,
            metrics_port: 9100,
            metrics_enabled: true,
            ssl: SslConfig::default(),
            activity_timeout: 120,
            server_ping_interval: 60,
            server_pong_timeout: 15,
            shutdown_grace_period: 6,
            apps: Vec::new(),
            adapter: "local".to_string(),
            redis: RedisConfig::default(),
            mode: "full".to_string(),
            debug: false,
            memory_threshold_percent: 90.0,
            cache_ttl: 3600,
            max_http_event_body_kb: 64,
            max_http_batch_body_kb: 1280,
            max_concurrent_http_requests: 256,
            shutdown_drain_period: 10,
            auth_timestamp_grace_secs: 600,
            metrics_host: "127.0.0.1".to_string(),
        }
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            id: "rushsocket-id".to_string(),
            key: "rushsocket-key".to_string(),
            secret: "rushsocket-secret".to_string(),
            enabled: true,
            client_event_mode: default_client_event_mode(),
            enable_user_authentication: true,
            max_connections: unlimited(),
            max_backend_events_per_sec: unlimited(),
            max_client_events_per_sec: unlimited(),
            max_read_req_per_sec: unlimited(),
            max_presence_members_per_channel: default_max_presence_members_per_channel(),
            max_presence_member_size_in_kb: default_max_presence_member_size_in_kb(),
            max_channel_name_length: default_max_channel_name_length(),
            max_event_channels_at_once: default_max_event_channels_at_once(),
            max_event_name_length: default_max_event_name_length(),
            max_event_payload_in_kb: default_max_event_payload_in_kb(),
            max_event_batch_size: default_max_event_batch_size(),
            enable_cache_channels: true,
            allowed_origins: vec![],
            max_message_size_in_kb: default_max_message_size_in_kb(),
            webhook_url: None,
            webhook_batch_ms: default_webhook_batch_ms(),
            enable_subscription_count_webhook: false,
        }
    }
}

fn default_client_event_mode() -> String {
    "all".to_string()
}
fn default_max_message_size_in_kb() -> usize {
    40
}
fn default_true() -> bool {
    true
}
fn unlimited() -> i64 {
    -1
}
fn default_max_presence_members_per_channel() -> i64 {
    200
}
fn default_max_presence_member_size_in_kb() -> usize {
    2
}
fn default_max_channel_name_length() -> usize {
    256
}
fn default_max_event_channels_at_once() -> i64 {
    200
}
fn default_max_event_name_length() -> usize {
    256
}
fn default_max_event_payload_in_kb() -> usize {
    32
}
fn default_max_event_batch_size() -> i64 {
    20
}
fn default_webhook_batch_ms() -> u64 {
    1000
}

/// Convert an i64 limit to usize. Negative values mean unlimited (usize::MAX).
pub fn limit_to_usize(v: i64) -> usize {
    if v < 0 { usize::MAX } else { v as usize }
}

impl Config {
    pub fn load(path: &str) -> Result<Self, config::ConfigError> {
        use config::{ConfigError, File, FileFormat, Source, Value, ValueKind};

        // Serde can deserialize structs positionally from arrays. Require named
        // TOML tables for credentials and settings, and let serde check the keys.
        let root = File::new(path, FileFormat::Toml).collect()?;
        for name in ["ssl", "redis"] {
            if let Some(value) = root.get(name)
                && !matches!(value.kind, ValueKind::Table(_))
            {
                return Err(ConfigError::Message(format!("{name} must be a table")));
            }
        }
        if let Some(apps) = root.get("apps") {
            let ValueKind::Array(entries) = &apps.kind else {
                return Err(ConfigError::Message("apps must be an array".into()));
            };
            for (i, app) in entries.iter().enumerate() {
                if !matches!(app.kind, ValueKind::Table(_)) {
                    return Err(ConfigError::Message(format!("apps[{i}] must be a table")));
                }
            }
        }
        let parsed: Self = Value::new(None, ValueKind::Table(root)).try_deserialize()?;
        parsed.validate().map_err(ConfigError::Message)?;
        Ok(parsed)
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Some(addr) = self.api_listen {
            let private = match addr.ip().to_canonical() {
                std::net::IpAddr::V4(ip) => ip.is_loopback() || ip.is_private(),
                std::net::IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
            };
            if !private || addr.port() == 0 {
                return Err(
                    "api_listen requires a loopback or private IP and a nonzero port".into(),
                );
            }
        }
        for origin in &self.api_cors_origins {
            if origin.contains('*')
                || !reqwest::Url::parse(origin).is_ok_and(|url| {
                    matches!(url.scheme(), "http" | "https")
                        && url.origin().ascii_serialization() == *origin
                })
            {
                return Err(
                    "api_cors_origins requires exact HTTP(S) origins without paths or wildcards"
                        .into(),
                );
            }
        }
        if self.max_concurrent_http_requests > tokio::sync::Semaphore::MAX_PERMITS {
            return Err("max_concurrent_http_requests exceeds the runtime semaphore limit".into());
        }
        if self.server_ping_interval == 0 || self.server_pong_timeout == 0 {
            return Err("server_ping_interval and server_pong_timeout must be positive".into());
        }
        if self.activity_timeout > u32::MAX as u64 {
            return Err("activity_timeout exceeds the WebSocket handshake field size".into());
        }
        let now = std::time::Instant::now();
        for (name, seconds) in [
            ("server_ping_interval", self.server_ping_interval),
            ("server_pong_timeout", self.server_pong_timeout),
            ("shutdown_drain_period", self.shutdown_drain_period),
            ("shutdown_grace_period", self.shutdown_grace_period),
            ("cache_ttl", self.cache_ttl),
        ] {
            if now
                .checked_add(std::time::Duration::from_secs(seconds))
                .is_none()
            {
                return Err(format!("{name} is too large to schedule"));
            }
        }
        if self.adapter == "redis" && self.redis.request_timeout == 0 {
            return Err("redis.request_timeout must be positive".into());
        }
        match self.adapter.as_str() {
            "local" | "redis" => {}
            other => {
                return Err(format!(
                    "unknown adapter '{other}'; expected local or redis"
                ));
            }
        }
        if self.apps.is_empty() {
            return Err("config has no [[apps]] entries".into());
        }
        let mut ids = std::collections::HashSet::with_capacity(self.apps.len());
        let mut keys = std::collections::HashSet::with_capacity(self.apps.len());
        for app in &self.apps {
            if app.secret.trim().is_empty() {
                return Err("app secret must not be empty".into());
            }
            match app.client_event_mode.as_str() {
                "all" | "members" | "none" => {}
                other => {
                    return Err(format!(
                        "unknown client_event_mode '{other}' for app {}",
                        app.id
                    ));
                }
            }
            if app.webhook_batch_ms == 0 {
                return Err(format!("webhook_batch_ms must be >= 1 for app {}", app.id));
            }
            if !ids.insert(&app.id) {
                return Err(format!("duplicate app id '{}'", app.id));
            }
            if !keys.insert(&app.key) {
                return Err(format!("duplicate app key '{}'", app.key));
            }
        }
        if self.ssl.enabled
            && (self.ssl.cert_path.as_ref().is_none_or(String::is_empty)
                || self.ssl.key_path.as_ref().is_none_or(String::is_empty))
        {
            return Err("ssl.enabled requires cert_path and key_path".into());
        }
        if self.metrics_host.parse::<std::net::IpAddr>().is_err() {
            return Err(format!(
                "invalid metrics_host '{}': use an IP literal (e.g. 127.0.0.1), not a hostname",
                self.metrics_host
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_api_listener_and_origins() {
        for listen in [
            "0.0.0.0:6002",
            "[::]:6002",
            "192.0.2.10:6002",
            "127.0.0.1:0",
        ] {
            let cfg = Config {
                api_listen: Some(listen.parse().unwrap()),
                ..Default::default()
            };
            assert!(cfg.validate().is_err(), "{listen}");
        }
        for listen in [
            "127.0.0.1:6002",
            "[::1]:6002",
            "10.2.3.4:6002",
            "[fd00::1]:6002",
        ] {
            let cfg = Config {
                api_listen: Some(listen.parse().unwrap()),
                ..Default::default()
            };
            cfg.validate().unwrap();
        }
        for origin in [
            "*",
            "null",
            "https://*.example.org",
            "https://example.org/path",
            "http://user@host",
            "file:///",
        ] {
            let cfg = Config {
                api_cors_origins: vec![origin.into()],
                ..Default::default()
            };
            assert!(cfg.validate().is_err(), "{origin}");
        }
        let mut cfg = Config::default();
        cfg.apps[0].secret = " ".into();
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn load_private_api_settings() {
        let cfg = load_text(
            r#"
api_listen = "127.0.0.1:6002"
api_cors_origins = ["https://example.org", "http://localhost:8000"]
max_http_auth_failures_per_minute = 15
[[apps]]
id = "fixture"
key = "fixture-key"
secret = "fixture-secret"
"#,
        )
        .unwrap();
        assert_eq!(cfg.api_listen, Some("127.0.0.1:6002".parse().unwrap()));
        assert_eq!(cfg.api_cors_origins.len(), 2);
        assert_eq!(cfg.max_http_auth_failures_per_minute, 15);
    }

    #[test]
    fn validate_rejects_timer_overflow() {
        let cfg = Config {
            activity_timeout: u32::MAX as u64 + 1,
            ..Default::default()
        };
        assert!(cfg.validate().unwrap_err().contains("activity_timeout"));
        let cfg = Config {
            cache_ttl: u64::MAX,
            ..Default::default()
        };
        assert!(cfg.validate().unwrap_err().contains("cache_ttl"));
    }

    #[test]
    fn validate_rejects_unknown_adapter() {
        let c = Config {
            adapter: "Redis".into(),
            ..Default::default()
        };
        assert!(c.validate().is_err());
        let c = Config {
            adapter: "local".into(),
            ..Default::default()
        };
        assert!(c.validate().is_ok());
    }

    #[test]
    fn validate_rejects_unknown_client_event_mode() {
        let mut c = Config::default();
        c.apps[0].client_event_mode = "All".into();
        assert!(c.validate().is_err());
    }

    #[test]
    fn validate_rejects_duplicate_app_id() {
        let mut c = Config::default();
        c.apps.push(c.apps[0].clone());
        c.apps[1].key = "other-key".into();
        assert!(c.validate().is_err());
    }

    #[test]
    fn validate_rejects_duplicate_app_key() {
        let mut c = Config::default();
        c.apps.push(AppConfig {
            id: "other-id".into(),
            ..Default::default()
        });
        assert!(c.validate().is_err());
    }

    #[test]
    fn validate_rejects_empty_apps() {
        let mut c = Config::default();
        c.apps.clear();
        assert!(c.validate().is_err());
    }

    #[test]
    fn validate_rejects_localhost_metrics_host() {
        let c = Config {
            metrics_host: "localhost".into(),
            ..Default::default()
        };
        let err = c.validate().unwrap_err();
        assert!(err.contains("metrics_host"), "{err}");
    }

    #[test]
    fn validate_rejects_zero_webhook_batch_ms() {
        let mut c = Config::default();
        c.apps[0].webhook_batch_ms = 0;
        let err = c.validate().unwrap_err();
        assert!(err.contains("webhook_batch_ms"), "{err}");
    }

    #[test]
    fn validate_rejects_ssl_enabled_without_paths() {
        let mut c = Config::default();
        c.ssl.enabled = true;
        assert!(c.validate().is_err());
        c.ssl.cert_path = Some("cert.pem".into());
        c.ssl.key_path = Some("key.pem".into());
        assert!(c.validate().is_ok());
    }

    fn load_text(text: &str) -> Result<Config, config::ConfigError> {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("server.toml"), text).unwrap();
        // Exercise the same extension search as --config server.
        Config::load(dir.path().join("server").to_str().unwrap())
    }

    const APP: &str = "[[apps]]\nid = 'a'\nkey = 'k'\nsecret = 's'\n";

    #[test]
    fn load_rejects_unknown_fields_at_every_level() {
        for (prefix, suffix, typo) in [
            ("porrt = 6001\n", "", "porrt"),
            ("[ssl]\nenable = true\n", "", "enable"),
            ("[redis]\npreffix = 'x'\n", "", "preffix"),
            ("", "max_connection = 10\n", "max_connection"),
        ] {
            let err = load_text(&format!("{prefix}{APP}{suffix}")).unwrap_err();
            assert!(err.to_string().contains(typo), "{err}");
        }
    }

    #[test]
    fn files_require_explicit_apps_and_named_fields() {
        for invalid in [
            "",
            "apps = []",
            "[[apps]]\nid = 'a'\nkey = 'k'",
            "apps = [['a', 'k', 's']]",
            "[apps]\nid = 'a'\nkey = 'k'\nsecret = 's'",
        ] {
            assert!(load_text(invalid).is_err(), "{invalid}");
        }
        for setting in ["ssl = [false]", "redis = ['redis://localhost']"] {
            assert!(load_text(&format!("{setting}\n{APP}")).is_err());
        }
    }

    #[test]
    fn file_defaults_match_development_settings_except_credentials() {
        let cfg = load_text(APP).unwrap();
        let mut expected = Config::default();
        expected.apps[0].id = "a".into();
        expected.apps[0].key = "k".into();
        expected.apps[0].secret = "s".into();
        assert_eq!(
            serde_json::to_value(cfg).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
        for path in ["config/default.toml", "config/pusher-compat.toml"] {
            Config::load(path).unwrap();
        }
    }

    #[test]
    fn default_host_is_loopback() {
        let c = Config::default();
        assert_eq!(c.host, "127.0.0.1");
        assert_eq!(c.metrics_host, "127.0.0.1");
        assert_eq!(c.apps[0].client_event_mode, "all");
    }
}
