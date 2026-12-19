/// Pusher protocol error/close codes (only values that are actually emitted).
pub const UNKNOWN_APP: u16 = 4001;
pub const APP_DISABLED: u16 = 4003;
pub const APP_OVER_CONNECTION_QUOTA: u16 = 4004;
pub const CONNECTION_UNAVAILABLE: u16 = 4009;
pub const SERVER_CLOSING: u16 = 4200;
pub const ACTIVITY_TIMEOUT: u16 = 4201;
