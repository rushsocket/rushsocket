#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelKind {
    Public,
    Private,
    Presence,
    EncryptedPrivate,
    CachePublic,
    CachePrivate,
    CachePresence,
    CacheEncryptedPrivate,
}

impl ChannelKind {
    pub fn from_name(name: &str) -> Self {
        // Both "private-cache-room" and "cache-private-room" are supported.
        let (name, cached) = match name.strip_prefix("cache-") {
            Some(rest) => (rest, true),
            None => (name, false),
        };
        // Match the encrypted prefix before the shorter "private-" prefix.
        for (prefix, kind, cache_kind) in [
            (
                "private-encrypted-",
                Self::EncryptedPrivate,
                Self::CacheEncryptedPrivate,
            ),
            ("private-", Self::Private, Self::CachePrivate),
            ("presence-", Self::Presence, Self::CachePresence),
        ] {
            if let Some(rest) = name.strip_prefix(prefix) {
                return if cached || rest.starts_with("cache-") {
                    cache_kind
                } else {
                    kind
                };
            }
        }
        if cached {
            Self::CachePublic
        } else {
            Self::Public
        }
    }

    pub fn is_private(self) -> bool {
        matches!(
            self,
            Self::Private
                | Self::EncryptedPrivate
                | Self::CachePrivate
                | Self::CacheEncryptedPrivate
        )
    }

    pub fn is_presence(self) -> bool {
        matches!(self, Self::Presence | Self::CachePresence)
    }

    pub fn is_cache(self) -> bool {
        matches!(
            self,
            Self::CachePublic
                | Self::CachePrivate
                | Self::CachePresence
                | Self::CacheEncryptedPrivate
        )
    }

    pub fn requires_auth(self) -> bool {
        self.is_private() || self.is_presence()
    }

    /// Client events are allowed on private/presence (including cache variants), not public or encrypted.
    pub fn allows_client_events(self) -> bool {
        matches!(
            self,
            Self::Private | Self::CachePrivate | Self::Presence | Self::CachePresence
        )
    }
}

pub fn is_valid_channel_name(name: &str) -> bool {
    let body = name.strip_prefix('#').unwrap_or(name);
    name.len() <= 200
        && !body.is_empty()
        && body.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'=' | b'@' | b',' | b'.' | b';')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_channel_kind_public() {
        assert_eq!(ChannelKind::from_name("my-channel"), ChannelKind::Public);
        assert_eq!(ChannelKind::from_name("foo"), ChannelKind::Public);
    }

    #[test]
    fn test_channel_kind_private() {
        assert_eq!(ChannelKind::from_name("private-foo"), ChannelKind::Private);
    }

    #[test]
    fn test_channel_kind_presence() {
        assert_eq!(
            ChannelKind::from_name("presence-room"),
            ChannelKind::Presence
        );
    }

    #[test]
    fn test_channel_kind_encrypted_private() {
        assert_eq!(
            ChannelKind::from_name("private-encrypted-secret"),
            ChannelKind::EncryptedPrivate
        );
    }

    #[test]
    fn test_channel_kind_cache_variants() {
        assert_eq!(
            ChannelKind::from_name("cache-my-channel"),
            ChannelKind::CachePublic
        );
        assert_eq!(
            ChannelKind::from_name("cache-private-foo"),
            ChannelKind::CachePrivate
        );
        assert_eq!(
            ChannelKind::from_name("cache-presence-room"),
            ChannelKind::CachePresence
        );
        assert_eq!(
            ChannelKind::from_name("cache-private-encrypted-x"),
            ChannelKind::CacheEncryptedPrivate
        );
        assert_eq!(
            ChannelKind::from_name("private-cache-prices"),
            ChannelKind::CachePrivate
        );
        assert_eq!(
            ChannelKind::from_name("presence-cache-room"),
            ChannelKind::CachePresence
        );
        assert_eq!(
            ChannelKind::from_name("private-encrypted-cache-x"),
            ChannelKind::CacheEncryptedPrivate
        );
        assert!(!ChannelKind::from_name("private-foo").is_cache());
        assert!(ChannelKind::from_name("private-cache-prices").is_cache());
        assert!(ChannelKind::from_name("cache-private-foo").is_cache());
    }

    #[test]
    fn test_allows_client_events() {
        assert!(ChannelKind::Private.allows_client_events());
        assert!(ChannelKind::Presence.allows_client_events());
        assert!(ChannelKind::CachePrivate.allows_client_events());
        assert!(ChannelKind::CachePresence.allows_client_events());
        assert!(!ChannelKind::Public.allows_client_events());
        assert!(!ChannelKind::CachePublic.allows_client_events());
        assert!(!ChannelKind::EncryptedPrivate.allows_client_events());
        assert!(!ChannelKind::CacheEncryptedPrivate.allows_client_events());
    }

    #[test]
    fn test_is_private() {
        assert!(ChannelKind::Private.is_private());
        assert!(ChannelKind::EncryptedPrivate.is_private());
        assert!(ChannelKind::CachePrivate.is_private());
        assert!(ChannelKind::CacheEncryptedPrivate.is_private());
        assert!(!ChannelKind::Public.is_private());
        assert!(!ChannelKind::Presence.is_private());
    }

    #[test]
    fn test_is_presence() {
        assert!(ChannelKind::Presence.is_presence());
        assert!(ChannelKind::CachePresence.is_presence());
        assert!(!ChannelKind::Public.is_presence());
        assert!(!ChannelKind::Private.is_presence());
    }

    #[test]
    fn test_is_cache() {
        assert!(ChannelKind::CachePublic.is_cache());
        assert!(ChannelKind::CachePrivate.is_cache());
        assert!(ChannelKind::CachePresence.is_cache());
        assert!(ChannelKind::CacheEncryptedPrivate.is_cache());
        assert!(!ChannelKind::Public.is_cache());
        assert!(!ChannelKind::Private.is_cache());
    }

    #[test]
    fn test_requires_auth() {
        assert!(ChannelKind::Private.requires_auth());
        assert!(ChannelKind::Presence.requires_auth());
        assert!(ChannelKind::EncryptedPrivate.requires_auth());
        assert!(ChannelKind::CachePrivate.requires_auth());
        assert!(ChannelKind::CachePresence.requires_auth());
        assert!(!ChannelKind::Public.requires_auth());
        assert!(!ChannelKind::CachePublic.requires_auth());
    }

    #[test]
    fn test_valid_channel_names() {
        assert!(is_valid_channel_name("my-channel"));
        assert!(is_valid_channel_name("private-foo"));
        assert!(is_valid_channel_name("presence-bar"));
        assert!(is_valid_channel_name("a"));
        assert!(is_valid_channel_name("#my-channel"));
        assert!(is_valid_channel_name("chan_with_underscores"));
        assert!(is_valid_channel_name("chan=with@special,.;chars"));
    }

    #[test]
    fn test_invalid_channel_names() {
        assert!(!is_valid_channel_name(""));
        assert!(!is_valid_channel_name("#"));
        assert!(!is_valid_channel_name("##room"));
        assert!(!is_valid_channel_name("room#1"));
        assert!(is_valid_channel_name(&format!("#{}", "a".repeat(199))));
        assert!(!is_valid_channel_name(&format!("#{}", "a".repeat(200))));
        assert!(!is_valid_channel_name("has spaces"));
        assert!(!is_valid_channel_name("has\nnewline"));
        assert!(!is_valid_channel_name(&"a".repeat(201)));
    }
}
