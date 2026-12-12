use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use bytes::Bytes;
use dashmap::DashMap;
use serde_json::Value;

use crate::websocket::connection::WsConnection;

type PresenceMembers = HashMap<String, (Value, HashSet<String>)>;

/// A namespace holds per-app state: all sockets, channel memberships, and presence data.
pub struct Namespace {
    /// socket_id -> connection
    pub sockets: DashMap<Arc<str>, Arc<WsConnection>>,
    /// Atomic connection counter for race-free admission control.
    connection_count: AtomicUsize,
    /// channel -> (socket_id -> connection)
    pub channels: DashMap<String, HashMap<Arc<str>, Arc<WsConnection>>>,
    /// socket_id -> set of channels (reverse index for O(1) disconnect cleanup)
    socket_channels: DashMap<Arc<str>, HashSet<String>>,
    /// channel -> (user_id -> (user_info, set of socket_ids for this user))
    pub presence: DashMap<String, PresenceMembers>,
    /// user_id -> set of socket_ids (for user-level operations)
    pub users: DashMap<String, HashSet<String>>,
}

impl Namespace {
    pub fn new() -> Self {
        Self {
            sockets: DashMap::new(),
            connection_count: AtomicUsize::new(0),
            channels: DashMap::new(),
            socket_channels: DashMap::new(),
            presence: DashMap::new(),
            users: DashMap::new(),
        }
    }
}

impl Default for Namespace {
    fn default() -> Self {
        Self::new()
    }
}

impl Namespace {
    pub fn add_socket(&self, conn: Arc<WsConnection>) {
        let sid = conn.socket_id.clone();
        self.sockets.insert(sid, conn);
        self.connection_count.fetch_add(1, Ordering::Relaxed);
    }

    /// Atomically reserve a connection slot and insert the socket.
    /// Returns false (and does not insert) if the limit would be exceeded.
    /// A negative limit means unlimited.
    pub fn try_add_socket(&self, conn: Arc<WsConnection>, limit: i64) -> bool {
        if limit < 0 {
            self.add_socket(conn);
            return true;
        }
        let max = limit as usize;
        // CAS loop: atomically reserve a slot
        loop {
            let current = self.connection_count.load(Ordering::Relaxed);
            if current >= max {
                return false;
            }
            if self
                .connection_count
                .compare_exchange_weak(current, current + 1, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
            {
                let sid = conn.socket_id.clone();
                self.sockets.insert(sid, conn);
                return true;
            }
        }
    }

    pub fn all_sockets(&self) -> Vec<Arc<WsConnection>> {
        self.sockets.iter().map(|e| e.value().clone()).collect()
    }

    pub fn remove_socket(&self, socket_id: &str) -> Vec<String> {
        if self.sockets.remove(socket_id).is_some() {
            self.connection_count.fetch_sub(1, Ordering::Relaxed);
        }
        let mut vacated = Vec::new();

        if let Some((_, channels)) = self.socket_channels.remove(socket_id) {
            for ch in channels {
                if self.remove_channel_member(socket_id, &ch) {
                    vacated.push(ch);
                }
            }
        }
        vacated
    }

    /// Add a socket to a channel. Returns true if this is the first subscriber (channel occupied).
    /// Returns false (and inserts nothing) if the socket is not registered.
    pub fn add_to_channel(&self, socket_id: &str, channel: &str) -> bool {
        let Some(conn) = self.sockets.get(socket_id) else {
            return false;
        };
        let sid_arc = conn.socket_id.clone();
        let conn_arc = conn.clone();
        drop(conn);
        let mut entry = self.channels.entry(channel.to_string()).or_default();
        let was_empty = entry.is_empty();
        entry.insert(sid_arc.clone(), conn_arc);
        self.socket_channels
            .entry(sid_arc)
            .or_default()
            .insert(channel.to_string());
        was_empty
    }

    fn remove_channel_member(&self, socket_id: &str, channel: &str) -> bool {
        self.channels
            .remove_if_mut(channel, |_, sockets| {
                sockets.remove(socket_id);
                sockets.is_empty()
            })
            .is_some()
    }

    pub fn remove_from_channel(&self, socket_id: &str, channel: &str) -> bool {
        let vacated = self.remove_channel_member(socket_id, channel);
        if let Some(mut chans) = self.socket_channels.get_mut(socket_id) {
            chans.remove(channel);
        }
        vacated
    }

    pub fn send_to_channel(&self, channel: &str, message: Bytes, excepting_id: Option<&str>) {
        // Snapshot the recipients so enqueueing never holds the channel lock.
        let Some(members) = self.channels.get(channel) else {
            return;
        };
        let mut recipients = Vec::with_capacity(members.len());
        for (sid, conn) in members.iter() {
            if Some(sid.as_ref()) != excepting_id {
                recipients.push(Arc::clone(conn));
            }
        }
        drop(members);

        for conn in recipients {
            conn.send_raw_on(message.clone(), Some(channel));
        }
    }

    pub fn get_connection_count(&self) -> usize {
        self.connection_count.load(Ordering::Relaxed)
    }

    pub fn get_channels(&self) -> Vec<String> {
        self.channels.iter().map(|e| e.key().clone()).collect()
    }

    pub fn get_channel_socket_count(&self, channel: &str) -> usize {
        self.channels.get(channel).map(|s| s.len()).unwrap_or(0)
    }

    fn snapshot(members: &PresenceMembers) -> HashMap<String, Value> {
        members
            .iter()
            .map(|(id, (info, _))| (id.clone(), info.clone()))
            .collect()
    }

    pub fn get_presence_members(&self, channel: &str) -> HashMap<String, Value> {
        self.presence
            .get(channel)
            .map(|members| Self::snapshot(&members))
            .unwrap_or_default()
    }

    fn insert_presence_socket(
        members: &mut PresenceMembers,
        socket_id: &str,
        user_id: &str,
        user_info: &Value,
    ) -> bool {
        if let Some((_, sockets)) = members.get_mut(user_id) {
            sockets.insert(socket_id.to_owned());
            return false;
        }
        members.insert(
            user_id.to_owned(),
            (user_info.clone(), HashSet::from([socket_id.to_owned()])),
        );
        true
    }

    pub fn add_presence_member(
        &self,
        channel: &str,
        socket_id: &str,
        user_id: &str,
        user_info: &Value,
    ) -> bool {
        let mut members = self.presence.entry(channel.to_owned()).or_default();
        Self::insert_presence_socket(&mut members, socket_id, user_id, user_info)
    }

    /// Atomically check the presence member limit, add a member, and return the current members.
    /// Returns `Ok((is_new, members))` on success, `Err(())` if over limit.
    /// Existing users are always allowed (additional sockets for the same user).
    /// The members snapshot is taken while still holding the entry guard, avoiding a second lookup.
    #[allow(clippy::result_unit_err)]
    pub fn try_add_presence_member(
        &self,
        channel: &str,
        socket_id: &str,
        user_id: &str,
        user_info: &Value,
        max_members: usize,
    ) -> Result<(bool, HashMap<String, Value>), ()> {
        // A disabled room must not allocate a permanent empty roster on rejection.
        let mut members = if max_members == 0 {
            self.presence.get_mut(channel).ok_or(())?
        } else {
            self.presence.entry(channel.to_owned()).or_default()
        };
        if members.len() >= max_members && !members.contains_key(user_id) {
            return Err(());
        }
        let is_new = Self::insert_presence_socket(&mut members, socket_id, user_id, user_info);
        Ok((is_new, Self::snapshot(&members)))
    }

    pub fn remove_presence_member(&self, channel: &str, socket_id: &str, user_id: &str) -> bool {
        let mut user_gone = false;
        if let Some(mut channel_presence) = self.presence.get_mut(channel) {
            if let Some((_, sockets)) = channel_presence.get_mut(user_id) {
                sockets.remove(socket_id);
                if sockets.is_empty() {
                    channel_presence.remove(user_id);
                    user_gone = true;
                }
            }
            if channel_presence.is_empty() {
                drop(channel_presence);
                self.presence.remove_if(channel, |_, m| m.is_empty());
            }
        }
        user_gone
    }

    pub fn get_presence_user_count(&self, channel: &str) -> usize {
        self.presence.get(channel).map(|m| m.len()).unwrap_or(0)
    }

    pub fn add_user(&self, user_id: &str, socket_id: &str) {
        self.users
            .entry(user_id.to_string())
            .or_default()
            .insert(socket_id.to_string());
    }

    pub fn remove_user(&self, user_id: &str, socket_id: &str) {
        if let Some(mut sockets) = self.users.get_mut(user_id) {
            sockets.remove(socket_id);
            if sockets.is_empty() {
                drop(sockets);
                self.users.remove_if(user_id, |_, s| s.is_empty());
            }
        }
    }

    pub fn get_sockets_for_user(&self, user_id: &str) -> Vec<Arc<WsConnection>> {
        self.users
            .get(user_id)
            .map(|socket_ids| {
                socket_ids
                    .iter()
                    .filter_map(|sid| self.sockets.get(sid.as_str()).map(|c| c.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::config::AppConfig;
    use tokio::sync::mpsc;

    fn socket(socket_id: &str, capacity: usize) -> (Arc<WsConnection>, mpsc::Receiver<Bytes>) {
        let (tx, rx) = mpsc::channel(capacity);
        let app = Arc::new(App::from(AppConfig::default()));
        (
            Arc::new(WsConnection::new(Arc::from(socket_id), app, tx)),
            rx,
        )
    }

    fn make_conn(socket_id: &str) -> Arc<WsConnection> {
        socket(socket_id, 512).0
    }

    #[test]
    fn full_queue_closes_only_the_slow_recipient() {
        let ns = Namespace::new();
        let (slow, _slow_rx) = socket("1.1", 1);
        let (fast, mut fast_rx) = socket("2.2", 2);
        for conn in [&slow, &fast] {
            ns.add_socket(conn.clone());
            ns.add_to_channel(&conn.socket_id, "room");
        }
        ns.send_to_channel("room", Bytes::from_static(b"one"), None);
        assert!(!slow.should_close());
        ns.send_to_channel("room", Bytes::from_static(b"two"), None);
        assert!(slow.should_close());
        assert!(!fast.should_close());
        assert_eq!(fast_rx.try_recv().unwrap(), "one");
        assert_eq!(fast_rx.try_recv().unwrap(), "two");
    }

    #[test]
    fn test_add_and_remove_socket() {
        let ns = Namespace::new();
        let conn = make_conn("1.1");
        ns.add_socket(conn);
        assert_eq!(ns.get_connection_count(), 1);

        ns.remove_socket("1.1");
        assert_eq!(ns.get_connection_count(), 0);
    }

    #[test]
    fn add_to_channel_without_socket_is_false() {
        let ns = Namespace::new();
        assert!(!ns.add_to_channel("1.1", "my-channel"));
        assert!(ns.get_channels().is_empty());
        assert_eq!(ns.get_channel_socket_count("my-channel"), 0);
    }

    #[test]
    fn test_channel_join_leave() {
        let ns = Namespace::new();
        ns.add_socket(make_conn("1.1"));
        let occupied = ns.add_to_channel("1.1", "my-channel");
        assert!(occupied); // first subscriber
        assert_eq!(ns.get_channel_socket_count("my-channel"), 1);
        assert_eq!(ns.get_channels().len(), 1);

        let vacated = ns.remove_from_channel("1.1", "my-channel");
        assert!(vacated);
        assert_eq!(ns.get_channel_socket_count("my-channel"), 0);
        assert!(ns.get_channels().is_empty());
    }

    #[test]
    fn test_channel_not_vacated_with_remaining() {
        let ns = Namespace::new();
        ns.add_socket(make_conn("1.1"));
        ns.add_socket(make_conn("2.2"));
        let occupied1 = ns.add_to_channel("1.1", "ch");
        let occupied2 = ns.add_to_channel("2.2", "ch");
        assert!(occupied1); // first subscriber
        assert!(!occupied2); // second subscriber, not newly occupied
        assert_eq!(ns.get_channel_socket_count("ch"), 2);

        let vacated = ns.remove_from_channel("1.1", "ch");
        assert!(!vacated);
        assert_eq!(ns.get_channel_socket_count("ch"), 1);
    }

    #[test]
    fn last_leave_then_join_keeps_new_subscriber() {
        let ns = Namespace::new();
        ns.add_socket(make_conn("1.1"));
        ns.add_socket(make_conn("2.2"));
        ns.add_to_channel("1.1", "ch");
        assert!(ns.remove_from_channel("1.1", "ch"));
        ns.add_to_channel("2.2", "ch");
        assert_eq!(ns.get_channel_socket_count("ch"), 1);
    }

    #[test]
    fn test_remove_socket_cleans_channels() {
        let ns = Namespace::new();
        let conn = make_conn("1.1");
        ns.add_socket(conn);
        ns.add_to_channel("1.1", "ch-a");
        ns.add_to_channel("1.1", "ch-b");

        let vacated = ns.remove_socket("1.1");
        assert_eq!(vacated.len(), 2);
        assert!(ns.get_channels().is_empty());
    }

    #[test]
    fn presence_limits_reject_new_users_without_leaving_empty_rosters() {
        let ns = Namespace::new();
        let join =
            |socket, id, limit| ns.try_add_presence_member("ch", socket, id, &Value::Null, limit);
        assert!(join("1", "alice", 0).is_err());
        assert!(ns.presence.is_empty());
        assert!(join("1", "alice", 1).unwrap().0);
        assert!(!join("2", "alice", 1).unwrap().0);
        assert!(join("3", "bob", 1).is_err());
        assert_eq!(ns.get_presence_user_count("ch"), 1);
    }

    #[test]
    fn test_presence_add_new_member() {
        let ns = Namespace::new();
        let info = serde_json::json!({"name": "Alice"});
        let is_new = ns.add_presence_member("presence-room", "sock1", "user1", &info);
        assert!(is_new);
        assert_eq!(ns.get_presence_user_count("presence-room"), 1);

        let members = ns.get_presence_members("presence-room");
        assert_eq!(members.len(), 1);
        assert_eq!(members["user1"]["name"], "Alice");
    }

    #[test]
    fn test_presence_dedup_same_user() {
        let ns = Namespace::new();
        let info = serde_json::json!({"name": "Alice"});
        let is_new1 = ns.add_presence_member("presence-room", "sock1", "user1", &info);
        let is_new2 = ns.add_presence_member("presence-room", "sock2", "user1", &info);
        assert!(is_new1);
        assert!(!is_new2); // Same user, should NOT be new
        assert_eq!(ns.get_presence_user_count("presence-room"), 1);
    }

    #[test]
    fn test_presence_remove_last_socket_removes_user() {
        let ns = Namespace::new();
        let info = serde_json::json!({});
        ns.add_presence_member("ch", "sock1", "user1", &info);
        ns.add_presence_member("ch", "sock2", "user1", &info);

        let gone1 = ns.remove_presence_member("ch", "sock1", "user1");
        assert!(!gone1); // user1 still has sock2

        let gone2 = ns.remove_presence_member("ch", "sock2", "user1");
        assert!(gone2); // user1 has no more sockets
        assert_eq!(ns.get_presence_user_count("ch"), 0);
    }

    #[test]
    fn test_user_tracking() {
        let ns = Namespace::new();
        let conn = make_conn("sock1");
        ns.add_socket(conn);
        ns.add_user("user1", "sock1");

        let sockets = ns.get_sockets_for_user("user1");
        assert_eq!(sockets.len(), 1);
        assert_eq!(&*sockets[0].socket_id, "sock1");

        ns.remove_user("user1", "sock1");
        let sockets = ns.get_sockets_for_user("user1");
        assert!(sockets.is_empty());
    }

    #[test]
    fn concurrent_last_leave_does_not_drop_new_join() {
        let ns = Arc::new(Namespace::new());
        ns.add_socket(make_conn("1.1"));
        ns.add_socket(make_conn("2.2"));
        ns.add_to_channel("1.1", "ch");
        let leave = ns.clone();
        let join = ns.clone();
        let t1 = std::thread::spawn(move || leave.remove_from_channel("1.1", "ch"));
        let t2 = std::thread::spawn(move || join.add_to_channel("2.2", "ch"));
        t1.join().unwrap();
        t2.join().unwrap();
        assert_eq!(ns.get_channel_socket_count("ch"), 1);
        assert!(ns.channels.get("ch").is_some());
    }

    #[test]
    fn concurrent_remove_socket_does_not_drop_new_join() {
        let ns = Arc::new(Namespace::new());
        ns.add_socket(make_conn("1.1"));
        ns.add_socket(make_conn("2.2"));
        ns.add_to_channel("1.1", "ch");
        let remove = ns.clone();
        let join = ns.clone();
        let t1 = std::thread::spawn(move || {
            remove.remove_socket("1.1");
        });
        let t2 = std::thread::spawn(move || {
            join.add_to_channel("2.2", "ch");
        });
        t1.join().unwrap();
        t2.join().unwrap();
        assert_eq!(ns.get_channel_socket_count("ch"), 1);
    }

    #[test]
    fn concurrent_presence_last_leave_keeps_new_member() {
        let ns = Arc::new(Namespace::new());
        let info = serde_json::json!({});
        ns.add_presence_member("ch", "sock1", "user1", &info);
        let leave = ns.clone();
        let join = ns.clone();
        let t1 = std::thread::spawn(move || {
            leave.remove_presence_member("ch", "sock1", "user1");
        });
        let t2 = std::thread::spawn(move || {
            join.add_presence_member("ch", "sock2", "user2", &info);
        });
        t1.join().unwrap();
        t2.join().unwrap();
        assert_eq!(ns.get_presence_user_count("ch"), 1);
    }
}
