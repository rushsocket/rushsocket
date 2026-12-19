use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use bytes::Bytes;
use dashmap::DashMap;
use serde_json::Value;

use super::{Admit, PresenceError};
use crate::websocket::connection::WsConnection;

type ChannelMembers = HashMap<Arc<str>, Arc<WsConnection>>;
type PresenceMembers = HashMap<String, (Value, HashSet<String>)>;

/// A namespace holds per-app state: all sockets, channel memberships, and presence data.
#[derive(Default)]
pub struct Namespace {
    /// socket_id -> connection
    pub sockets: DashMap<Arc<str>, Arc<WsConnection>>,
    /// Atomic connection counter for race-free admission control.
    connection_count: AtomicUsize,
    /// channel -> (socket_id -> connection)
    pub channels: DashMap<String, Arc<ChannelMembers>>,
    /// channel -> (user_id -> (user_info, set of socket_ids for this user))
    pub presence: DashMap<String, PresenceMembers>,
    /// user_id -> set of socket_ids (for user-level operations)
    pub users: DashMap<String, HashSet<String>>,
}

impl Namespace {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_socket(&self, conn: Arc<WsConnection>) {
        self.admit_socket(conn, -1);
    }

    /// Reserve a slot for a unique socket ID. A negative limit means unlimited.
    pub fn try_add_socket(&self, conn: Arc<WsConnection>, limit: i64) -> bool {
        self.admit_socket(conn, limit) == Admit::Ok
    }

    pub(super) fn admit_socket(&self, conn: Arc<WsConnection>, limit: i64) -> Admit {
        use dashmap::mapref::entry::Entry;

        let Entry::Vacant(slot) = self.sockets.entry(conn.socket_id.clone()) else {
            return Admit::Unavailable;
        };
        if limit < 0 {
            self.connection_count.fetch_add(1, Ordering::Relaxed);
        } else if self
            .connection_count
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n < limit as usize).then_some(n + 1)
            })
            .is_err()
        {
            return Admit::OverQuota;
        }
        slot.insert(conn);
        Admit::Ok
    }

    pub fn all_sockets(&self) -> Vec<Arc<WsConnection>> {
        self.sockets.iter().map(|e| e.value().clone()).collect()
    }

    pub fn remove_socket(&self, socket_id: &str) -> Vec<String> {
        let mut vacated = Vec::new();
        // Keep this ID reserved until all its memberships have been removed.
        self.sockets.remove_if(socket_id, |_, conn| {
            let channels = conn.take_channels();
            for channel in channels {
                if self.remove_from_channel(socket_id, &channel) {
                    vacated.push(channel);
                }
            }
            self.connection_count.fetch_sub(1, Ordering::Relaxed);
            true
        });
        vacated
    }

    /// Add a socket to a channel. Returns true if this is the first subscriber (channel occupied).
    /// Returns false (and inserts nothing) if the socket is not registered.
    pub fn add_to_channel(&self, socket_id: &str, channel: &str) -> bool {
        let Some(conn) = self.sockets.get(socket_id) else {
            return false;
        };
        // Keep the socket registered until both membership indexes are updated.
        // A concurrent disconnect then sees either the whole join or no join.
        let mut entry = self
            .channels
            .get_mut(channel)
            .unwrap_or_else(|| self.channels.entry(channel.to_owned()).or_default());
        let was_empty = entry.is_empty();
        Arc::make_mut(&mut entry).insert(conn.socket_id.clone(), conn.clone());
        conn.add_channel(channel.to_owned());
        was_empty
    }

    pub fn remove_from_channel(&self, socket_id: &str, channel: &str) -> bool {
        self.channels
            .remove_if_mut(channel, |_, sockets| {
                if let Some(conn) = Arc::make_mut(sockets).remove(socket_id) {
                    conn.remove_channel(channel);
                }
                sockets.is_empty()
            })
            .is_some()
    }

    pub fn send_to_channel(&self, channel: &str, message: Bytes, excepting_id: Option<&str>) {
        // A send owns one snapshot. Only a concurrent membership change needs
        // to copy the map. No channel or socket lock is held during delivery.
        let Some(members) = self.channels.get(channel).map(|entry| entry.clone()) else {
            return;
        };
        let mut recipients = members
            .iter()
            .filter(|(id, _)| Some(id.as_ref()) != excepting_id);
        let Some((_, first)) = recipients.next() else {
            return;
        };
        for (_, conn) in recipients {
            conn.send_raw_on(message.clone(), Some(channel));
        }
        first.send_raw_on(message, Some(channel));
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
    /// Existing users are always allowed (additional sockets for the same user).
    /// The members snapshot is taken while still holding the entry guard, avoiding a second lookup.
    pub fn try_add_presence_member(
        &self,
        channel: &str,
        socket_id: &str,
        user_id: &str,
        user_info: &Value,
        max_members: usize,
    ) -> Result<(bool, HashMap<String, Value>), PresenceError> {
        // A disabled room must not allocate a permanent empty roster on rejection.
        let mut members = if max_members == 0 {
            self.presence.get_mut(channel).ok_or(PresenceError::Full)?
        } else {
            self.presence.entry(channel.to_owned()).or_default()
        };
        if members.len() >= max_members && !members.contains_key(user_id) {
            return Err(PresenceError::Full);
        }
        let is_new = Self::insert_presence_socket(&mut members, socket_id, user_id, user_info);
        Ok((is_new, Self::snapshot(&members)))
    }

    pub fn remove_presence_member(&self, channel: &str, socket_id: &str, user_id: &str) -> bool {
        let mut user_gone = false;
        self.presence.remove_if_mut(channel, |_, members| {
            if let Some((_, sockets)) = members.get_mut(user_id)
                && sockets.remove(socket_id)
                && sockets.is_empty()
            {
                members.remove(user_id);
                user_gone = true;
            }
            members.is_empty()
        });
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
        self.users.remove_if_mut(user_id, |_, sockets| {
            sockets.remove(socket_id);
            sockets.is_empty()
        });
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
    fn duplicate_id_cannot_replace_a_connection_or_leak_a_quota_slot() {
        let ns = Namespace::new();
        let (original, mut rx) = socket("1.1", 1);
        assert!(ns.try_add_socket(original, 2));
        assert_eq!(ns.admit_socket(make_conn("1.1"), 2), Admit::Unavailable);
        ns.add_socket(make_conn("1.1"));
        assert_eq!(ns.get_connection_count(), 1);
        ns.add_to_channel("1.1", "room");
        ns.send_to_channel("room", Bytes::from_static(b"skip"), Some("1.1"));
        ns.send_to_channel("room", Bytes::from_static(b"deliver"), Some("2.2"));
        assert_eq!(rx.try_recv().unwrap(), "deliver");
        ns.remove_socket("1.1");
        assert_eq!(ns.get_connection_count(), 0);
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
        assert!(ns.sockets.get("1.1").unwrap().get_channels().is_empty());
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
        assert_eq!(join("1", "alice", 0), Err(PresenceError::Full));
        assert!(ns.presence.is_empty());
        assert!(join("1", "alice", 1).unwrap().0);
        assert!(!join("2", "alice", 1).unwrap().0);
        assert_eq!(join("3", "bob", 1), Err(PresenceError::Full));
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
    fn in_flight_snapshot_survives_replacement_and_new_sends_use_current_members() {
        let ns = Namespace::new();
        let (old, mut old_rx) = socket("1.1", 2);
        let (new, mut new_rx) = socket("2.2", 2);
        ns.add_socket(old.clone());
        ns.add_socket(new.clone());
        ns.add_to_channel("1.1", "room");
        let snapshot = ns.channels.get("room").unwrap().clone();
        ns.add_to_channel("2.2", "room");
        ns.remove_socket("1.1");

        assert_eq!(snapshot.len(), 1);
        assert!(Arc::ptr_eq(&snapshot["1.1"], &old));
        assert!(!old.is_subscribed("room"));
        assert!(new.is_subscribed("room"));
        ns.send_to_channel("room", Bytes::from_static(b"new"), None);
        assert!(old_rx.try_recv().is_err());
        assert_eq!(new_rx.try_recv().unwrap(), "new");
    }

    #[test]
    fn concurrent_join_and_disconnect_leave_no_memberships() {
        let ns = Namespace::new();
        let gate = std::sync::Barrier::new(2);
        let sockets: Vec<_> = (0..64).map(|i| make_conn(&format!("{i}.1"))).collect();
        for socket in &sockets {
            ns.add_socket(socket.clone());
        }
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for socket in &sockets {
                    gate.wait();
                    ns.add_to_channel(&socket.socket_id, "room");
                }
            });
            for socket in &sockets {
                gate.wait();
                ns.remove_socket(&socket.socket_id);
            }
        });
        assert_eq!(ns.get_connection_count(), 0);
        assert!(ns.channels.is_empty());
        assert!(sockets.iter().all(|socket| !socket.is_subscribed("room")));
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
