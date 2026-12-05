use crate::kdeconnect::packet::current_secs;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};

pub const UDP_PORT: u16 = 1716;
pub const MIN_TCP_PORT: u16 = 1716;
pub const MAX_TCP_PORT: u16 = 1764;
pub const MIN_PAYLOAD_PORT: u16 = 1739;
pub const MAX_PAYLOAD_PORT: u16 = 1764;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PairState {
    NotPaired,
    Requested,
    RequestedByPeer,
    Paired,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostInfo {
    pub device_id: String,
    pub device_name: String,
    pub device_type: String,
    pub protocol_version: i32,
    pub tcp_port: u16,
    pub udp_port: u16,
    pub cert_fingerprint: String,
    pub downloads_dir: String,
    pub log_file_path: String,
    pub installed_via_homebrew: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NowPlayingInfo {
    pub player: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub is_playing: bool,
    pub position_ms: i64,
    pub position_updated_at_ms: i64,
    pub length_ms: i64,
    pub can_play: bool,
    pub can_pause: bool,
    pub can_go_next: bool,
    pub can_go_previous: bool,
    pub can_seek: bool,
    pub album_art_url: Option<String>,
    /// Content key of the cover bytes held by `AlbumArtStore`; never the bytes.
    pub album_art_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimSignalInfo {
    pub slot_id: String,
    pub network_type: String,
    pub signal_strength: i32,
}

/// One message of a phone conversation notification. The phone sends the
/// current MessagingStyle history so the desktop can show more than the last
/// line, exactly like the phone's own notification does.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConversationMessage {
    pub sender: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneNotification {
    pub id: String,
    pub app_name: String,
    pub title: String,
    pub text: String,
    pub ticker: String,
    pub is_clearable: bool,
    pub timestamp_ms: i64,
    pub otp_code: Option<String>,
    /// Titles of the actions the phone exposes for this notification, in the
    /// order it sent them. Empty when the app offers no remote action.
    #[serde(default)]
    pub actions: Vec<String>,
    /// Identifier the phone expects back in `kdeconnect.notification.reply`.
    #[serde(default)]
    pub request_reply_id: Option<String>,
    /// Group title for group conversations, mirroring the phone's own heading.
    #[serde(default)]
    pub group_name: Option<String>,
    #[serde(default)]
    pub conversation: Vec<ConversationMessage>,
    /// Content key of the decoded app icon in the notification icon store;
    /// `DeviceView` never carries image bytes.
    #[serde(default)]
    pub icon_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunCommandItem {
    pub key: String,
    pub name: String,
    pub command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    pub device_id: String,
    pub device_name: String,
    pub device_type: String,
    pub protocol_version: i32,
    pub address: String,
    pub tcp_port: u16,
    pub reachable: bool,
    pub pair_state: PairState,
    pub verification_key: Option<String>,
    pub cert_fingerprint: Option<String>,
    pub incoming_capabilities: Vec<String>,
    pub outgoing_capabilities: Vec<String>,
    pub last_seen_secs: i64,
    pub battery_charge: Option<i32>,
    pub battery_charging: Option<bool>,
    pub cellular_network_type: Option<String>,
    pub cellular_signal_strength: Option<i32>,
    pub sim_signals: Vec<SimSignalInfo>,
    pub now_playing: Option<NowPlayingInfo>,
    pub sync_clipboard: bool,
    pub allow_presenter: bool,
    pub sync_notifications: bool,
    pub auto_copy_otp: bool,
    pub pause_media_on_calls: bool,
    pub auto_reconnect: bool,
    pub save_location: String,
    pub notifications: Vec<PhoneNotification>,
    pub run_commands: Vec<RunCommandItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferItem {
    pub id: String,
    pub device_id: String,
    pub device_name: String,
    pub direction: String, // "Incoming" | "Outgoing"
    pub kind: String,      // "File" | "Text" | "Url"
    pub filename: String,
    pub total_bytes: u64,
    pub transferred_bytes: u64,
    pub status: String, // "InProgress" | "Completed" | "Failed"
    pub saved_path: Option<String>,
    pub text_content: Option<String>,
    pub url_content: Option<String>,
    pub error: Option<String>,
    pub timestamp_ms: i64,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrustedDeviceRecord {
    pub device_id: String,
    pub device_name: String,
    pub device_type: String,
    pub protocol_version: i32,
    pub cert_der: Vec<u8>,
    #[serde(default = "default_true")]
    pub sync_clipboard: bool,
    #[serde(default = "default_true")]
    pub allow_presenter: bool,
    #[serde(default = "default_true")]
    pub sync_notifications: bool,
    #[serde(default = "default_true")]
    pub auto_copy_otp: bool,
    #[serde(default = "default_true")]
    pub pause_media_on_calls: bool,
    /// Whether discovery broadcasts may be sent to look for this device while
    /// it is offline. Off by default: a device that is gone for good must not
    /// keep the network busy, because peers treat every broadcast as an
    /// invitation to reconnect.
    #[serde(default)]
    pub auto_reconnect: bool,
    #[serde(default)]
    pub save_location: Option<String>,
    #[serde(default)]
    pub run_commands: Vec<RunCommandItem>,
    /// Pinned SSH host-key fingerprint for this device's SFTP server.
    #[serde(default)]
    pub ssh_host_key_fingerprint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    /// Owned by Rust so the native menu bar, tray menu and window titles can
    /// read it before a window exists.
    #[serde(default = "default_language")]
    pub language: String,
}

pub(crate) fn default_language() -> String {
    "system".to_string()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            language: default_language(),
        }
    }
}

pub(crate) const MAX_CALL_PAUSE_RESUME_DURATION: Duration = Duration::from_secs(60 * 60);

#[derive(Default)]
pub struct CallMediaState {
    pub active_events: HashSet<String>,
    pub paused_sources: HashSet<String>,
    pub paused_at: Option<Instant>,
    pub paused_at_secs: Option<i64>,
    pub seq: u64,
}

impl CallMediaState {
    pub(super) fn pause_elapsed(&self) -> Option<Duration> {
        let mono = self.paused_at.map(|t| t.elapsed());
        let wall = self
            .paused_at_secs
            .and_then(|s| u64::try_from(current_secs().saturating_sub(s)).ok())
            .map(Duration::from_secs);
        match (mono, wall) {
            (Some(m), Some(w)) => Some(m.max(w)),
            (Some(m), None) => Some(m),
            (None, Some(w)) => Some(w),
            (None, None) => None,
        }
    }

    pub(super) fn is_pause_expired(&self) -> bool {
        self.pause_elapsed()
            .is_some_and(|elapsed| elapsed > MAX_CALL_PAUSE_RESUME_DURATION)
    }
}

pub struct ClipboardState {
    pub last_change_count: isize,
    pub last_content: String,
    pub last_timestamp_ms: i64,
}

/// Upper bound for retained cover payloads. Album art arrives as base64 data
/// URLs of at most 8 MiB payloads, so a per-device entry cap alone cannot bound
/// the memory: the store keeps a byte budget instead.
pub(crate) const MAX_ALBUM_ART_STORE_BYTES: usize = 48 * 1024 * 1024;

/// Album-art payloads keyed by a content hash, deliberately kept out of the
/// `devices` map: the UI fetches one cover at a time and must not wait behind a
/// device-map clone, and `DeviceView` must never carry the bytes.
#[derive(Default)]
pub(crate) struct AlbumArtStore {
    by_key: HashMap<String, Arc<str>>,
    order: VecDeque<String>,
    total_bytes: usize,
}

impl AlbumArtStore {
    /// Stable key for a data URL: the first 16 bytes of its SHA-256 in hex.
    /// Identical covers from different devices collapse onto one entry.
    pub(crate) fn content_key(data_url: &str) -> String {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(data_url.as_bytes());
        digest
            .iter()
            .take(16)
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// Returns the newly stored payload, or the existing one for this key.
    pub(crate) fn insert(&mut self, key: String, data_url: String) -> Arc<str> {
        self.insert_within(key, data_url, MAX_ALBUM_ART_STORE_BYTES)
    }

    pub(crate) fn get(&self, key: &str) -> Option<Arc<str>> {
        self.by_key.get(key).map(Arc::clone)
    }

    fn insert_within(&mut self, key: String, data_url: String, budget: usize) -> Arc<str> {
        if let Some(existing) = self.by_key.get(&key) {
            return Arc::clone(existing);
        }
        let payload: Arc<str> = Arc::from(data_url);
        self.total_bytes += payload.len();
        self.by_key.insert(key.clone(), Arc::clone(&payload));
        self.order.push_back(key);
        self.trim(budget);
        payload
    }

    fn trim(&mut self, budget: usize) {
        // Keep the newest entry even when it alone exceeds the budget.
        while self.total_bytes > budget && self.order.len() > 1 {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(dropped) = self.by_key.remove(&oldest) {
                self.total_bytes = self.total_bytes.saturating_sub(dropped.len());
            }
        }
    }
}

pub(crate) const MAX_NOTIFICATION_ICON_STORE_BYTES: usize = 4 * 1024 * 1024;

/// Phone app icons, keyed by `<device id>:<payload hash>`.
///
/// The phone sends icon bytes once and then only the `payloadHash`, so entries
/// must be addressable by the hash it advertises rather than by a content hash
/// of the bytes. Kept out of `devices` for the same reason as album art: the UI
/// must not wait behind a device-map clone to draw one 20 pt image.
#[derive(Default)]
pub(crate) struct NotificationIconStore {
    by_key: HashMap<String, Arc<str>>,
    order: VecDeque<String>,
    total_bytes: usize,
}

impl NotificationIconStore {
    fn key(device_id: &str, payload_hash: &str) -> String {
        format!("{device_id}:{payload_hash}")
    }

    /// Stores one icon as a PNG data URL and returns the stored copy.
    pub(crate) fn insert(
        &mut self,
        device_id: &str,
        payload_hash: &str,
        data_url: String,
    ) -> Arc<str> {
        self.insert_within(
            Self::key(device_id, payload_hash),
            data_url,
            MAX_NOTIFICATION_ICON_STORE_BYTES,
        )
    }

    pub(crate) fn get(&self, device_id: &str, payload_hash: &str) -> Option<Arc<str>> {
        self.by_key
            .get(&Self::key(device_id, payload_hash))
            .cloned()
    }

    fn insert_within(&mut self, key: String, data_url: String, budget: usize) -> Arc<str> {
        if let Some(existing) = self.by_key.get(&key) {
            return Arc::clone(existing);
        }
        let payload: Arc<str> = Arc::from(data_url);
        self.total_bytes += payload.len();
        self.by_key.insert(key.clone(), Arc::clone(&payload));
        self.order.push_back(key);
        self.trim(budget);
        payload
    }

    fn trim(&mut self, budget: usize) {
        // Keep the newest entry even when it alone exceeds the budget.
        while self.total_bytes > budget && self.order.len() > 1 {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(dropped) = self.by_key.remove(&oldest) {
                self.total_bytes = self.total_bytes.saturating_sub(dropped.len());
            }
        }
    }
}

pub struct DeviceEntry {
    pub view: DeviceView,
    pub peer_cert_der: Option<Vec<u8>>,
    pub sender: Option<mpsc::UnboundedSender<Vec<u8>>>,
    pub abort_tx: Option<oneshot::Sender<()>>,
    pub connection_generation: u64,
    pub mpris_players: HashMap<String, NowPlayingInfo>,
    pub mpris_player_order: Vec<String>,
    pub active_mpris_player: Option<String>,
    /// Album-art URL -> content key, capped at `MAX_ALBUM_ART_CACHE_ENTRIES`.
    pub album_art_cache: HashMap<String, String>,
    /// Album-art URLs currently being fetched, with the time the request was sent.
    pub album_art_in_flight: HashMap<String, Instant>,
    /// Lock-free copy of `view.pair_state == PairState::Paired` for the hot packet
    /// path. `view.pair_state` may only be written through `set_pair_state` so the
    /// two never drift apart, and reconnects reuse this same `Arc`.
    pub paired: Arc<AtomicBool>,
}

impl DeviceEntry {
    pub(super) fn set_pair_state(&mut self, state: PairState) {
        debug_assert_eq!(
            self.paired.load(Ordering::Acquire),
            self.view.pair_state == PairState::Paired,
            "the lock-free paired flag must mirror view.pair_state"
        );
        self.view.pair_state = state;
        self.paired
            .store(state == PairState::Paired, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(pair_state: PairState) -> DeviceEntry {
        DeviceEntry {
            view: DeviceView {
                device_id: "device".into(),
                device_name: "device".into(),
                device_type: "phone".into(),
                protocol_version: 8,
                address: "192.168.1.2".into(),
                tcp_port: 1716,
                reachable: true,
                pair_state,
                verification_key: None,
                cert_fingerprint: None,
                incoming_capabilities: Vec::new(),
                outgoing_capabilities: Vec::new(),
                last_seen_secs: 0,
                battery_charge: None,
                battery_charging: None,
                cellular_network_type: None,
                cellular_signal_strength: None,
                sim_signals: Vec::new(),
                now_playing: None,
                sync_clipboard: true,
                allow_presenter: true,
                sync_notifications: true,
                auto_copy_otp: true,
                pause_media_on_calls: true,
                auto_reconnect: false,
                save_location: "/Downloads".into(),
                notifications: Vec::new(),
                run_commands: Vec::new(),
            },
            peer_cert_der: None,
            sender: None,
            abort_tx: None,
            connection_generation: 1,
            mpris_players: HashMap::new(),
            mpris_player_order: Vec::new(),
            active_mpris_player: None,
            album_art_cache: HashMap::new(),
            album_art_in_flight: HashMap::new(),
            paired: Arc::new(AtomicBool::new(pair_state == PairState::Paired)),
        }
    }

    #[test]
    fn pair_state_and_the_lock_free_flag_stay_in_step() {
        let mut entry = entry(PairState::Paired);
        assert!(entry.paired.load(Ordering::Acquire));

        entry.set_pair_state(PairState::Requested);
        assert_eq!(entry.view.pair_state, PairState::Requested);
        assert!(!entry.paired.load(Ordering::Acquire));

        entry.set_pair_state(PairState::Paired);
        assert_eq!(entry.view.pair_state, PairState::Paired);
        assert!(entry.paired.load(Ordering::Acquire));
    }

    #[test]
    fn album_art_keys_are_content_addressed() {
        let first = AlbumArtStore::content_key("data:image/png;base64,AAAA");
        let same = AlbumArtStore::content_key("data:image/png;base64,AAAA");
        let other = AlbumArtStore::content_key("data:image/png;base64,BBBB");
        assert_eq!(first, same);
        assert_ne!(first, other);
        assert_eq!(first.len(), 32);
        assert!(first.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn identical_payloads_share_one_entry() {
        let mut store = AlbumArtStore::default();
        let first = store.insert("key".to_string(), "data:one".to_string());
        let again = store.insert("key".to_string(), "data:one".to_string());
        assert!(Arc::ptr_eq(&first, &again));
        assert_eq!(store.total_bytes, "data:one".len());
        assert!(Arc::ptr_eq(&store.get("key").unwrap(), &first));
        assert!(store.get("missing").is_none());
    }

    #[test]
    fn the_oldest_payload_is_evicted_to_stay_within_budget() {
        let mut store = AlbumArtStore::default();
        store.insert_within("old".to_string(), "0123456789".to_string(), 25);
        store.insert_within("middle".to_string(), "0123456789".to_string(), 25);
        store.insert_within("new".to_string(), "0123456789".to_string(), 25);
        assert!(store.get("old").is_none());
        assert!(store.get("middle").is_some());
        assert!(store.get("new").is_some());
        assert_eq!(store.total_bytes, 20);
    }

    #[test]
    fn an_oversized_payload_is_kept_rather_than_dropped() {
        let mut store = AlbumArtStore::default();
        store.insert_within("only".to_string(), "x".repeat(64), 8);
        assert!(store.get("only").is_some());
    }

    #[test]
    fn notification_icons_are_keyed_by_device_and_payload_hash() {
        let mut store = NotificationIconStore::default();
        store.insert("phone", "aa", "data:image/png;base64,AAAA".to_string());
        assert!(store.get("phone", "aa").is_some());
        // The same hash from a different phone is a different icon.
        assert!(store.get("tablet", "aa").is_none());

        let stored = store.insert("phone", "aa", "data:image/png;base64,BBBB".to_string());
        assert_eq!(&*stored, "data:image/png;base64,AAAA");
    }

    #[test]
    fn notification_icons_evict_the_oldest_entry() {
        let mut store = NotificationIconStore::default();
        for hash in ["a", "b", "c"] {
            store.insert_within(NotificationIconStore::key("phone", hash), "x".repeat(8), 17);
        }
        assert!(store.get("phone", "a").is_none());
        assert!(store.get("phone", "b").is_some());
        assert!(store.get("phone", "c").is_some());
    }
}
