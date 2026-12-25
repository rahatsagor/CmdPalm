//! The [`CoreHost`] object Swift owns, and the state shared by server tasks.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock, Weak};
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, oneshot, watch};

use crate::api::{
    ApprovalRequest, ConnectedDevice, DeckSummary, DeviceDataIssue, HostConfig, HostDelegate, HostError, HostEvent,
    LinkHost, PairingInfo, VoiceUpdate,
};
use crate::auth::{self, Pairing, TrustStore, TrustedDevice};
use crate::deck::{Deck, MAX_DECK_FILE_BYTES};
use crate::input::{Command, InputEngine, Interrupts, LayoutMap, Notice, SessionId, Tuning};
use crate::prefs::{self, DeviceSettings, SavedSettings, SettingsError, Stored};
use crate::protocol::{Features, KeyboardLayout, NoticeLevel, ServerMessage, VolumeState};
use crate::{server, store, tls};

/// The saved deck, if it can be used. One that parses but isn't valid, say
/// from a newer version, is kept aside so the next save can't overwrite it.
pub(crate) fn load_deck(path: &Path) -> Option<Deck> {
    let deck = store::load::<Deck>(path)?;
    match deck.validate() {
        Ok(()) => Some(deck),
        Err(_) => {
            // The reason can quote page and button names.
            tracing::error!(version = deck.version, "ignoring a saved deck that isn't valid");
            store::quarantine(path);
            None
        }
    }
}

#[allow(clippy::large_enum_variant)]
pub(crate) enum Outgoing {
    Message(ServerMessage),
    Close { reason: String, reconnect: bool },
}

pub(crate) const STOPPED_SHARING: &str = "The Mac stopped sharing.";

pub(crate) struct LiveSession {
    pub info: ConnectedDevice,
    pub display_epoch: u64,
    pub follows_active_app: bool,
    /// Authorizes HTTP requests (app icons) made on behalf of this session.
    pub key: String,
    pub tx: mpsc::UnboundedSender<Outgoing>,
}

pub(crate) struct PendingApproval {
    pub request: ApprovalRequest,
    pub reply: oneshot::Sender<bool>,
}

pub(crate) struct State {
    pub trust: TrustStore,
    pub pairing: Pairing,
    pub deck: Deck,
    pub deck_revision: u64,
    pub layout: Option<KeyboardLayout>,
    pub volume: Option<VolumeState>,
    pub paused: bool,
    pub caps_lock: bool,
    pub active_app: Option<String>,
    pub sessions: HashMap<SessionId, LiveSession>,
    pub approvals: HashMap<u64, PendingApproval>,
}

pub(crate) type IconCache = HashMap<(String, u32), Arc<Vec<u8>>>;

/// Bookkeeping only. Foreign delegate calls use each session's operation gate,
/// so synchronous voice updates and other devices never wait on this lock.
#[derive(Default)]
pub(crate) struct Voices {
    pub active: HashMap<SessionId, Option<u32>>,
    pub accepted: HashMap<SessionId, Vec<Option<u32>>>,
    gates: HashMap<SessionId, Weak<Mutex<()>>>,
}

pub(crate) struct Shared {
    pub displays: crate::display::DisplayHub,
    pub config: RwLock<Arc<HostConfig>>,
    pub delegate: Arc<dyn HostDelegate>,
    pub engine: Mutex<Sender<Command>>,
    pub interrupts: Arc<Interrupts>,
    /// Serializes clipboard swaps so overlapping pastes can't lose the
    /// clipboard the user had before.
    pub paste_lock: Mutex<()>,
    /// Keeps the saved deck file and the in-memory deck in step, and holds
    /// the ticket of the deck saved last.
    pub deck_lock: Mutex<u64>,
    pub deck_tickets: AtomicU64,
    /// Held while the list of paired devices is being written, so writes
    /// can't overlap or arrive out of order. Take it before the state lock.
    trust_write: Mutex<()>,
    /// Open connections per address; see `server::ConnectionSlot`.
    pub connections: Mutex<HashMap<IpAddr, usize>>,
    pub settings: Mutex<DeviceSettings>,
    /// Disk writes serialize independently of the settings read lock. Take it
    /// before any other lock here.
    settings_write: Mutex<()>,
    /// The last [`Shared::clean_up`] couldn't delete, or look for, everything
    /// it should have.
    files_left: AtomicBool,
    /// What the Mac was last told about unfinished removals.
    device_data_issue: Mutex<Option<DeviceDataIssue>>,
    pub voices: Mutex<Voices>,
    pub voice_epoch: AtomicU64,
    state: Mutex<State>,
    pub tls: RwLock<Option<Arc<tls::Identity>>>,
    pub port: AtomicU16,
    next_id: AtomicU64,
    pub icons: Mutex<IconCache>,
    pub permission: Box<dyn Fn() -> bool + Send + Sync>,
    /// Wakes the background housekeeping task immediately on config or network changes.
    pub housekeeping_wake: tokio::sync::Notify,
}

/// Shown on the Mac when the paired devices couldn't be loaded.
const DEVICES_UNREADABLE: &str = "CmdPalm couldn’t read its list of paired devices, so they can’t connect. Quit and reopen CmdPalm. If a device asks to pair again, its phone settings come back once it’s paired.";

impl Shared {
    pub(crate) fn new(
        config: HostConfig,
        delegate: Arc<dyn HostDelegate>,
        engine: &InputEngine,
        permission: Box<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        let dir = data_dir(&config);
        let trust = TrustStore::load(dir.as_ref().map(|d| d.join("devices.json")));
        let settings = DeviceSettings::new(dir.as_ref().map(|d| d.join("settings")));
        let deck = dir.as_ref().and_then(|d| load_deck(&d.join("deck.json"))).unwrap_or_default();
        engine.interrupts().set_shell_enabled(config.allow_shell);
        let shared = Self {
            displays: crate::display::DisplayHub::default(),
            config: RwLock::new(Arc::new(config)),
            delegate,
            engine: Mutex::new(engine.sender()),
            interrupts: engine.interrupts(),
            paste_lock: Mutex::new(()),
            deck_lock: Mutex::new(0),
            deck_tickets: AtomicU64::new(0),
            trust_write: Mutex::new(()),
            connections: Mutex::new(HashMap::new()),
            settings: Mutex::new(settings),
            settings_write: Mutex::new(()),
            files_left: AtomicBool::new(false),
            device_data_issue: Mutex::new(None),
            voices: Mutex::new(Voices::default()),
            voice_epoch: AtomicU64::new(0),
            state: Mutex::new(State {
                trust,
                pairing: Pairing::new(Instant::now()),
                deck,
                deck_revision: 0,
                layout: None,
                volume: None,
                paused: false,
                caps_lock: engine.caps_lock().unwrap_or(false),
                active_app: None,
                sessions: HashMap::new(),
                approvals: HashMap::new(),
            }),
            tls: RwLock::new(None),
            port: AtomicU16::new(0),
            next_id: AtomicU64::new(1),
            icons: Mutex::new(HashMap::new()),
            permission,
            housekeeping_wake: tokio::sync::Notify::new(),
        };
        shared.read_settings();
        shared.clean_up(&[]);
        shared
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn config(&self) -> Arc<HostConfig> {
        self.config.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn engine(&self, command: Command) {
        let _ = self.engine.lock().unwrap_or_else(|p| p.into_inner()).send(command);
    }

    /// Wait until the engine has processed everything queued so far.
    pub fn flush_engine(&self) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.engine(Command::Flush(tx));
        let _ = rx.recv_timeout(Duration::from_secs(5));
    }

    /// Like [`Shared::flush_engine`], but with no time limit, for work that
    /// must not happen before queued input is posted. The engine answers in
    /// order, and returns at once if it has shut down.
    pub fn finish_engine(&self) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.engine(Command::Flush(tx));
        let _ = rx.recv();
    }

    /// Call the delegate. Never call this while holding the state lock.
    pub fn emit(&self, event: HostEvent) {
        self.delegate.on_event(event);
    }

    pub fn broadcast(&self, message: ServerMessage) {
        for session in self.state().sessions.values() {
            let _ = session.tx.send(Outgoing::Message(message.clone()));
        }
    }

    pub fn send_to(&self, session: SessionId, message: ServerMessage) {
        if let Some(live) = self.state().sessions.get(&session) {
            let _ = live.tx.send(Outgoing::Message(message));
        }
    }

    /// Write changes to the trusted devices. Every change made before the call
    /// has been written, or has failed, when it returns. Saving syncs to disk,
    /// so call it after the state lock is released, never while holding it.
    pub fn save_trust(&self) {
        {
            let _writer = self.trust_write.lock().unwrap_or_else(|p| p.into_inner());
            let pending = self.state().trust.pending_save();
            if let Some(save) = pending {
                // Housekeeping retries a failure, so a device paired while the
                // disk was full isn't forgotten when CmdPalm next opens, and
                // one removed then doesn't come back.
                let written = save.write();
                if !written && !store::discard_unfinished_saves(&save.path) {
                    self.files_left.store(true, Ordering::Relaxed);
                }
                self.state().trust.save_finished(save, written);
            }
        }
        self.report_issue();
    }

    /// Delete every file kept for a device that no paired device uses, as the
    /// list of paired devices has it now. Nothing needs to remember what is
    /// left to delete, not even across launches: this finds out each time.
    /// `gone` are the names of settings just removed, for when the folder
    /// can't be listed.
    fn clean_up(&self, gone: &[String]) {
        {
            // Settings are saved under this lock too, and only for paired
            // devices, so nothing saved meanwhile can look unwanted.
            let _writer = self.settings_write.lock().unwrap_or_else(|p| p.into_inner());
            let (wanted, list) = {
                let state = self.state();
                (state.trust.wanted(), state.trust.path())
            };
            let folder = {
                let mut settings = self.device_settings();
                settings.retain(|key| wanted.settings(key, || None));
                settings.dir()
            };
            // Held to the end, as a save that fails meanwhile may leave a file.
            let _list_writer = self.trust_write.lock().unwrap_or_else(|p| p.into_inner());
            let mut clean = true;
            if let Some(list) = list {
                clean &= store::discard_unfinished_saves(&list);
                let damaged = store::quarantined(&list);
                if !wanted.damaged_list() || store::discarded(&damaged) {
                    clean &= store::discard(&damaged).is_ok();
                }
            }
            if let Some(folder) = folder {
                clean &= prefs::clean_up(&folder, |key, id| wanted.settings(key, id), gone);
            }
            if !clean {
                tracing::error!("could not delete everything kept for removed devices");
            }
            self.files_left.store(!clean, Ordering::Relaxed);
        }
        self.report_issue();
    }

    /// Read settings that haven't been read yet: those of paired devices and,
    /// after a damaged list, any that may belong to a device that can pair
    /// again. Returns whether that found out anything new. Settings that turn
    /// up while their device is connected are sent to it, as it may have been
    /// welcomed without them.
    fn read_settings(&self) -> bool {
        let _writer = self.settings_write.lock().unwrap_or_else(|p| p.into_inner());
        let (devices, recovering) = {
            let state = self.state();
            (state.trust.settings_keys(), state.trust.recovering())
        };
        let dir = self.device_settings().dir();
        let on_disk = dir.as_deref().filter(|_| recovering).map(prefs::keys_on_disk).unwrap_or_default();
        let mut keys: Vec<String> = devices.iter().map(|(_, key)| key.clone()).chain(on_disk).collect();
        {
            let settings = self.device_settings();
            keys.retain(|key| !settings.known(key));
        }
        if keys.is_empty() {
            return false;
        }
        let read: Vec<_> = keys.iter().map(|key| prefs::read(dir.as_deref(), key)).collect();
        let found = {
            let mut settings = self.device_settings();
            for (key, stored) in keys.iter().zip(read) {
                let owner = devices.iter().find(|(_, used)| used == key).map(|(id, _)| id);
                let foreign = matches!((&stored, owner), (Stored::Found { id, .. }, Some(owner)) if id != owner);
                settings.set(key.clone(), if foreign { Stored::None } else { stored });
            }
            settings.found()
        };
        {
            let mut state = self.state();
            let settings = self.device_settings();
            state.trust.recover(&found, |key| settings.known(key));
        }
        for (id, before) in devices {
            let Some(key) = self.state().trust.settings_key(&id) else { continue };
            if (key != before || keys.contains(&key))
                && let Some(saved) = self.settings_of(&id)
            {
                self.send_settings(&id, &saved);
            }
        }
        self.report_issue();
        let settings = self.device_settings();
        keys.iter().any(|key| settings.known(key))
    }

    fn send_settings(&self, id: &str, saved: &SavedSettings) {
        for live in self.state().sessions.values().filter(|s| s.info.remembered && s.info.device_id == id) {
            let _ = live.tx.send(Outgoing::Message(ServerMessage::SettingsRestored { saved: saved.clone() }));
        }
    }

    /// Bring settings, the list of paired devices and the files kept for them
    /// up to date with each other. `clean` says there may be files to delete.
    fn sync_devices(&self, clean: bool) {
        let read = self.read_settings();
        self.save_trust();
        if clean || read {
            self.clean_up(&[]);
        }
    }

    /// After devices were removed, whose settings files are `gone`.
    fn devices_removed(&self, gone: &[String]) {
        self.save_trust();
        self.clean_up(gone);
        // Cleaning up may settle the only failure that was being retried, so
        // look for settings that couldn't be found until now as well.
        self.sync_devices(false);
    }

    /// After a device connected. A new pairing may have pushed another device
    /// off a full list, whose settings then go too.
    pub fn device_authorized(&self, paired: bool) {
        self.sync_devices(paired);
    }

    /// Whether [`Shared::retry_unsaved`] has anything to do.
    pub fn unsaved(&self) -> bool {
        let list = {
            let trust = &self.state().trust;
            trust.unread() || trust.unsaved()
        };
        list || self.device_settings().unread() || self.files_left.load(Ordering::Relaxed)
    }

    /// Try again to read or write the list of paired devices, to read their
    /// settings, and to delete files, where that failed before.
    pub fn retry_unsaved(&self) {
        let reloaded = self.reload_devices();
        self.sync_devices(reloaded || self.files_left.load(Ordering::Relaxed));
    }

    /// Load the list of paired devices if it couldn't be read before. Until
    /// then no device can pair or be let in as a paired one, so there is
    /// nothing to lose. Returns whether that worked.
    fn reload_devices(&self) -> bool {
        let _writer = self.trust_write.lock().unwrap_or_else(|p| p.into_inner());
        let path = {
            let state = self.state();
            if !state.trust.unread() {
                return false;
            }
            state.trust.path()
        };
        let trust = TrustStore::load(path);
        if trust.unread() {
            return false;
        }
        {
            let mut state = self.state();
            // Removing everything meanwhile settles it differently.
            if !state.trust.unread() {
                return false;
            }
            state.trust = trust;
        }
        self.emit(HostEvent::DevicesChanged);
        true
    }

    /// Tell the Mac when something about device data starts or stops failing.
    fn report_issue(&self) {
        // Held while telling, so two reports can't arrive in the wrong order.
        let mut told = self.device_data_issue.lock().unwrap_or_else(|p| p.into_inner());
        let issue = if self.state().trust.revocation_failed() {
            Some(DeviceDataIssue::NotSaved)
        } else if self.device_settings().unread() {
            Some(DeviceDataIssue::SettingsUnread)
        } else if self.files_left.load(Ordering::Relaxed) {
            Some(DeviceDataIssue::FilesLeft)
        } else {
            None
        };
        if *told != issue {
            *told = issue;
            self.emit(HostEvent::DeviceDataIssueChanged { issue });
        }
    }

    pub fn device_settings(&self) -> MutexGuard<'_, DeviceSettings> {
        self.settings.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The settings kept for a paired device.
    pub fn settings_of(&self, id: &str) -> Option<SavedSettings> {
        let key = self.state().trust.settings_key(id)?;
        self.device_settings().get(&key).cloned()
    }

    /// Whether a paired device has settings here that couldn't be opened yet.
    pub fn settings_unread(&self, id: &str) -> bool {
        let key = self.state().trust.settings_key(id);
        key.is_some_and(|key| !self.device_settings().known(&key))
    }

    /// Returns whether `saved` was new. Settings the Mac has but can't read
    /// are never replaced, as they may be newer.
    pub fn save_device_settings(&self, id: &str, saved: SavedSettings) -> Result<bool, SettingsError> {
        if self.settings_unread(id) {
            self.sync_devices(false);
        }
        let _writer = self.settings_write.lock().unwrap_or_else(|p| p.into_inner());
        let Some(key) = self.state().trust.settings_key(id) else { return Ok(false) };
        let Some(save) = self.device_settings().prepare(&key, id, saved)? else { return Ok(false) };
        if let Err(err) = save.write() {
            if !save.discard_unfinished() {
                self.files_left.store(true, Ordering::Relaxed);
            }
            return Err(err);
        }
        self.device_settings().commit(save);
        Ok(true)
    }

    pub fn voices(&self) -> MutexGuard<'_, Voices> {
        self.voices.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn voice_gate(&self, id: SessionId) -> Arc<Mutex<()>> {
        let mut voices = self.voices();
        voices.gates.retain(|_, gate| gate.strong_count() > 0);
        if let Some(gate) = voices.gates.get(&id).and_then(Weak::upgrade) {
            return gate;
        }
        let gate = Arc::new(Mutex::new(()));
        voices.gates.insert(id, Arc::downgrade(&gate));
        gate
    }

    pub fn cancel_voices(&self) {
        let active: Vec<_> = {
            let mut voices = self.voices();
            self.voice_epoch.fetch_add(1, Ordering::SeqCst);
            voices.accepted.clear();
            voices.active.drain().collect()
        };
        for (id, request_id) in active {
            let gate = self.voice_gate(id);
            let _operation = gate.lock().unwrap_or_else(|p| p.into_inner());
            self.delegate.voice_stop(id, true);
            // Older open clients react to voice replies, but do not yet
            // release their microphone on a paused/features message.
            self.send_to(
                id,
                ServerMessage::Voice {
                    id: request_id,
                    state: crate::protocol::VoiceState::Unavailable,
                    text: None,
                    is_final: false,
                    message: Some("Dictation was stopped on the Mac.".into()),
                },
            );
        }
    }

    /// Whether work started for `session` should stop: input is paused or the
    /// device has disconnected.
    pub fn should_stop(&self, session: SessionId) -> bool {
        self.interrupts.should_stop(session) || !self.state().sessions.contains_key(&session)
    }

    pub fn follow_active_app(&self, session: SessionId, enabled: bool) {
        let mut state = self.state();
        let app_id = state.active_app.clone();
        if let Some(live) = state.sessions.get_mut(&session) {
            live.follows_active_app = enabled;
            if enabled {
                let _ = live.tx.send(Outgoing::Message(ServerMessage::ActiveApp { app_id }));
            }
        }
    }

    pub fn features(&self, secure: bool) -> Features {
        let config = self.config();
        Features {
            voice: config.voice_available,
            shell: config.allow_shell,
            secure,
            permission: (self.permission)(),
            display: config.display_enabled,
            display_requests: true,
            display_original: true,
            display_tap: true,
            display_touch: true,
            display_transform: true,
            window_moves: self.delegate.supports_window_moves(),
            active_app: true,
            find_pointer: true,
        }
    }

    pub fn data_dir(&self) -> Option<PathBuf> {
        data_dir(&self.config())
    }

    pub fn session_key_valid(&self, key: &str) -> bool {
        !key.is_empty()
            && self.state().sessions.values().any(|s| auth::constant_time_eq(s.key.as_bytes(), key.as_bytes()))
    }

    fn notice(&self, notice: Notice) {
        let (session, code, message) = match notice {
            Notice::CapsLock(on) => {
                self.state().caps_lock = on;
                self.broadcast(ServerMessage::CapsLock { on });
                return;
            }
            Notice::SecureInput(session) => (
                session,
                "secureInput",
                "A password field on the Mac is blocking typed input. Click outside it or type on the Mac.",
            ),
            Notice::NoPermission(session) => {
                (session, "permission", "CmdPalm needs Accessibility permission on the Mac to control it.")
            }
        };
        self.send_to(
            session,
            ServerMessage::Notice { level: NoticeLevel::Warning, code: code.into(), message: message.into() },
        );
        if matches!(notice, Notice::NoPermission(_)) {
            self.emit(HostEvent::Notice { message: message.into() });
        }
    }
}

fn data_dir(config: &HostConfig) -> Option<PathBuf> {
    (!config.data_dir.is_empty()).then(|| PathBuf::from(&config.data_dir))
}

/// Interfaces that VPNs and mesh networks create on macOS: WireGuard and
/// most VPN apps use `utun`, ZeroTier uses `feth`.
pub(crate) const VPN_INTERFACES: [&str; 8] = ["utun", "ipsec", "ppp", "tun", "tap", "wg", "zt", "feth"];

/// Addresses a phone might reach, Wi-Fi and Ethernet first, each marked
/// with whether it belongs to a VPN.
fn network_addresses() -> Vec<(IpAddr, bool)> {
    let Ok(interfaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    let mut found: Vec<(u8, IpAddr, bool)> = interfaces
        .into_iter()
        .filter(|iface| !iface.is_loopback())
        .filter_map(|iface| {
            let IpAddr::V4(v4) = iface.ip() else { return None };
            if v4.is_link_local() || v4.is_unspecified() {
                return None;
            }
            let name = iface.name.as_str();
            let vpn = VPN_INTERFACES.iter().any(|prefix| name.starts_with(prefix));
            let rank = if name.starts_with("en") {
                0
            } else if vpn || name.starts_with("bridge") || name.starts_with("awdl") || name.starts_with("llw") {
                // VPNs, Internet Sharing and AirDrop interfaces are rarely what
                // a phone on the same Wi-Fi can reach.
                2
            } else {
                1
            };
            Some((rank, IpAddr::V4(v4), vpn))
        })
        .collect();
    found.sort();
    found.dedup_by_key(|(_, ip, _)| *ip);
    found.into_iter().map(|(_, ip, vpn)| (ip, vpn)).collect()
}

/// LAN addresses a phone can reach, Wi-Fi and Ethernet first.
pub fn lan_addresses() -> Vec<IpAddr> {
    network_addresses().into_iter().map(|(ip, _)| ip).collect()
}

/// Plain and encrypted base URLs for an address typed by hand. A bare host
/// gets CmdPalm's port; a URL is used as given, so a reverse proxy on the
/// default HTTPS port works. `None` if it isn't usable.
pub(crate) fn custom_link(address: &str, port: u16) -> Option<(String, String)> {
    let address = address.trim();
    let (scheme, authority) = match address.split_once("://") {
        Some((scheme, rest)) => (Some(scheme.to_ascii_lowercase()), rest.trim_end_matches('/')),
        None => (None, address.trim_end_matches('/')),
    };
    let (plain, authority) = match scheme.as_deref() {
        Some("https") => ("https", authority.to_string()),
        Some("http") => ("http", authority.to_string()),
        Some(_) => return None,
        None if authority.starts_with('[') => {
            let (_, after) = authority.split_once(']')?;
            ("http", if after.is_empty() { format!("{authority}:{port}") } else { authority.to_string() })
        }
        None if authority.matches(':').count() > 1 => ("http", format!("[{authority}]:{port}")),
        None if authority.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok()) => {
            ("http", authority.to_string())
        }
        None => ("http", format!("{authority}:{port}")),
    };
    let name = server::host_name(&authority);
    let valid = match name.strip_prefix('[') {
        Some(rest) => rest.strip_suffix(']').is_some_and(|ip| ip.parse::<std::net::Ipv6Addr>().is_ok()),
        None => {
            !name.is_empty()
                && name
                    .split('.')
                    .all(|label| !label.is_empty() && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        }
    };
    valid.then(|| (format!("{plain}://{authority}"), format!("https://{authority}")))
}

/// The host name of a custom pairing address, which the server accepts in
/// addition to the names in [`server::local_host`].
pub(crate) fn custom_host_name(config: &HostConfig) -> Option<String> {
    let LinkHost::Custom { address } = &config.link_host else { return None };
    let (base, _) = custom_link(address, config.port)?;
    let (_, authority) = base.split_once("://")?;
    Some(server::host_name(authority))
}

struct Running {
    runtime: tokio::runtime::Runtime,
    shutdown: watch::Sender<bool>,
}

/// The CmdPalm host: owns the input engine and the local server.
#[derive(uniffi::Object)]
pub struct CoreHost {
    shared: Arc<Shared>,
    _engine: Option<InputEngine>,
    running: Mutex<Option<Running>>,
}

impl CoreHost {
    pub(crate) fn with_shared(shared: Arc<Shared>, engine: Option<InputEngine>) -> Self {
        Self { shared, _engine: engine, running: Mutex::new(None) }
    }

    fn running(&self) -> MutexGuard<'_, Option<Running>> {
        self.running.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn close_sessions(&self, reason: &str, reconnect: bool) {
        self.shared.displays.cancel_access(&self.shared, None, None, "cancelled", reason);
        self.shared.displays.cancel(&self.shared, None, None, reason);
        let sessions: Vec<_> = self.shared.state().sessions.values().map(|s| s.tx.clone()).collect();
        for tx in sessions {
            let _ = tx.send(Outgoing::Close { reason: reason.into(), reconnect });
        }
    }

    /// Tells every session what it can do now, after a setting or permission changed.
    fn send_features(&self) {
        let sessions: Vec<_> = self.shared.state().sessions.values().map(|s| (s.tx.clone(), s.info.secure)).collect();
        for (tx, secure) in sessions {
            let features = self.shared.features(secure);
            let _ = tx.send(Outgoing::Message(ServerMessage::Features { features }));
        }
    }

    fn close_device(&self, device_id: &str, reason: &str) {
        let sessions: Vec<_> = self
            .shared
            .state()
            .sessions
            .values()
            .filter(|s| s.info.device_id == device_id)
            .map(|s| (s.info.session, s.tx.clone()))
            .collect();
        for (id, tx) in sessions {
            self.shared.displays.forget(&self.shared, id);
            let _ = tx.send(Outgoing::Close { reason: reason.into(), reconnect: false });
        }
    }
}

type Notify = Box<dyn Fn(Notice) + Send>;
type Permission = Box<dyn Fn() -> bool + Send + Sync>;

impl CoreHost {
    fn build(
        config: HostConfig,
        delegate: Arc<dyn HostDelegate>,
        engine: impl FnOnce(Notify) -> (InputEngine, Permission),
    ) -> Arc<Self> {
        let slot: Arc<OnceLock<Weak<Shared>>> = Arc::new(OnceLock::new());
        let notify_slot = slot.clone();
        let notify: Notify = Box::new(move |notice: Notice| {
            if let Some(shared) = notify_slot.get().and_then(Weak::upgrade) {
                shared.notice(notice);
            }
        });
        let (engine, permission) = engine(notify);
        let shared = Arc::new(Shared::new(config, delegate, &engine, permission));
        let _ = slot.set(Arc::downgrade(&shared));
        Arc::new(Self::with_shared(shared, Some(engine)))
    }

    /// A host that logs input instead of posting it (development and demos).
    pub fn dry_run(config: HostConfig, delegate: Arc<dyn HostDelegate>) -> Arc<Self> {
        Self::build(config, delegate, |notify| {
            (InputEngine::spawn(crate::input::LogSink::default, notify), Box::new(|| true))
        })
    }
}

#[uniffi::export]
impl CoreHost {
    #[uniffi::constructor]
    pub fn new(config: HostConfig, delegate: Arc<dyn HostDelegate>) -> Arc<Self> {
        #[cfg(target_os = "macos")]
        return Self::build(config, delegate, |notify| {
            (
                InputEngine::spawn(crate::input::mac::MacSink::new, notify),
                Box::new(crate::input::mac::has_post_permission),
            )
        });
        #[cfg(not(target_os = "macos"))]
        Self::dry_run(config, delegate)
    }

    /// Start serving. Returns the port in use.
    pub fn start(&self) -> Result<u16, HostError> {
        self.shared.report_issue();
        let mut running = self.running();
        if running.is_some() {
            return Ok(self.shared.port.load(Ordering::Relaxed));
        }
        self.shared.interrupts.allow_shell_commands();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("cmdpalm-net")
            .enable_all()
            .build()
            .map_err(|e| {
                let message = format!("could not start the network runtime: {e}");
                self.shared.emit(HostEvent::Failed { message: message.clone() });
                HostError::new(message)
            })?;
        let (shutdown, shutdown_rx) = watch::channel(false);
        let shared = self.shared.clone();
        let (port, taken) = runtime.block_on(server::start(shared, shutdown_rx)).map_err(|e| {
            let message = e.to_string();
            self.shared.emit(HostEvent::Failed { message: message.clone() });
            HostError::new(message)
        })?;
        *running = Some(Running { runtime, shutdown });
        drop(running);
        self.shared.emit(HostEvent::Started { port, preferred_port_taken: taken });
        if !self.shared.state().trust.intact() {
            self.shared.emit(HostEvent::Notice { message: DEVICES_UNREADABLE.into() });
        }
        Ok(port)
    }

    pub fn stop(&self) {
        let Some(running) = self.running().take() else {
            self.retry_unsaved();
            return;
        };
        self.close_sessions(STOPPED_SHARING, true);
        let _ = running.shutdown.send(true);
        self.shared.interrupts.stop_shell_commands();
        self.shared.cancel_voices();
        // Give sessions a moment to send their goodbye frames.
        std::thread::sleep(Duration::from_millis(100));
        running.runtime.shutdown_timeout(Duration::from_secs(1));
        // Session tasks may have been dropped mid-flight; release their input
        // and stop any dictation or shell commands they left running.
        let ids: Vec<SessionId> = self.shared.state().sessions.drain().map(|(id, _)| id).collect();
        for id in ids {
            self.shared.interrupts.end(id);
            self.shared.engine(Command::EndSession(id));
            self.shared.delegate.voice_stop(id, true);
        }
        // An action worker may have started a shell command right as the
        // runtime shut down; signal again and wait through the SIGKILL window
        // so quitting CmdPalm never leaves background jobs behind.
        self.shared.interrupts.stop_and_wait_shell_commands(Duration::from_millis(1500));
        // A delegate start may have been in flight during runtime shutdown.
        // With sessions removed, cancel its registration under the voice lock.
        self.shared.cancel_voices();
        let approvals: Vec<u64> = self.shared.state().approvals.drain().map(|(id, _)| id).collect();
        for id in approvals {
            self.shared.emit(HostEvent::ApprovalEnded { id });
        }
        // Housekeeping has stopped, and CmdPalm may be about to quit.
        self.retry_unsaved();
        self.shared.emit(HostEvent::Stopped);
        self.shared.emit(HostEvent::SessionsChanged);
    }

    pub fn is_running(&self) -> bool {
        self.running().is_some()
    }

    pub fn update_config(&self, config: HostConfig) {
        let config = Arc::new(config);
        let previous = self.shared.config();
        *self.shared.config.write().unwrap_or_else(|p| p.into_inner()) = config.clone();
        self.shared.housekeeping_wake.notify_one();
        if previous.allow_shell != config.allow_shell {
            self.shared.interrupts.set_shell_enabled(config.allow_shell);
        }
        if previous.voice_available && !config.voice_available {
            self.shared.cancel_voices();
        }
        if previous.display_enabled && !config.display_enabled {
            self.shared.displays.cancel_access(
                &self.shared,
                None,
                None,
                "cancelled",
                "Screen mirroring was turned off on the Mac.",
            );
            self.shared.displays.cancel(&self.shared, None, None, "Screen mirroring was turned off on the Mac.");
        }
        if previous.allow_shell != config.allow_shell
            || previous.voice_available != config.voice_available
            || previous.display_enabled != config.display_enabled
        {
            self.send_features();
        }
        if previous.link_host != config.link_host || previous.host_name != config.host_name {
            self.shared.emit(HostEvent::PairingChanged);
        }
    }

    pub fn pairing_info(&self) -> PairingInfo {
        let config = self.shared.config();
        let port = self.shared.port.load(Ordering::Relaxed);
        let network = network_addresses();
        let addresses: Vec<IpAddr> = network.iter().map(|(ip, _)| *ip).collect();
        let ip = addresses.first().map(IpAddr::to_string).unwrap_or_else(|| "127.0.0.1".into());
        let host = config.host_name.trim().trim_end_matches('.').to_string();
        let custom = match &config.link_host {
            LinkHost::Custom { address } => custom_link(address, port),
            _ => None,
        };
        let (address, secure_address) = custom.unwrap_or_else(|| {
            let link_host = match &config.link_host {
                LinkHost::IpAddress => ip,
                LinkHost::HostName | LinkHost::Custom { .. } if !host.is_empty() => host,
                LinkHost::HostName | LinkHost::Custom { .. } => ip,
            };
            (format!("http://{link_host}:{port}"), format!("https://{link_host}:{port}"))
        });
        let mut state = self.shared.state();
        let now = Instant::now();
        state.pairing.refresh(now);
        let info = PairingInfo {
            link: format!("{address}/#pair={}", state.pairing.code()),
            secure_address,
            address,
            pin: state.pairing.pin().to_string(),
            expires_in_secs: state.pairing.expires_in(now).as_secs() as u32,
            port,
            addresses: addresses.iter().map(IpAddr::to_string).collect(),
            vpn_addresses: network.iter().filter(|(_, vpn)| *vpn).map(|(ip, _)| ip.to_string()).collect(),
            ca_fingerprint: String::new(),
        };
        drop(state);
        let fingerprint = self
            .shared
            .tls
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|id| id.ca_fingerprint.clone())
            .unwrap_or_default();
        PairingInfo { ca_fingerprint: fingerprint, ..info }
    }

    /// Invalidate the current QR code and PIN.
    pub fn renew_pairing(&self) {
        self.shared.state().pairing.rotate(Instant::now());
        self.shared.emit(HostEvent::PairingChanged);
    }

    /// Tell the core whether the PIN is on screen. The PIN is only accepted
    /// while it is shown, and for a few minutes after it is hidden.
    pub fn set_pin_shown(&self, shown: bool) {
        self.shared.state().pairing.set_pin_shown(shown, Instant::now());
    }

    pub fn connected_devices(&self) -> Vec<ConnectedDevice> {
        let mut list: Vec<_> = self.shared.state().sessions.values().map(|s| s.info.clone()).collect();
        list.sort_by_key(|d| d.connected_at);
        list
    }

    pub fn trusted_devices(&self) -> Vec<TrustedDevice> {
        self.shared
            .state()
            .trust
            .devices()
            .into_iter()
            .map(|d| TrustedDevice { name: auth::visible_name(&d.name), ..d })
            .collect()
    }

    pub fn forget_device(&self, id: String) {
        let settings = self.shared.state().trust.remove(&id);
        // Before any disk work, which can be slow or fail.
        self.close_device(&id, "This device was removed on the Mac. Pair again to reconnect.");
        self.shared.devices_removed(settings.as_slice());
        if settings.is_some() {
            self.shared.emit(HostEvent::DevicesChanged);
        }
    }

    /// Whether [`CoreHost::forget_all_devices`] has anything to delete. That
    /// can be so with no paired devices, after their list was damaged.
    pub fn has_device_data(&self) -> bool {
        let (kept, damaged) = {
            let state = self.shared.state();
            let trust = &state.trust;
            let kept =
                !trust.devices().is_empty() || !trust.intact() || trust.recovering() || trust.revocation_failed();
            (kept, trust.path().map(|path| store::quarantined(&path)))
        };
        kept || self.shared.files_left.load(Ordering::Relaxed)
            || damaged.is_some_and(|path| path.try_exists().unwrap_or(true))
    }

    /// Finish removals, and save other device changes, that failed earlier.
    pub fn retry_unsaved(&self) {
        self.shared.retry_unsaved();
    }

    pub fn forget_all_devices(&self) {
        let settings = self.shared.state().trust.clear();
        self.close_sessions("All devices were removed on the Mac. Pair again to reconnect.", false);
        self.shared.devices_removed(&settings);
        self.shared.emit(HostEvent::DevicesChanged);
    }

    pub fn rename_device(&self, id: String, name: String) {
        let renamed = {
            let mut state = self.shared.state();
            let renamed = state.trust.rename(&id, &name);
            if renamed {
                let shown = auth::visible_name(&state.trust.name(&id).unwrap_or_default());
                for session in state.sessions.values_mut().filter(|s| s.info.device_id == id) {
                    session.info.name = shown.clone();
                }
            }
            renamed
        };
        self.shared.save_trust();
        if renamed {
            self.shared.emit(HostEvent::DevicesChanged);
            self.shared.emit(HostEvent::SessionsChanged);
        }
    }

    pub fn disconnect(&self, session: u64) {
        self.shared.displays.forget(&self.shared, session);
        if let Some(live) = self.shared.state().sessions.get(&session) {
            let _ = live.tx.send(Outgoing::Close { reason: "Disconnected from the Mac.".into(), reconnect: false });
        }
    }

    pub fn respond_approval(&self, id: u64, allow: bool) {
        let pending = self.shared.state().approvals.remove(&id);
        if let Some(pending) = pending {
            let _ = pending.reply.send(allow);
            self.shared.emit(HostEvent::ApprovalEnded { id });
        }
    }

    /// Ignore all input from devices until resumed. Held keys are released.
    pub fn set_paused(&self, paused: bool) {
        {
            let mut state = self.shared.state();
            if state.paused == paused {
                return;
            }
            state.paused = paused;
        }
        self.shared.interrupts.set_paused(paused);
        if paused {
            self.shared.displays.cancel_access(
                &self.shared,
                None,
                None,
                "cancelled",
                "Screen mirroring is paused on the Mac.",
            );
            self.shared.cancel_voices();
            self.shared.displays.cancel(&self.shared, None, None, "Screen mirroring is paused on the Mac.");
        }
        self.shared.engine(Command::SetPaused(paused));
        self.shared.broadcast(ServerMessage::Paused { paused });
    }

    pub fn is_paused(&self) -> bool {
        self.shared.state().paused
    }

    /// The Mac's active keyboard layout changed.
    pub fn set_layout(&self, layout: KeyboardLayout) {
        self.shared.engine(Command::Layout(LayoutMap::from_layout(&layout)));
        self.shared.state().layout = Some(layout.clone());
        self.shared.broadcast(ServerMessage::Layout { layout });
    }

    pub fn set_volume_state(&self, value: f32, muted: bool) {
        let volume = VolumeState { value: value.clamp(0.0, 1.0), muted };
        {
            let mut state = self.shared.state();
            if state.volume == Some(volume) {
                return;
            }
            state.volume = Some(volume);
        }
        self.shared.broadcast(ServerMessage::Volume(volume));
    }

    pub fn clear_volume_state(&self) {
        if self.shared.state().volume.take().is_some() {
            self.shared.broadcast(ServerMessage::VolumeUnavailable);
        }
    }

    /// Apps launched, quit, hid or changed focus.
    pub fn apps_changed(&self) {
        self.shared.broadcast(ServerMessage::AppsChanged);
    }

    pub fn set_active_app(&self, id: Option<String>) {
        let id = id.filter(|id| crate::deck::valid_app_id(id));
        let mut state = self.shared.state();
        if state.active_app == id {
            return;
        }
        state.active_app.clone_from(&id);
        for live in state.sessions.values().filter(|live| live.follows_active_app) {
            let _ = live.tx.send(Outgoing::Message(ServerMessage::ActiveApp { app_id: id.clone() }));
        }
    }

    pub fn set_input_timing(&self, repeat_delay_ms: u32, repeat_interval_ms: u32, double_click_ms: u32) {
        let defaults = Tuning::default();
        let ms = |v: u32, lo: u64, hi: u64| Duration::from_millis((v as u64).clamp(lo, hi));
        self.shared.engine(Command::Tuning(Tuning {
            key_repeat_delay: ms(repeat_delay_ms, 100, 3_000),
            key_repeat_interval: ms(repeat_interval_ms, 15, 2_000),
            double_click_interval: ms(double_click_ms, 150, 5_000),
            ..defaults
        }));
    }

    /// Accessibility permission was granted or revoked.
    pub fn permission_changed(&self) {
        if !(self.shared.permission)() {
            self.shared.displays.interrupt_input(&self.shared);
        }
        self.send_features();
    }

    /// Only native Mac settings can grant this capability. An unremembered
    /// connection claiming the same device ID never inherits a stored grant.
    pub fn set_display_allowed(&self, id: String, allowed: bool) {
        let sessions = {
            let mut state = self.shared.state();
            state.trust.set_display_allowed(&id, allowed);
            state
                .sessions
                .values_mut()
                .filter(|s| s.info.device_id == id && s.info.remembered)
                .map(|s| {
                    s.info.display_allowed = allowed;
                    if !allowed {
                        s.display_epoch = s.display_epoch.wrapping_add(1);
                    }
                    s.info.session
                })
                .collect::<Vec<_>>()
        };
        if !allowed {
            for session in &sessions {
                self.shared.displays.forget(&self.shared, *session);
            }
        }
        for session in sessions {
            if allowed {
                self.shared.displays.cancel_access(
                    &self.shared,
                    Some(session),
                    None,
                    "allowed",
                    "Screen mirroring was allowed on the Mac.",
                );
            }
            self.shared.send_to(session, ServerMessage::DisplayAccess { allowed });
        }
        self.shared.save_trust();
        self.shared.emit(HostEvent::DevicesChanged);
    }

    pub fn set_session_display_allowed(&self, session: u64, allowed: bool) {
        let changed = {
            let mut state = self.shared.state();
            if let Some(live) = state.sessions.get_mut(&session).filter(|s| !s.info.remembered) {
                live.info.display_allowed = allowed;
                if !allowed {
                    live.display_epoch = live.display_epoch.wrapping_add(1);
                }
                true
            } else {
                false
            }
        };
        if !changed {
            return;
        }
        if !allowed {
            self.shared.displays.forget(&self.shared, session);
        }
        self.shared.send_to(session, ServerMessage::DisplayAccess { allowed });
        if allowed {
            self.shared.displays.cancel_access(
                &self.shared,
                Some(session),
                None,
                "allowed",
                "Screen mirroring was allowed on the Mac.",
            );
        }
        self.shared.emit(HostEvent::SessionsChanged);
    }

    pub fn display_sources(
        &self,
        session: u64,
        request_id: u32,
        displays: Vec<crate::protocol::DisplayInfo>,
        message: Option<String>,
    ) {
        self.shared.displays.sources(&self.shared, session, request_id, displays, message);
    }

    pub fn respond_display_approval(&self, id: u64, allow: bool) -> bool {
        self.shared.displays.respond_access(&self.shared, id, allow)
    }

    pub fn pending_display_approvals(&self) -> Vec<crate::api::DisplayApprovalRequest> {
        self.shared.displays.pending_access()
    }

    pub fn set_display_awake(&self, awake: bool) {
        self.shared.displays.set_awake(&self.shared, awake);
    }

    pub fn display_frame(
        &self,
        session: u64,
        generation: u64,
        data: Vec<u8>,
        timestamp_us: u64,
        keyframe: bool,
    ) -> bool {
        self.shared.displays.frame(&self.shared, session, generation, data, timestamp_us, keyframe)
    }

    pub fn display_failed(&self, session: u64, generation: u64, message: String) {
        self.shared.displays.failed(&self.shared, session, generation, &message);
    }

    /// Only the native capture knows the current Core Graphics display ID.
    pub fn set_display_target(&self, session: u64, generation: u64, display_id: Option<u32>) {
        self.shared.displays.set_target(&self.shared, session, generation, display_id);
    }

    pub fn can_move_window(&self, session: u64) -> bool {
        !self.shared.should_stop(session) && (self.shared.permission)()
    }

    /// Lock, sleep, or native permission revocation ends viewing without
    /// preventing the existing input controls from reconnecting afterward.
    pub fn suspend_display(&self) {
        self.shared.displays.cancel_access(
            &self.shared,
            None,
            None,
            "cancelled",
            "Screen mirroring stopped on the Mac.",
        );
        self.shared.displays.cancel(
            &self.shared,
            None,
            None,
            "Screen mirroring stopped on the Mac. Unlock or wake the Mac, then start viewing again.",
        );
    }

    pub fn voice_update(&self, session: u64, update: VoiceUpdate) {
        // Serialize delivery with revocation, including a rapid pause/resume.
        let mut voices = self.shared.voices();
        let Some(accepted) = voices.accepted.get_mut(&session) else { return };
        if !accepted.contains(&update.request_id) {
            return;
        }
        if matches!(
            update.state,
            crate::protocol::VoiceState::Stopped
                | crate::protocol::VoiceState::Unavailable
                | crate::protocol::VoiceState::Error
        ) {
            accepted.retain(|id| *id != update.request_id);
            if accepted.is_empty() {
                voices.accepted.remove(&session);
            }
            if voices.active.get(&session) == Some(&update.request_id) {
                voices.active.remove(&session);
            }
        }
        if self.shared.should_stop(session) || !self.shared.config().voice_available {
            return;
        }
        self.shared.send_to(
            session,
            ServerMessage::Voice {
                id: update.request_id,
                state: update.state,
                text: update.text,
                is_final: update.is_final,
                message: update.message,
            },
        );
    }

    pub fn deck_json(&self) -> String {
        // Formatted outside the state lock, which every device's session needs.
        let deck = self.shared.state().deck.clone();
        let pretty = serde_json::to_string_pretty(&deck).unwrap_or_default();
        // Deeply nested decks grow several times when indented; keep the export importable.
        if pretty.len() < MAX_DECK_FILE_BYTES { pretty } else { serde_json::to_string(&deck).unwrap_or_default() }
    }

    pub fn deck_summary(&self) -> DeckSummary {
        let state = self.shared.state();
        let pages = &state.deck.pages;
        DeckSummary { pages: pages.len() as u32, buttons: pages.iter().map(|page| page.tiles.len() as u32).sum() }
    }

    pub fn set_deck_json(&self, json: String) -> Result<(), HostError> {
        let deck = crate::deck::parse(&json).map_err(|e| HostError::new(e.to_string()))?;
        server::save_deck(&self.shared, deck).map_err(|e| HostError::new(e.to_string()))
    }

    pub fn reset_deck(&self) -> Result<(), HostError> {
        server::save_deck(&self.shared, Deck::default()).map_err(|e| HostError::new(e.to_string()))
    }

    /// The CA certificate (DER) to install on devices for trusted HTTPS.
    pub fn ca_certificate(&self) -> Vec<u8> {
        self.shared
            .tls
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|id| id.ca_der.clone())
            .unwrap_or_default()
    }
}

impl Drop for CoreHost {
    fn drop(&mut self) {
        self.stop();
    }
}
