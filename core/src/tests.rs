//! End-to-end tests: a real server on a loopback port, a WebSocket client,
//! and an input engine that records the events it would post.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;

use crate::api::{
    DeckSummary, DeviceDataIssue, DisplayCommand, HostConfig, HostDelegate, HostEvent, LinkHost, NativeCommand,
    WindowDisplayList,
};
use crate::host::{CoreHost, Shared};
use crate::input::{DisplayAction, DisplayPoint, EventSink, InputEngine, SharedRecorder, Synth};
use crate::keycodes::{KEY_C, KEY_COMMAND, KEY_Q, KEY_RETURN, KEY_RIGHT_COMMAND, KEY_V, flags, mods};
use crate::protocol::{AppEntry, AppOp, MouseButton};

mod device_data;

type VoiceCallback = Box<dyn Fn(u64, Option<u32>) + Send>;

#[derive(Default)]
struct MockDelegate {
    events: Mutex<Vec<HostEvent>>,
    opened: Mutex<Vec<String>>,
    voice: Mutex<Vec<&'static str>>,
    voice_requests: Mutex<Vec<Option<u32>>>,
    voice_gate: Mutex<Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>>,
    voice_callback: Mutex<Option<VoiceCallback>>,
    display_commands: Mutex<Vec<(u64, DisplayCommand)>>,
    /// The events posted so far, to tell when each call below happened.
    posted: SharedRecorder,
    /// App, link and shortcut calls, with how many events were posted by then.
    calls: Mutex<Vec<(String, usize)>>,
    /// The next app list is slow and lists an app that has since quit.
    slow_stale_apps: std::sync::atomic::AtomicBool,
    /// The clipboard takes a while to accept pasted text.
    slow_paste: std::sync::atomic::AtomicBool,
}

impl MockDelegate {
    fn call(&self, name: String) {
        let posted = self.posted.0.lock().unwrap().len();
        self.calls.lock().unwrap().push((name, posted));
    }
}

impl HostDelegate for MockDelegate {
    fn on_event(&self, event: HostEvent) {
        self.events.lock().unwrap().push(event);
    }
    fn list_apps(&self) -> Vec<AppEntry> {
        if self.slow_stale_apps.swap(false, std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(300));
            return vec![AppEntry {
                id: "com.quit".into(),
                name: "Quit".into(),
                running: true,
                active: false,
                hidden: false,
            }];
        }
        vec![AppEntry {
            id: "com.apple.Safari".into(),
            name: "Safari".into(),
            running: true,
            active: false,
            hidden: false,
        }]
    }
    fn app_icon(&self, _id: String, _size: u32) -> Option<Vec<u8>> {
        Some(b"\x89PNG".to_vec())
    }
    fn app_action(&self, id: String, _op: AppOp) -> bool {
        self.call(format!("app {id}"));
        self.opened.lock().unwrap().push(id);
        true
    }
    fn supports_window_moves(&self) -> bool {
        true
    }
    fn window_displays(&self, app_id: Option<String>) -> WindowDisplayList {
        WindowDisplayList {
            displays: vec![
                crate::protocol::DisplayInfo {
                    id: "external".into(),
                    name: "External".into(),
                    width: 1920,
                    height: 1080,
                    main: false,
                },
                crate::protocol::DisplayInfo {
                    id: "built-in".into(),
                    name: "Built-in".into(),
                    width: 1920,
                    height: 1080,
                    main: true,
                },
            ],
            current_display_id: app_id.filter(|id| id == "com.apple.Safari").map(|_| "built-in".into()),
        }
    }
    fn move_window(&self, _: u64, app_id: String, display_id: String) -> Option<String> {
        self.call(format!("move {app_id} to {display_id}"));
        None
    }
    fn open_url(&self, url: String) -> bool {
        self.call(format!("url {url}"));
        true
    }
    fn native(&self, command: NativeCommand) -> bool {
        self.call(format!("native {command:?}"));
        true
    }
    fn run_shortcut(&self, name: String) -> bool {
        self.call(format!("shortcut {name}"));
        true
    }
    fn set_volume(&self, _value: Option<f32>, _muted: Option<bool>) {}
    fn clipboard_text(&self) -> Option<String> {
        Some("from mac".into())
    }
    fn set_clipboard_text(&self, _text: String) {}
    fn begin_paste(&self, _text: String) -> bool {
        if self.slow_paste.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(300));
        }
        true
    }
    fn end_paste(&self) {}
    fn voice_start(&self, session: u64, _locale: Option<String>, request_id: Option<u32>) -> bool {
        if let Some(callback) = self.voice_callback.lock().unwrap().as_ref() {
            callback(session, request_id);
        }
        // Starting recognition is slow; a stop sent meanwhile must wait for it.
        if let Some((started, ready)) = self.voice_gate.lock().unwrap().take() {
            started.send(()).unwrap();
            ready.recv_timeout(Duration::from_secs(5)).unwrap();
        } else {
            std::thread::sleep(Duration::from_millis(100));
        }
        self.voice_requests.lock().unwrap().push(request_id);
        self.voice.lock().unwrap().push("start");
        true
    }
    fn voice_audio(&self, _session: u64, _pcm: Vec<u8>) {
        self.voice.lock().unwrap().push("audio");
    }
    fn voice_stop(&self, _session: u64, _cancel: bool) {
        self.voice.lock().unwrap().push("stop");
    }
    fn display_command(&self, session: u64, command: DisplayCommand) {
        self.display_commands.lock().unwrap().push((session, command));
    }
}

struct Fixture {
    host: CoreHost,
    shared: Arc<Shared>,
    config: HostConfig,
    delegate: Arc<MockDelegate>,
    recorder: SharedRecorder,
    port: u16,
    _dir: tempfile::TempDir,
    rt: tokio::runtime::Runtime,
}

/// Sleeps through pauses like the Mac does, so typing takes real time.
struct Paced(SharedRecorder);

impl EventSink for Paced {
    fn post(&mut self, event: Synth) {
        if let Synth::Pause(duration) = event {
            std::thread::sleep(duration);
        }
        self.0.post(event);
    }
    fn cursor(&mut self) -> (f64, f64) {
        self.0.cursor()
    }
}

fn test_config() -> HostConfig {
    HostConfig {
        port: 0,
        data_dir: String::new(),
        web_root: String::new(),
        host_name: "Test.local".into(),
        computer_name: "Test Mac".into(),
        app_version: "1.0.0".into(),
        link_host: LinkHost::HostName,
        allow_local_proxy: false,
        allow_pin: true,
        allow_approval: true,
        allow_shell: false,
        voice_available: true,
        display_enabled: false,
    }
}

fn fixture() -> Fixture {
    fixture_with(false)
}

fn fixture_with(paced: bool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let web = dir.path().join("web");
    std::fs::create_dir_all(web.join("assets")).unwrap();
    std::fs::write(web.join("index.html"), "<!doctype html><title>CmdPalm</title>").unwrap();
    std::fs::write(web.join("assets/app-1234.js"), "console.log(1)").unwrap();
    std::fs::write(web.join("assets/app-1234.js.gz"), b"compressed fixture bytes").unwrap();
    let config = HostConfig {
        data_dir: dir.path().join("data").to_string_lossy().into(),
        web_root: web.to_string_lossy().into(),
        ..test_config()
    };
    let recorder = SharedRecorder::default();
    let sink = recorder.clone();
    let engine = if paced {
        InputEngine::spawn(move || Paced(sink), Box::new(|_| {}))
    } else {
        InputEngine::spawn(move || sink, Box::new(|_| {}))
    };
    let delegate = Arc::new(MockDelegate { posted: recorder.clone(), ..MockDelegate::default() });
    let shared = Arc::new(Shared::new(config.clone(), delegate.clone(), &engine, Box::new(|| true)));
    let host = CoreHost::with_shared(shared.clone(), Some(engine));
    let port = host.start().unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    Fixture { host, shared, config, delegate, recorder, port, _dir: dir, rt }
}

type Client = tokio_tungstenite::WebSocketStream<TcpStream>;

async fn connect(port: u16) -> Client {
    let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let (ws, _) = tokio_tungstenite::client_async(format!("ws://127.0.0.1:{port}/ws"), tcp).await.unwrap();
    ws
}

async fn send(ws: &mut Client, value: Value) {
    ws.send(Message::text(value.to_string())).await.unwrap();
}

async fn recv(ws: &mut Client) -> Value {
    loop {
        let message =
            tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("timed out").unwrap().unwrap();
        if let Message::Text(text) = message {
            return serde_json::from_str(&text).unwrap();
        }
    }
}

async fn recv_kind(ws: &mut Client, kind: &str) -> Value {
    loop {
        let value = recv(ws).await;
        if value["t"] == kind {
            return value;
        }
    }
}

fn hello(device: &str, auth: Value) -> Value {
    json!({"t": "hello", "v": 1, "device": {"id": device, "name": "Test Phone", "model": "iPhone"}, "auth": auth})
}

#[test]
fn an_unreadable_device_list_preserves_tokens_and_refuses_to_overwrite_the_file() {
    let f = fixture();
    let path = std::path::Path::new(&f.config.data_dir).join("devices.json");
    // A directory is unreadable as a JSON file even when tests run as root.
    std::fs::create_dir(&path).unwrap();
    f.shared.state().trust = crate::auth::TrustStore::load(Some(path.clone()));
    f.host.set_pin_shown(true);
    let pin = f.host.pairing_info().pin;
    f.rt.block_on(async {
        for auth in [json!({"method":"token", "token":"saved-token"}), json!({"method":"pin", "pin":pin})] {
            let mut ws = connect(f.port).await;
            send(&mut ws, hello("paired-phone", auth)).await;
            let denied = recv_kind(&mut ws, "denied").await;
            assert_eq!(denied["reason"], "busy", "never tell the phone to erase its saved token");
            assert_eq!(denied["retryAfter"], 5);
        }
    });
    assert!(path.is_dir(), "a remembered pairing must not replace an unreadable list");
    assert_eq!(f.host.pairing_info().pin, pin, "refused pairing must not consume the PIN");
    assert!(f.host.trusted_devices().is_empty());
}

/// A data folder that outlives CmdPalm. Each launch opens CmdPalm on it again.
struct SavedData {
    data: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

struct Launch {
    f: Fixture,
    shared: Arc<Shared>,
    host: CoreHost,
    delegate: Arc<MockDelegate>,
    port: u16,
    warned: bool,
}

impl SavedData {
    fn empty() -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self { data: dir.path().join("data"), _dir: dir }
    }

    /// A damaged device list, with settings for a phone (1) and a tablet (2).
    fn damaged() -> Self {
        let saved_data = Self::empty();
        let data = &saved_data.data;
        std::fs::create_dir_all(data.join("settings")).unwrap();
        for (id, mark) in [("phone", 1), ("tablet", 2)] {
            let file = json!({"version": 1, "id": id, "settings": {"mark": mark}, "updatedAt": 5});
            let name = format!("{}.json", crate::prefs::key_of_id(id));
            std::fs::write(data.join("settings").join(name), file.to_string()).unwrap();
        }
        std::fs::write(data.join("devices.json"), br#"{"version":1,"devices":[{"trunc"#).unwrap();
        saved_data
    }

    fn launch(&self) -> Launch {
        let f = fixture();
        let config = HostConfig { data_dir: self.data.to_string_lossy().into(), ..f.config.clone() };
        let recorder = SharedRecorder::default();
        let sink = recorder.clone();
        let engine = InputEngine::spawn(move || sink, Box::new(|_| {}));
        let delegate = Arc::new(MockDelegate { posted: recorder, ..MockDelegate::default() });
        let shared = Arc::new(Shared::new(config, delegate.clone(), &engine, Box::new(|| true)));
        let host = CoreHost::with_shared(shared.clone(), Some(engine));
        let port = host.start().unwrap();
        let warned = delegate
            .events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, HostEvent::Notice { message } if message.contains("paired devices")));
        Launch { f, shared, host, delegate, port, warned }
    }

    fn saved_settings(&self) -> usize {
        std::fs::read_dir(self.data.join("settings")).unwrap().count()
    }

    /// While locked, nothing directly inside `folder` can be saved or deleted.
    fn lock(&self, folder: &str, locked: bool) {
        self.set_mode(folder, if locked { 0o500 } else { 0o700 });
    }

    fn set_mode(&self, folder: &str, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(self.data.join(folder), std::fs::Permissions::from_mode(mode)).unwrap();
    }

    /// The names and contents of the files in the settings folder.
    fn settings_files(&self) -> std::collections::BTreeMap<String, String> {
        let files = std::fs::read_dir(self.data.join("settings")).unwrap().map(|f| f.unwrap());
        files.map(|f| (f.file_name().into_string().unwrap(), std::fs::read_to_string(f.path()).unwrap())).collect()
    }

    /// Settings for a phone (1) and a tablet (2), both damaged and set aside
    /// by a launch that both devices were paired on.
    fn with_damaged_settings() -> Self {
        let data = Self::empty();
        let launch = data.launch();
        for (device, mark) in [("phone", 1), ("tablet", 2)] {
            launch.pair(device);
            launch.save_settings(device, mark, 5);
        }
        launch.host.stop();
        for (name, text) in data.settings_files() {
            std::fs::write(data.data.join("settings").join(name), &text[..text.len() - 3]).unwrap();
        }
        data.launch().host.stop();
        assert!(data.settings_files().keys().all(|name| name.ends_with(".json.corrupt")));
        data
    }

    fn quarantined(&self) -> bool {
        self.data.join("devices.json.corrupt").exists()
    }
}

impl Launch {
    /// Pairs `device` and returns the mark in the settings it gets back.
    fn pair(&self, device: &str) -> Value {
        self.connect_paired(device).1["settings"]["settings"]["mark"].clone()
    }

    /// Pairs `device`, leaving it connected.
    fn connect_paired(&self, device: &str) -> (Client, Value) {
        self.host.set_pin_shown(true);
        self.f.rt.block_on(async {
            let mut ws = connect(self.port).await;
            send(&mut ws, hello(device, json!({"method":"pin", "pin":self.host.pairing_info().pin}))).await;
            let welcome = recv_kind(&mut ws, "welcome").await;
            (ws, welcome)
        })
    }

    fn accepts(&self, device: &str, token: &Value) -> bool {
        self.f.rt.block_on(async {
            let mut ws = connect(self.port).await;
            send(&mut ws, hello(device, json!({"method":"token", "token":token}))).await;
            loop {
                match recv(&mut ws).await["t"].as_str().unwrap() {
                    "welcome" => return true,
                    "denied" => return false,
                    _ => {}
                }
            }
        })
    }

    fn save_settings(&self, device: &str, mark: u32, updated_at: u64) {
        let saved = crate::prefs::SavedSettings { settings: json!({"mark": mark}), updated_at };
        assert!(self.shared.save_device_settings(device, saved).unwrap());
    }

    /// The unfinished removal the Mac was last told about.
    fn issue(&self) -> Option<DeviceDataIssue> {
        let events = self.delegate.events.lock().unwrap();
        events
            .iter()
            .rev()
            .find_map(|e| if let HostEvent::DeviceDataIssueChanged { issue } = e { Some(*issue) } else { None })
            .flatten()
    }

    fn resolves_by_itself(&self) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while self.issue().is_some() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        self.issue().is_none()
    }
}

#[test]
fn a_removal_that_cannot_be_saved_blocks_the_device_and_warns_until_it_is() {
    for all in [false, true] {
        let data = SavedData::empty();
        let first = data.launch();
        let tablet = first.connect_paired("tablet").1["token"].clone();
        let (mut ws, welcome) = first.connect_paired("phone");
        let phone = welcome["token"].clone();

        data.lock("", true);
        if all {
            first.host.forget_all_devices();
        } else {
            first.host.forget_device("phone".into());
        }
        assert_eq!(first.issue(), Some(DeviceDataIssue::NotSaved), "never looks like it worked");
        assert!(first.host.has_device_data());
        first.f.rt.block_on(recv_kind(&mut ws, "bye"));
        assert!(!first.accepts("phone", &phone), "blocked at once all the same");
        assert_eq!(first.accepts("tablet", &tablet), !all);
        // Quitting tries once more. Here that fails too, which is why the
        // warning says the device could come back.
        first.host.stop();
        assert_eq!(first.issue(), Some(DeviceDataIssue::NotSaved));
        let second = data.launch();
        assert!(second.accepts("phone", &phone));

        if all {
            second.host.forget_all_devices();
        } else {
            second.host.forget_device("phone".into());
        }
        assert_eq!(second.issue(), Some(DeviceDataIssue::NotSaved));
        data.lock("", false);
        assert!(second.resolves_by_itself(), "retried without being asked, and the warning goes");
        assert_eq!(second.host.has_device_data(), !all);
        second.host.stop();

        let third = data.launch();
        assert_eq!(third.issue(), None);
        assert!(!third.accepts("phone", &phone), "still removed after a restart");
        assert_eq!(third.accepts("tablet", &tablet), !all);
        third.host.stop();
    }
}

#[test]
fn stopping_saves_a_removal_that_failed_earlier() {
    let data = SavedData::empty();
    let first = data.launch();
    let phone = first.connect_paired("phone").1["token"].clone();
    data.lock("", true);
    first.host.forget_device("phone".into());
    data.lock("", false);
    first.host.stop();
    assert_eq!(first.issue(), None);
    let second = data.launch();
    assert!(!second.accepts("phone", &phone));
    second.host.stop();
}

#[test]
fn turning_off_screen_mirroring_warns_when_it_cannot_be_saved() {
    let data = SavedData::empty();
    let launch = data.launch();
    launch.pair("phone");
    launch.host.set_display_allowed("phone".into(), true);
    data.lock("", true);
    launch.host.set_display_allowed("phone".into(), false);
    assert_eq!(launch.issue(), Some(DeviceDataIssue::NotSaved));
    data.lock("", false);
    launch.host.retry_unsaved();
    assert_eq!(launch.issue(), None);
    launch.host.stop();
    let next = data.launch();
    assert!(!next.host.trusted_devices()[0].display_allowed);
    next.host.stop();
}

#[test]
fn failing_to_save_a_new_pairing_is_not_reported_as_a_removal() {
    let data = SavedData::empty();
    let launch = data.launch();
    launch.pair("tablet");
    data.lock("", true);
    launch.pair("phone");
    launch.host.rename_device("tablet".into(), "Kitchen".into());
    assert!(launch.shared.unsaved());
    assert_eq!(launch.issue(), None);
    data.lock("", false);
    launch.host.stop();
}

#[test]
fn settings_of_a_removed_device_that_cannot_be_deleted_are_retried() {
    let data = SavedData::empty();
    let first = data.launch();
    let phone = first.connect_paired("phone").1["token"].clone();
    first.save_settings("phone", 1, 5);
    data.lock("settings", true);
    first.host.forget_device("phone".into());
    assert_eq!(first.issue(), Some(DeviceDataIssue::FilesLeft));
    assert!(first.host.has_device_data(), "Remove All stays on offer");
    assert!(!first.accepts("phone", &phone));
    first.host.stop();
    assert_eq!(data.saved_settings(), 1);

    // The next launch finds the file, can't delete it either, and says so.
    let second = data.launch();
    assert_eq!(second.issue(), Some(DeviceDataIssue::FilesLeft));
    assert!(second.pair("phone").is_null(), "pairing again never brings removed settings back");
    data.lock("settings", false);
    second.save_settings("phone", 2, 6);
    second.host.retry_unsaved();
    assert_eq!(second.issue(), None);
    assert_eq!(data.saved_settings(), 1, "the retry leaves the new settings alone");
    second.host.stop();

    let third = data.launch();
    assert_eq!(third.pair("phone"), 2);
    third.host.forget_all_devices();
    assert_eq!(third.issue(), None);
    assert!(!third.host.has_device_data());
    assert_eq!(data.saved_settings(), 0);
    third.host.stop();
}

#[test]
fn a_damaged_list_that_cannot_be_deleted_is_retried() {
    let damaged = SavedData::damaged();
    let launch = damaged.launch();
    damaged.lock("", true);
    launch.host.forget_all_devices();
    assert_eq!(launch.issue(), Some(DeviceDataIssue::FilesLeft));
    assert!(launch.host.has_device_data());
    assert!(damaged.quarantined());
    damaged.lock("", false);
    assert!(launch.resolves_by_itself());
    assert!(!damaged.quarantined());
    assert!(!launch.host.has_device_data());
    launch.host.stop();
}

#[test]
fn a_damaged_device_list_never_takes_saved_settings_with_it() {
    let damaged = SavedData::damaged();
    let first = damaged.launch();
    assert!(first.warned, "the person at the Mac is told");
    first.host.stop();

    // The damaged file was set aside, so this launch finds no list at all.
    let second = damaged.launch();
    assert!(!second.warned);
    assert_eq!(second.pair("phone"), 1);
    second.host.stop();

    // Now the list loads, but the tablet hasn't been paired again yet.
    let third = damaged.launch();
    assert_eq!(third.pair("tablet"), 2);
    third.host.stop();
}

#[test]
fn after_a_damaged_list_only_devices_it_may_have_named_keep_their_settings() {
    let damaged = SavedData::damaged();
    damaged.launch().host.stop();
    let second = damaged.launch();
    assert_eq!(second.pair("phone"), 1);
    // Enough new devices to push the phone off the list.
    for n in 0..64 {
        let device =
            serde_json::from_value(json!({"id": format!("new-{n}"), "name": "New", "model": "iPhone"})).unwrap();
        second.shared.state().trust.issue(&device, "192.168.1.9".parse().unwrap());
    }
    assert!(!second.shared.state().trust.contains("phone"));
    second.shared.save_trust();
    second.host.stop();

    let third = damaged.launch();
    assert!(damaged.quarantined(), "cleaning up doesn't wait for the damaged list to go");
    let left = damaged.settings_files();
    assert!(!left.values().any(|text| text.contains("phone")), "known to be gone since");
    assert!(left.values().any(|text| text.contains("tablet")), "may have been on the damaged list");
    assert_eq!(damaged.saved_settings(), 1);
    third.host.stop();
}

#[test]
fn everything_kept_after_a_damaged_list_can_be_forgotten_without_pairing_first() {
    // On the launch that finds the damage, and on the one after it.
    for launches_before in [0, 1] {
        let damaged = SavedData::damaged();
        for _ in 0..launches_before {
            damaged.launch().host.stop();
        }
        let launch = damaged.launch();
        assert!(launch.host.trusted_devices().is_empty());
        assert!(launch.host.has_device_data(), "so the Mac offers to remove it");

        launch.host.forget_all_devices();
        assert!(!launch.host.has_device_data());
        assert_eq!(damaged.saved_settings(), 0);
        assert!(!damaged.quarantined());
        assert!(launch.pair("phone").is_null(), "pairing works again at once, starting afresh");
        launch.host.stop();

        let next = damaged.launch();
        assert!(!next.warned);
        assert_eq!(next.host.trusted_devices().len(), 1);
        next.host.stop();
    }
}

#[test]
fn pairing_again_warns_when_the_old_access_is_still_saved() {
    let data = SavedData::empty();
    let first = data.launch();
    first.pair("phone");
    first.host.set_display_allowed("phone".into(), true);
    data.lock("", true);
    first.pair("phone");
    assert!(!first.host.trusted_devices()[0].display_allowed);
    first.host.retry_unsaved();
    let issue = first.issue();
    first.host.stop();
    data.lock("", false);
    let second = data.launch();
    let allowed = second.host.trusted_devices()[0].display_allowed;
    second.host.stop();
    assert_eq!(issue, Some(DeviceDataIssue::NotSaved), "mirroring allowed on restart: {allowed}");
}

#[test]
fn settings_removed_before_pairing_again_stay_removed_after_a_restart() {
    let data = SavedData::empty();
    let first = data.launch();
    first.pair("phone");
    first.save_settings("phone", 42, 5);
    data.lock("settings", true);
    first.host.forget_device("phone".into());
    assert_eq!(first.issue(), Some(DeviceDataIssue::FilesLeft));
    assert!(first.pair("phone").is_null());
    first.host.stop();
    data.lock("settings", false);
    let second = data.launch();
    let issue = second.issue();
    let mark = second.pair("phone");
    second.host.stop();
    assert!(mark.is_null(), "deleted settings restored: {mark}, warning: {issue:?}");
}

#[test]
fn settings_that_cannot_be_deleted_are_erased_and_cleaned_up_later() {
    // The device list may be damaged by the time CmdPalm opens again.
    for damage_list in [false, true] {
        let data = SavedData::empty();
        let first = data.launch();
        for (device, mark) in [("phone", 42), ("tablet", 7)] {
            first.pair(device);
            first.save_settings(device, mark, 5);
        }
        data.lock("settings", true);
        first.host.forget_device("phone".into());
        first.host.stop();
        let kept = |text: &str| {
            let files = std::fs::read_dir(data.data.join("settings")).unwrap();
            files.filter(|f| std::fs::read_to_string(f.as_ref().unwrap().path()).unwrap().contains(text)).count()
        };
        assert_eq!((kept("42"), kept("7"), data.saved_settings()), (0, 1, 2), "erased, though the file is stuck");
        if damage_list {
            std::fs::write(data.data.join("devices.json"), b"{").unwrap();
        }

        let second = data.launch();
        assert_eq!(second.issue(), Some(DeviceDataIssue::FilesLeft), "still stuck, and still says so");
        data.lock("settings", false);
        assert!(second.resolves_by_itself());
        assert_eq!((kept("7"), data.saved_settings()), (1, 1), "only the removed device's file goes");
        second.host.stop();
    }
}

#[test]
fn settings_saved_after_pairing_again_survive_a_restart() {
    let data = SavedData::empty();
    let first = data.launch();
    first.pair("phone");
    first.save_settings("phone", 1, 5);
    data.lock("settings", true);
    first.host.forget_device("phone".into());
    first.pair("phone");
    data.lock("settings", false);
    // Older by the phone's clock than the removed ones, but they're gone.
    first.save_settings("phone", 2, 4);
    first.host.stop();
    let second = data.launch();
    assert_eq!(second.issue(), None);
    assert_eq!(second.pair("phone"), 2);
    second.host.stop();
}

#[test]
fn a_discarded_damaged_list_no_longer_protects_settings() {
    let data = SavedData::damaged();
    let first = data.launch();
    data.lock("", true);
    first.host.forget_all_devices();
    // This pairing can't be saved, though its settings can.
    first.pair("phone");
    first.save_settings("phone", 3, 6);
    first.host.stop();
    assert!(data.quarantined());

    let second = data.launch();
    assert_eq!(second.issue(), Some(DeviceDataIssue::FilesLeft));
    assert_eq!(data.saved_settings(), 0, "the damaged list can't have named it");
    data.lock("", false);
    assert!(second.resolves_by_itself());
    assert!(!data.quarantined());
    assert!(!second.host.has_device_data());
    second.host.stop();
}

#[test]
fn deleting_a_damaged_list_resumes_after_a_restart() {
    let data = SavedData::damaged();
    let first = data.launch();
    data.lock("", true);
    first.host.forget_all_devices();
    assert_eq!(first.issue(), Some(DeviceDataIssue::FilesLeft));
    first.host.stop();
    data.lock("", false);
    let second = data.launch();
    let issue = second.issue();
    second.host.retry_unsaved();
    second.host.stop();
    assert!(!data.quarantined(), "damaged file still present, warning: {issue:?}");
}

#[test]
fn removing_a_device_deletes_only_its_own_damaged_settings() {
    let data = SavedData::with_damaged_settings();
    let settings = data.data.join("settings");
    // Not CmdPalm's, however close the names are.
    let others = ["notes.json", "notes.json.corrupt", "0123456789abcdef0123456789abcdef.txt", "x.json.1.2.tmp"];
    for name in others {
        std::fs::write(settings.join(name), "{mine").unwrap();
    }
    let launch = data.launch();
    launch.host.forget_device("phone".into());
    assert_eq!(launch.issue(), None);
    let mut left = data.settings_files();
    for name in others {
        assert_eq!(left.remove(name).as_deref(), Some("{mine"), "{name}");
    }
    assert_eq!(left.len(), 1);
    assert!(left.values().all(|text| text.contains("tablet")), "kept until it is removed too");

    launch.host.forget_device("tablet".into());
    assert_eq!(data.saved_settings(), others.len());
    assert!(!launch.host.has_device_data(), "other files aren't device data");
    launch.host.stop();
}

#[test]
fn damaged_settings_that_cannot_be_deleted_are_retried_after_a_restart() {
    for all in [false, true] {
        let data = SavedData::with_damaged_settings();
        let first = data.launch();
        data.lock("settings", true);
        if all {
            first.host.forget_all_devices();
        } else {
            first.host.forget_device("phone".into());
        }
        assert_eq!(first.issue(), Some(DeviceDataIssue::FilesLeft));
        assert!(first.host.has_device_data());
        first.host.stop();
        assert!(!data.settings_files().values().any(|text| text.contains("phone")), "erased meanwhile");

        let second = data.launch();
        assert_eq!(second.issue(), Some(DeviceDataIssue::FilesLeft));
        data.lock("settings", false);
        assert!(second.resolves_by_itself());
        assert_eq!(data.saved_settings(), if all { 0 } else { 1 });
        assert_eq!(second.host.has_device_data(), !all);
        second.host.stop();
    }
}

#[test]
fn removing_everything_retries_settings_it_could_not_list() {
    let data = SavedData::with_damaged_settings();
    let first = data.launch();
    first.save_settings("phone", 3, 6);
    data.set_mode("settings", 0o300);
    first.host.forget_all_devices();
    assert_eq!(first.issue(), Some(DeviceDataIssue::FilesLeft), "there may be files it doesn't know of");
    assert!(first.host.has_device_data());
    first.pair("phone");
    first.save_settings("phone", 4, 7);
    data.set_mode("settings", 0o700);
    assert!(first.resolves_by_itself());
    let left = data.settings_files();
    assert_eq!(left.len(), 1);
    assert!(left.values().all(|text| text.contains("phone") && text.contains('4')), "saved since, so kept");
    first.host.stop();
}

#[test]
fn copies_left_by_interrupted_saves_are_deleted_on_the_next_launch() {
    let data = SavedData::empty();
    let first = data.launch();
    let phone = first.connect_paired("phone").1["token"].clone();
    first.save_settings("phone", 1, 5);
    first.host.stop();
    let name = data.settings_files().into_keys().next().unwrap();
    let left = [data.data.join("devices.json.123.4.tmp"), data.data.join("settings").join(format!("{name}.123.5.tmp"))];
    for path in &left {
        std::fs::write(path, "{\"half a sav").unwrap();
    }
    let second = data.launch();
    assert!(left.iter().all(|path| !path.exists()));
    assert_eq!(second.issue(), None);
    assert!(second.accepts("phone", &phone));
    assert_eq!(second.pair("phone"), 1);
    second.host.stop();
}

#[test]
fn remove_all_deletes_damaged_phone_settings() {
    let data = SavedData::empty();
    let first = data.launch();
    first.pair("phone");
    first.save_settings("phone", 42, 5);
    first.host.stop();
    let path = std::fs::read_dir(data.data.join("settings")).unwrap().next().unwrap().unwrap().path();
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.truncate(bytes.len() - 2);
    std::fs::write(&path, bytes).unwrap();
    let second = data.launch();
    second.host.forget_all_devices();
    let visible = second.host.has_device_data();
    let warning = second.issue();
    second.host.stop();
    assert_eq!(data.saved_settings(), 0, "visible={visible} warning={warning:?}");
}

#[test]
fn removing_everything_resumes_after_a_restart_when_it_could_not_list() {
    let data = SavedData::with_damaged_settings();
    let first = data.launch();
    data.set_mode("settings", 0o300);
    first.host.forget_all_devices();
    assert_eq!(first.issue(), Some(DeviceDataIssue::FilesLeft));
    first.host.stop();
    data.set_mode("settings", 0o700);
    let second = data.launch();
    second.host.retry_unsaved();
    let issue = second.issue();
    second.host.stop();
    assert_eq!(data.saved_settings(), 0, "after restart and retry, issue={issue:?}");
}

#[test]
fn removing_everything_spares_only_what_was_saved_since() {
    let data = SavedData::with_damaged_settings();
    let first = data.launch();
    data.set_mode("settings", 0o300);
    first.host.forget_all_devices();
    assert_eq!(first.issue(), Some(DeviceDataIssue::FilesLeft));
    first.pair("phone");
    first.save_settings("phone", 4, 7);
    data.set_mode("settings", 0o700);
    first.host.retry_unsaved();
    let issue = first.issue();
    let left = data.settings_files();
    first.host.stop();
    assert_eq!(left.len(), 1, "issue={issue:?}, remaining files: {:?}", left.keys());
    assert!(left.keys().all(|f| f.ends_with(".json")));
}

#[test]
fn a_list_that_becomes_readable_again_is_used_without_reopening() {
    let data = SavedData::empty();
    let first = data.launch();
    let token = first.connect_paired("phone").1["token"].clone();
    first.save_settings("phone", 4, 7);
    first.connect_paired("tablet");
    first.save_settings("tablet", 5, 7);
    data.lock("settings", true);
    // Erased where they are, which leaves the emptied file to delete later.
    first.host.forget_device("tablet".into());
    assert_eq!(first.issue(), Some(DeviceDataIssue::FilesLeft));
    first.host.stop();

    data.set_mode("", 0o000);
    let second = data.launch();
    assert!(second.warned);
    assert_eq!(second.issue(), Some(DeviceDataIssue::FilesLeft), "can't tell, so it doesn't claim to be done");
    assert!(second.host.trusted_devices().is_empty());
    data.set_mode("", 0o700);
    data.lock("settings", false);
    assert!(second.resolves_by_itself());
    assert_eq!(second.host.trusted_devices().len(), 1);
    assert!(second.accepts("phone", &token));
    assert_eq!(second.shared.settings_of("phone").unwrap().settings, json!({"mark": 4}));
    assert_eq!(data.saved_settings(), 1);
    second.host.stop();
}

#[test]
fn removing_everything_while_the_list_is_unreadable_is_final() {
    let data = SavedData::empty();
    let first = data.launch();
    let token = first.connect_paired("phone").1["token"].clone();
    first.save_settings("phone", 4, 7);
    first.host.stop();

    data.set_mode("", 0o000);
    let second = data.launch();
    second.host.forget_all_devices();
    assert_eq!(second.issue(), Some(DeviceDataIssue::NotSaved), "the list may still let devices in");
    data.set_mode("", 0o700);
    assert!(second.resolves_by_itself());
    assert!(!second.accepts("phone", &token), "reading the list again must not bring it back");
    assert_eq!(data.saved_settings(), 0);
    second.host.stop();
    let third = data.launch();
    assert!(!third.accepts("phone", &token));
    assert!(!third.host.has_device_data());
    third.host.stop();
}

/// Writes data as version 1.2.1 did: settings named after the device's ID,
/// and nothing about them in the list.
fn data_from_an_older_version() -> SavedData {
    let data = SavedData::damaged();
    let list = ["phone", "tablet"].map(|id| {
        json!({
            "id": id, "name": id, "model": "iPhone", "pairedAt": 1, "lastSeen": 2, "lastAddress": "10.0.0.2",
            "displayAllowed": false,
            // SHA-256 of "token".
            "tokenHash": "3c469e9d6c5875d37a43f353d4f88e61fcf812c66eee3457465a40b0da4153e0",
        })
    });
    std::fs::write(data.data.join("devices.json"), json!({"version": 1, "devices": list}).to_string()).unwrap();
    data
}

#[test]
fn removing_a_device_after_a_damaged_list_deletes_all_its_files() {
    let data = SavedData::damaged();
    data.launch().host.stop();
    let first = data.launch();
    first.pair("watch");
    first.save_settings("watch", 7, 9);
    first.host.stop();
    for (name, text) in data.settings_files() {
        if text.contains("watch") {
            std::fs::write(data.data.join("settings").join(name), &text[..text.len() - 3]).unwrap();
        }
    }
    let second = data.launch();
    second.save_settings("watch", 8, 10);
    let files = data.settings_files();
    assert_eq!(files.values().filter(|text| text.contains("watch")).count(), 2, "a damaged copy and a new one");
    second.host.forget_device("watch".into());
    let left = data.settings_files();
    assert!(!left.values().any(|text| text.contains("watch")), "{left:?}");
    assert_eq!(left.len(), 2, "the phone and the tablet can still pair again");
    second.host.stop();
}

#[test]
fn a_device_found_in_two_files_gets_the_newest_and_leaves_neither() {
    let data = SavedData::damaged();
    let file = json!({"version": 1, "id": "phone", "settings": {"mark": 9}, "updatedAt": 3});
    let name = format!("{}.json", crate::prefs::new_key());
    std::fs::write(data.data.join("settings").join(name), file.to_string()).unwrap();
    data.launch().host.stop();
    let second = data.launch();
    assert_eq!(second.pair("phone"), 1);
    second.host.forget_device("phone".into());
    let left = data.settings_files();
    assert!(!left.values().any(|text| text.contains("phone")), "{left:?}");
    assert_eq!(second.pair("phone"), Value::Null, "the older one doesn't take its place");
    second.host.stop();
}

#[test]
fn settings_found_after_a_device_paired_again_come_back() {
    let data = SavedData::damaged();
    data.launch().host.stop();
    data.set_mode("settings", 0o000);
    let second = data.launch();
    assert_eq!(second.pair("phone"), Value::Null, "they can't be read yet");
    second.host.stop();
    data.set_mode("settings", 0o700);
    let third = data.launch();
    assert_eq!(third.pair("phone"), 1);
    third.host.stop();
    let fourth = data.launch();
    assert_eq!(fourth.pair("phone"), 1, "and stay");
    fourth.host.stop();
}

#[test]
fn removing_a_device_deletes_its_settings_at_once_even_unlisted() {
    for all in [false, true] {
        let data = SavedData::empty();
        let launch = data.launch();
        launch.pair("phone");
        launch.save_settings("phone", 1, 5);
        data.set_mode("settings", 0o300);
        if all {
            launch.host.forget_all_devices();
        } else {
            launch.host.forget_device("phone".into());
        }
        let issue = launch.issue();
        data.set_mode("settings", 0o700);
        assert_eq!(data.saved_settings(), 0);
        assert_eq!(issue, Some(DeviceDataIssue::FilesLeft), "there might be more");
        launch.host.stop();
    }
}

#[test]
fn settings_that_could_not_be_read_are_not_replaced_by_older_ones() {
    let data = SavedData::empty();
    let first = data.launch();
    first.pair("phone");
    first.save_settings("phone", 42, 100);
    first.host.stop();
    data.set_mode("settings", 0o000);
    let second = data.launch();
    assert_eq!(second.host.trusted_devices().len(), 1);
    assert_eq!(second.issue(), Some(DeviceDataIssue::SettingsUnread));
    data.set_mode("settings", 0o700);
    second.host.retry_unsaved();
    assert_eq!(second.issue(), None);
    assert_eq!(second.pair("phone"), 42);
    let old = crate::prefs::SavedSettings { settings: json!({"mark": 7}), updated_at: 50 };
    assert!(!second.shared.save_device_settings("phone", old).unwrap());
    second.host.stop();
    let third = data.launch();
    assert_eq!(third.pair("phone"), 42);
    third.host.stop();
}

/// Settings for a paired phone (42, from time 100) and a tablet (43), and the
/// tokens of both.
fn two_devices_with_settings() -> (SavedData, [Value; 2]) {
    let data = SavedData::empty();
    let launch = data.launch();
    let tokens = ["phone", "tablet"].map(|id| launch.connect_paired(id).1["token"].clone());
    launch.save_settings("phone", 42, 100);
    launch.save_settings("tablet", 43, 100);
    launch.host.stop();
    (data, tokens)
}

impl SavedData {
    /// Changes the permissions of the settings file that contains `text`.
    fn set_file_mode(&self, text: &str, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        let file = self.settings_files().into_iter().find(|(_, content)| content.contains(text)).unwrap().0;
        let path = self.data.join("settings").join(file);
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn fix_file_modes(&self) {
        use std::os::unix::fs::PermissionsExt;
        for file in std::fs::read_dir(self.data.join("settings")).unwrap() {
            std::fs::set_permissions(file.unwrap().path(), std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    }
}

#[test]
fn a_connected_phone_gets_settings_once_the_mac_can_read_them() {
    let (data, [phone, _]) = two_devices_with_settings();
    data.set_mode("settings", 0o000);
    let launch = data.launch();
    let save = |mark: u32, at: u32| json!({"t": "settingsSave", "settings": {"mark": mark}, "updatedAt": at});
    launch.f.rt.block_on(async {
        let mut ws = connect(launch.port).await;
        send(&mut ws, hello("phone", json!({"method":"token", "token":phone}))).await;
        assert!(recv_kind(&mut ws, "welcome").await["settings"].is_null());
        for at in [50, 500] {
            send(&mut ws, save(7, at)).await;
            let refused = recv_kind(&mut ws, "notice").await;
            assert_eq!((&refused["code"], &refused["level"]), (&json!("settings"), &json!("error")));
        }
        send(&mut ws, json!({"t": "settingsCopy", "from": "tablet", "id": 1})).await;
        let notice = recv_kind(&mut ws, "notice").await;
        assert_eq!(notice["message"], "The Mac can’t open those settings right now.");
        // Nobody reconnects, saves or clicks Try Again.
        data.set_mode("settings", 0o700);
        let restored = recv_kind(&mut ws, "settingsRestored").await;
        assert_eq!((&restored["settings"]["mark"], &restored["updatedAt"]), (&json!(42), &json!(100)));

        send(&mut ws, save(7, 50)).await;
        let kept = recv_kind(&mut ws, "settingsRestored").await;
        assert_eq!(kept["settings"]["mark"], 42, "an older save is answered with what the Mac has");
        send(&mut ws, save(8, 500)).await;
        send(&mut ws, save(7, 60)).await;
        assert_eq!(recv_kind(&mut ws, "settingsRestored").await["settings"]["mark"], 8, "a newer one is kept");
    });
    assert_eq!(launch.issue(), None);
    launch.host.stop();
    let next = data.launch();
    assert_eq!(next.shared.settings_of("phone").unwrap().settings, json!({"mark": 8}));
    next.host.stop();
}

#[test]
fn reconnecting_or_saving_reads_settings_without_waiting_for_a_retry() {
    for reconnect in [false, true] {
        let (data, [phone, _]) = two_devices_with_settings();
        data.set_mode("settings", 0o000);
        let launch = data.launch();
        data.set_mode("settings", 0o700);
        if reconnect {
            assert!(launch.accepts("phone", &phone));
        } else {
            let old = crate::prefs::SavedSettings { settings: json!({"mark": 7}), updated_at: 50 };
            assert_eq!(launch.shared.save_device_settings("phone", old), Ok(false));
        }
        assert_eq!(launch.shared.settings_of("phone").unwrap().settings, json!({"mark": 42}));
        assert_eq!(launch.shared.settings_of("tablet").unwrap().settings, json!({"mark": 43}));
        assert_eq!(launch.issue(), None, "and the warning goes with it");
        launch.host.stop();
    }
}

#[test]
fn one_unreadable_settings_file_only_holds_up_its_own_device() {
    let (data, _) = two_devices_with_settings();
    data.set_file_mode("42", 0o000);
    let launch = data.launch();
    let save = |id: &str, mark: u32, updated_at| {
        let saved = crate::prefs::SavedSettings { settings: json!({"mark": mark}), updated_at };
        launch.shared.save_device_settings(id, saved)
    };
    assert_eq!(launch.issue(), Some(DeviceDataIssue::SettingsUnread));
    assert_eq!(save("phone", 7, 900), Err(crate::prefs::SettingsError::Unread), "though it could be replaced");
    assert_eq!(save("tablet", 8, 900), Ok(true));
    launch.host.retry_unsaved();
    launch.host.retry_unsaved();
    assert_eq!(launch.issue(), Some(DeviceDataIssue::SettingsUnread), "until it really can be read");
    data.fix_file_modes();
    assert!(launch.resolves_by_itself());
    assert_eq!(launch.shared.settings_of("phone").unwrap().settings, json!({"mark": 42}));
    assert_eq!(save("phone", 7, 900), Ok(true), "newer settings are welcome again");
    launch.host.stop();
}

#[test]
fn removing_a_device_whose_settings_cannot_be_read_is_final() {
    for (all, folder) in [(false, false), (false, true), (true, false), (true, true)] {
        let (data, _) = two_devices_with_settings();
        if folder {
            data.set_mode("settings", 0o000);
        } else {
            data.set_file_mode("42", 0o000);
        }
        let launch = data.launch();
        if all {
            launch.host.forget_all_devices();
        } else {
            launch.host.forget_device("phone".into());
        }
        assert_eq!(launch.issue().is_some(), folder);
        launch.pair("phone");
        data.set_mode("settings", 0o700);
        data.fix_file_modes();
        launch.host.retry_unsaved();
        assert_eq!(launch.issue(), None);
        assert!(launch.shared.settings_of("phone").is_none());
        assert_eq!(launch.shared.settings_of("tablet").is_none(), all);
        assert_eq!(data.saved_settings(), usize::from(!all));
        launch.host.stop();
    }
}

#[test]
fn settings_found_late_after_a_damaged_list_win_only_if_newer() {
    for (updated_at, expected) in [(3, 1), (9, 7)] {
        let data = SavedData::damaged();
        data.launch().host.stop();
        // Files can be opened and saved, but not found.
        data.set_mode("settings", 0o300);
        let launch = data.launch();
        assert_eq!(launch.pair("phone"), Value::Null);
        launch.save_settings("phone", 7, updated_at);
        data.set_mode("settings", 0o700);
        assert!(launch.resolves_by_itself());
        assert_eq!(launch.shared.settings_of("phone").unwrap().settings, json!({"mark": expected}));
        launch.host.stop();
        let next = data.launch();
        assert_eq!(next.pair("phone"), expected);
        next.host.forget_device("phone".into());
        assert!(!data.settings_files().values().any(|text| text.contains("phone")));
        next.host.stop();
    }
}

#[test]
fn older_settings_do_not_take_the_place_of_newer_ones_that_cannot_be_opened() {
    let data = SavedData::damaged();
    data.launch().host.stop();
    data.set_mode("settings", 0o300);
    let launch = data.launch();
    assert_eq!(launch.pair("phone"), Value::Null);
    launch.save_settings("phone", 7, 9);
    launch.host.stop();
    // Now the older ones can be found, but these can't be opened.
    data.set_mode("settings", 0o700);
    data.set_file_mode(r#""mark": 7"#, 0o000);
    let launch = data.launch();
    assert_eq!(launch.issue(), Some(DeviceDataIssue::SettingsUnread));
    assert!(launch.shared.settings_of("phone").is_none());
    data.fix_file_modes();
    assert!(launch.resolves_by_itself());
    assert_eq!(launch.shared.settings_of("phone").unwrap().settings, json!({"mark": 7}));
    launch.host.stop();
}

#[test]
fn settings_that_cannot_be_set_aside_or_understood_are_not_replaced() {
    let newer = r#"{"version":2,"id":"phone","settings":{"mark":42},"updatedAt":100,"more":true}"#;
    for (content, resolves) in [("{\"version\":1,\"id\":\"pho", true), (newer, false)] {
        let (data, _) = two_devices_with_settings();
        let file = data.settings_files().into_iter().find(|(_, text)| text.contains("42")).unwrap().0;
        std::fs::write(data.data.join("settings").join(&file), content).unwrap();
        data.lock("settings", true);
        let launch = data.launch();
        assert_eq!(launch.issue(), Some(DeviceDataIssue::SettingsUnread));
        data.lock("settings", false);
        let saved = crate::prefs::SavedSettings { settings: json!({"mark": 7}), updated_at: 900 };
        assert_eq!(launch.shared.save_device_settings("phone", saved).is_ok(), resolves);
        assert_eq!(launch.issue().is_none(), resolves);
        launch.host.stop();
        assert!(data.settings_files().values().any(|text| text == content), "still there for later");
    }
}

/// Phones reconnect, save, and are removed while access to their settings
/// comes and goes. Whatever was newest must be what is left.
#[test]
fn settings_survive_recovery_with_everything_happening_at_once() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let data = SavedData::empty();
    let ids = ["a", "b", "c", "gone"];
    let launch = data.launch();
    for id in ids {
        launch.pair(id);
        launch.save_settings(id, 0, 1000);
    }
    launch.host.stop();
    data.set_mode("settings", 0o000);
    let launch = data.launch();
    let (shared, host) = (&launch.shared, &launch.host);
    let done = AtomicBool::new(false);
    let newest = std::thread::scope(|scope| {
        scope.spawn(|| {
            for mode in [0o700, 0o000, 0o500, 0o300, 0o000].into_iter().cycle() {
                if done.load(Ordering::Relaxed) {
                    break;
                }
                data.set_mode("settings", mode);
                std::thread::sleep(Duration::from_millis(3));
            }
        });
        scope.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                host.retry_unsaved();
                shared.device_authorized(false);
            }
        });
        let phones = ids.map(|id| {
            scope.spawn(move || {
                let mut newest = 1000;
                for round in 0..150u64 {
                    // Older than what the Mac has at first, then around it.
                    let at = 900 + round * 2 - (round % 7) * 5;
                    let saved = crate::prefs::SavedSettings { settings: json!({"mark": at, "of": id}), updated_at: at };
                    match shared.save_device_settings(id, saved) {
                        Ok(true) => {
                            assert!(at >= newest, "{id} replaced {newest} with {at}");
                            newest = at;
                        }
                        Ok(false) => assert!(at <= newest || id == "gone"),
                        Err(_) => {}
                    }
                    if id == "gone" && round == 70 {
                        host.forget_device(id.into());
                    }
                }
                newest
            })
        });
        let newest = phones.map(|phone| phone.join());
        done.store(true, Ordering::Relaxed);
        newest.map(|newest| newest.unwrap())
    });
    data.set_mode("settings", 0o700);
    host.retry_unsaved();
    assert_eq!(launch.issue(), None);
    let check = |launch: &Launch| {
        for (id, newest) in ids.into_iter().zip(newest).take(3) {
            assert_eq!(launch.shared.settings_of(id).unwrap().updated_at, newest, "{id}");
        }
        assert!(launch.shared.settings_of("gone").is_none());
        let files = data.settings_files();
        assert_eq!(files.len(), 3, "{:?}", files.keys());
    };
    check(&launch);
    host.stop();
    let next = data.launch();
    check(&next);
    next.host.stop();
}

#[test]
fn a_settings_file_of_another_device_is_never_used() {
    let (data, _) = two_devices_with_settings();
    let files = data.settings_files();
    let name = |mark: &str| files.iter().find(|(_, text)| text.contains(mark)).unwrap().0;
    std::fs::copy(data.data.join("settings").join(name("43")), data.data.join("settings").join(name("42"))).unwrap();
    let launch = data.launch();
    assert!(launch.shared.settings_of("phone").is_none());
    assert_eq!(launch.shared.settings_of("tablet").unwrap().settings, json!({"mark": 43}));
    launch.host.stop();
}

#[test]
fn updating_keeps_devices_and_their_settings() {
    let data = data_from_an_older_version();
    let first = data.launch();
    assert!(first.accepts("phone", &json!("token")));
    assert_eq!(first.shared.settings_of("phone").unwrap().settings, json!({"mark": 1}));
    first.save_settings("phone", 3, 9);
    first.host.forget_device("tablet".into());
    assert_eq!(first.pair("tablet"), Value::Null);
    first.save_settings("tablet", 4, 9);
    first.host.stop();

    let second = data.launch();
    assert_eq!(second.shared.settings_of("phone").unwrap().settings, json!({"mark": 3}));
    assert_eq!(second.shared.settings_of("tablet").unwrap().settings, json!({"mark": 4}));
    assert_eq!(data.saved_settings(), 2);
    second.host.stop();
}

#[test]
fn a_device_pushed_off_a_full_list_leaves_nothing_behind() {
    let data = SavedData::empty();
    let launch = data.launch();
    let token = launch.connect_paired("phone").1["token"].clone();
    launch.save_settings("phone", 1, 5);
    let peer = "192.168.1.9".parse().unwrap();
    for n in 1..64 {
        let device = serde_json::from_value(json!({"id": n.to_string(), "name": "Other", "model": ""})).unwrap();
        launch.shared.state().trust.issue(&device, peer);
    }
    launch.shared.save_trust();
    assert_eq!(launch.host.trusted_devices().len(), 64);
    assert_eq!(data.saved_settings(), 1);
    // Every device was last seen in the same second, so the first one goes.
    launch.pair("newest");
    assert_eq!(launch.host.trusted_devices().len(), 64);
    assert!(!launch.accepts("phone", &token));
    assert_eq!(data.saved_settings(), 0);
    launch.host.stop();
}

/// Everything that changes device data at once, as sessions, the Mac app and
/// housekeeping do, with the disk failing now and then.
#[test]
fn device_data_on_disk_matches_after_changes_at_the_same_time() {
    let data = SavedData::empty();
    let launch = data.launch();
    let shared = &launch.shared;
    let ids = ["a", "b", "c", "d"];
    std::fs::create_dir_all(data.data.join("settings")).unwrap();
    let peer = "192.168.1.9".parse().unwrap();
    std::thread::scope(|scope| {
        for (n, id) in ids.into_iter().enumerate() {
            let (host, data) = (&launch.host, &data);
            scope.spawn(move || {
                let device = serde_json::from_value(json!({"id": id, "name": id, "model": ""})).unwrap();
                for round in 0..60u64 {
                    shared.state().trust.issue(&device, peer);
                    shared.device_authorized(true);
                    let settings = json!({"mark": round, "of": id});
                    let saved = crate::prefs::SavedSettings { settings, updated_at: round + 1 };
                    let _ = shared.save_device_settings(id, saved);
                    match (round + n as u64) % 5 {
                        0 | 1 => host.forget_device(id.into()),
                        2 => host.set_display_allowed(id.into(), true),
                        3 => host.retry_unsaved(),
                        _ if n == 0 => {
                            data.lock("settings", round % 2 == 0);
                            data.lock("", round % 3 == 0);
                        }
                        _ if n == 1 && round % 10 == 3 => host.forget_all_devices(),
                        _ => {}
                    }
                }
            });
            // Saving settings while the same device is removed and paired.
            scope.spawn(move || {
                for round in 100..160 {
                    let settings = json!({"mark": round, "of": id});
                    let saved = crate::prefs::SavedSettings { settings, updated_at: round };
                    let _ = shared.save_device_settings(id, saved);
                    assert!(shared.settings_of(id).is_none_or(|saved| saved.settings["of"] == id));
                }
            });
        }
    });
    data.lock("", false);
    data.lock("settings", false);
    launch.host.retry_unsaved();
    assert_eq!(launch.issue(), None);
    let paired = |launch: &Launch| {
        let mut devices = launch.host.trusted_devices();
        devices.sort_by(|a, b| a.id.cmp(&b.id));
        devices
    };
    let devices = paired(&launch);
    let settings = ids.map(|id| launch.shared.settings_of(id));
    assert_eq!(data.saved_settings(), settings.iter().flatten().count());
    launch.host.stop();
    let reopened = data.launch();
    assert_eq!(paired(&reopened), devices);
    assert_eq!(ids.map(|id| reopened.shared.settings_of(id)), settings);
    reopened.host.stop();
}

#[test]
fn screen_viewing_needs_a_separate_native_grant_and_filters_late_lists() {
    let f = fixture();
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("viewer", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        let welcome = recv_kind(&mut ws, "welcome").await;
        assert_eq!(welcome["features"]["display"], false);
        assert!(!f.host.trusted_devices()[0].display_allowed);
        let session = f.host.connected_devices()[0].session;

        send(&mut ws, json!({"t":"displays", "id":1})).await;
        assert!(recv_kind(&mut ws, "displays").await["message"].as_str().unwrap().contains("off"));
        let mut config = f.config.clone();
        config.display_enabled = true;
        f.host.update_config(config);
        send(&mut ws, json!({"t":"displays", "id":2})).await;
        assert!(recv_kind(&mut ws, "displays").await["displays"].as_array().unwrap().is_empty());
        assert!(f.delegate.display_commands.lock().unwrap().is_empty());

        f.host.set_display_allowed("viewer".into(), true);
        assert_eq!(recv_kind(&mut ws, "displayAccess").await["allowed"], true);
        assert!(f.host.trusted_devices()[0].display_allowed);
        send(&mut ws, json!({"t":"displays", "id":3})).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(
            f.delegate.display_commands.lock().unwrap().contains(&(session, DisplayCommand::List { request_id: 3 }))
        );
        let display = crate::protocol::DisplayInfo {
            id: "monitor".into(),
            name: "Test display".into(),
            width: 2560,
            height: 1440,
            main: true,
        };
        f.host.display_sources(session, 2, vec![display.clone()], None);
        f.host.display_sources(session, 3, vec![display], None);
        let sources = recv_kind(&mut ws, "displays").await;
        assert_eq!(sources["id"], 3, "a stale native list must not replace the requested list");
        assert_eq!(sources["displays"][0]["id"], "monitor");

        f.host.set_display_allowed("viewer".into(), false);
        assert_eq!(recv_kind(&mut ws, "displayAccess").await["allowed"], false);
        f.host.display_sources(session, 3, vec![], None);
        send(&mut ws, json!({"t":"displays", "id":4})).await;
        let denied = recv_kind(&mut ws, "displays").await;
        assert_eq!(denied["id"], 4);
        assert!(denied["displays"].as_array().unwrap().is_empty());
        assert!(!f.host.display_frame(session, 999, vec![1], 0, true));
    });
}

#[test]
fn a_temporary_connection_cannot_inherit_or_persist_a_remembered_devices_screen_grant() {
    let f = fixture();
    let mut config = f.config.clone();
    config.display_enabled = true;
    f.host.update_config(config);
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut remembered = connect(f.port).await;
        send(&mut remembered, hello("same-id", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        recv_kind(&mut remembered, "welcome").await;
        f.host.set_display_allowed("same-id".into(), true);
        recv_kind(&mut remembered, "displayAccess").await;

        let mut temporary = connect(f.port).await;
        let mut request = hello("same-id", json!({"method":"pin", "pin":f.host.pairing_info().pin}));
        request["remember"] = json!(false);
        send(&mut temporary, request).await;
        recv_kind(&mut temporary, "welcome").await;
        let session = f.host.connected_devices().into_iter().find(|d| !d.remembered).unwrap().session;
        assert!(!f.host.connected_devices().into_iter().find(|d| d.session == session).unwrap().display_allowed);
        f.host.set_display_allowed("same-id".into(), true);
        assert!(!f.host.connected_devices().into_iter().find(|d| d.session == session).unwrap().display_allowed);
        send(&mut temporary, json!({"t":"displays", "id":1})).await;
        assert!(recv_kind(&mut temporary, "displays").await["displays"].as_array().unwrap().is_empty());

        f.host.set_session_display_allowed(session, true);
        assert_eq!(recv_kind(&mut temporary, "displayAccess").await["allowed"], true);
        f.host.set_session_display_allowed(session, false);
        assert_eq!(recv_kind(&mut temporary, "displayAccess").await["allowed"], false);
        assert!(
            f.host.trusted_devices()[0].display_allowed,
            "changing a temporary connection cannot modify a stored grant"
        );
    });
}

#[test]
fn screen_access_is_revoked_before_a_pairing_can_reuse_it() {
    let f = fixture();
    let mut config = f.config.clone();
    config.display_enabled = true;
    f.host.update_config(config);
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("viewer", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        recv_kind(&mut ws, "welcome").await;
        f.host.set_display_allowed("viewer".into(), true);
        recv_kind(&mut ws, "displayAccess").await;
        let mut again = connect(f.port).await;
        send(&mut again, hello("viewer", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        recv_kind(&mut again, "welcome").await;
        assert!(!f.host.trusted_devices()[0].display_allowed);
        send(&mut ws, json!({"t":"displays", "id":1})).await;
        assert!(recv_kind(&mut ws, "displays").await["displays"].as_array().unwrap().is_empty());
    });
}

#[test]
fn screen_video_negotiates_over_plain_websocket_and_stops_before_accepting_late_frames() {
    use std::time::Instant;
    use str0m::change::SdpAnswer;
    use str0m::media::{Direction, MediaKind};
    use str0m::net::{Protocol, Receive};
    use str0m::{Candidate, Event, Input, Output, Rtc};

    let f = fixture();
    let mut config = f.config.clone();
    config.display_enabled = true;
    f.host.update_config(config);
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("video-peer", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        let features = &recv_kind(&mut ws, "welcome").await["features"];
        assert_eq!(features["displayTouch"], true);
        assert_eq!(features["displayTransform"], true);
        f.host.set_display_allowed("video-peer".into(), true);
        recv_kind(&mut ws, "displayAccess").await;
        let session = f.host.connected_devices()[0].session;
        send(&mut ws, json!({"t":"displays", "id":1})).await;
        for _ in 0..100 {
            if f.delegate.display_commands.lock().unwrap().contains(&(session, DisplayCommand::List { request_id: 1 })) { break; }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        f.host.display_sources(session, 1, vec![crate::protocol::DisplayInfo { id: "test".into(), name: "Test".into(), width: 640, height: 360, main: true }], None);
        recv_kind(&mut ws, "displays").await;

        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let local = socket.local_addr().unwrap();
        let mut builder = Rtc::builder();
        builder.codec_config().clear();
        builder.codec_config().add_h264(108.into(), Some(109.into()), true, 0x42e01f);
        let mut receiver = builder.build(Instant::now());
        let mut change = receiver.sdp_api();
        change.add_media(MediaKind::Video, Direction::RecvOnly, None, None, None);
        let (offer, pending) = change.apply().unwrap();
        // Like a phone that has not finished gathering: the Mac gets no
        // candidate in the offer and no second signaling message.
        assert!(!offer.to_sdp_string().contains("a=candidate:"));
        send(&mut ws, json!({"t":"displayStart", "id":2, "displayId":"test", "quality":"auto", "sdp":offer.to_sdp_string()})).await;
        receiver.add_local_candidate(Candidate::host(local, "udp").unwrap());
        while !matches!(receiver.poll_output().unwrap(), Output::Timeout(_)) {}
        let answer = loop {
            let answer = recv_kind(&mut ws, "displayState").await;
            if answer["state"] == "answer" { break answer; }
            assert_ne!(answer["state"], "error", "negotiation failed: {answer}");
        };
        receiver.sdp_api().accept_answer(pending, SdpAnswer::from_sdp_string(answer["sdp"].as_str().unwrap()).unwrap()).unwrap();

        let mut buffer = [0; 2048];
        let mut pulse = tokio::time::interval(Duration::from_millis(20));
        let began = Instant::now();
        let mut generation = None;
        let mut timestamp = 0;
        let received = 'video: loop {
            assert!(began.elapsed() < Duration::from_secs(5), "the encrypted video transport never delivered a frame");
            let deadline = loop {
                match receiver.poll_output().unwrap() {
                    Output::Timeout(deadline) => break deadline,
                    Output::Transmit(packet) => { socket.send_to(&packet.contents, packet.destination).await.unwrap(); }
                    Output::Event(Event::MediaData(data)) => break 'video data.data,
                    _ => {}
                }
            };
            tokio::select! {
                result = socket.recv_from(&mut buffer) => {
                    let (length, source) = result.unwrap();
                    let packet = Receive::new(Protocol::Udp, source, local, &buffer[..length]).unwrap();
                    receiver.handle_input(Input::Receive(Instant::now(), packet)).unwrap();
                }
                _ = pulse.tick() => {
                    send(&mut ws, json!({"t":"displayAlive", "id":2})).await;
                    generation = f.delegate.display_commands.lock().unwrap().iter().find_map(|(owner, command)| {
                        if *owner == session && let DisplayCommand::Start { generation, .. } = command { Some(*generation) } else { None }
                    }).or(generation);
                    if let Some(generation) = generation {
                        // Minimal IDR payload: the transport test verifies
                        // packetization/decryption, not an H.264 decoder.
                        f.host.display_frame(session, generation, vec![0,0,0,1,0x65,0x88,0x84,0x21], timestamp, true);
                        timestamp += 33_333;
                    }
                }
                _ = tokio::time::sleep_until(deadline.into()) => { receiver.handle_input(Input::Timeout(Instant::now())).unwrap(); }
            }
        };
        assert!(!received.is_empty());
        let generation = generation.expect("capture must start only after video negotiation");
        f.host.set_display_target(session, generation, Some(1));
        f.host.set_display_target(session, generation + 1, Some(2));
        let zoom = |id, phase| json!({"t":"displayTransform", "id":id, "x":0.25, "y":0.5, "scale":1.5, "rotation":0, "phase":phase});
        send(&mut ws, zoom(1, "begin")).await;
        send(&mut ws, zoom(2, "change")).await;
        send(&mut ws, zoom(2, "begin")).await;
        send(&mut ws, zoom(2, "end")).await;
        send(&mut ws, json!({"t":"displayTouch", "id":2, "op":"smartZoom", "x":0.25, "y":0.5})).await;
        send(&mut ws, json!({"t":"displayTap", "id":1, "x":0.25, "y":0.5})).await;
        send(&mut ws, json!({"t":"displayTap", "id":2, "x":1.0, "y":0.5})).await;
        send(&mut ws, json!({"t":"displayTouch", "id":2, "op":"dragStart", "x":0.25, "y":-0.1})).await;
        send(&mut ws, json!({"t":"displayTouch", "id":1, "op":"rightClick", "x":0.25, "y":0.5})).await;
        send(&mut ws, json!({"t":"displayTap", "id":2, "x":0.25, "y":0.5})).await;
        send(&mut ws, json!({"t":"displayTouch", "id":2, "op":"dragStart", "x":0.25, "y":0.5})).await;
        send(&mut ws, json!({"t":"displayTouch", "id":2, "op":"move", "x":0.5, "y":0.5})).await;
        send(&mut ws, json!({"t":"ping", "id":986})).await;
        recv_kind(&mut ws, "pong").await;
        let point = DisplayPoint { display_id: 1, x: 0.25, y: 0.5 };
        let moved = DisplayPoint { x: 0.5, ..point };
        f.shared.flush_engine();
        let transform = |kind, phase, value| Synth::Display { point, action: DisplayAction::Gesture { kind, phase, value }, flags: 0 };
        assert_eq!(f.recorder.take(), [
            transform(crate::input::GestureKind::Zoom, 1, 0.5),
            transform(crate::input::GestureKind::Zoom, 4, 0.0),
            transform(crate::input::GestureKind::SmartZoom, 0, 0.0),
            Synth::Display { point, action: DisplayAction::Click(MouseButton::Left, 1), flags: 0 },
            Synth::Display { point, action: DisplayAction::Down, flags: 0 },
            Synth::Display { point: moved, action: DisplayAction::Drag, flags: 0 },
        ]);
        f.host.set_display_target(session, generation, None);
        send(&mut ws, json!({"t":"displayTap", "id":2, "x":0.25, "y":0.5})).await;
        send(&mut ws, json!({"t":"ping", "id":985})).await;
        recv_kind(&mut ws, "pong").await;
        f.shared.flush_engine();
        assert_eq!(f.recorder.take(), [Synth::Display { point: moved, action: DisplayAction::Up, flags: 0 }]);

        f.host.set_display_target(session, generation, Some(1));
        send(&mut ws, json!({"t":"displayTouch", "id":2, "op":"dragStart", "x":0.25, "y":0.5})).await;
        send(&mut ws, json!({"t":"displayStop", "id":1})).await;
        send(&mut ws, json!({"t":"ping", "id":987})).await;
        recv_kind(&mut ws, "pong").await;
        f.shared.flush_engine();
        assert_eq!(f.recorder.take(), [Synth::Display { point, action: DisplayAction::Down, flags: 0 }]);
        assert!(f.host.display_frame(session, generation, vec![0,0,0,1,0x65,0x88,0x84,0x21], timestamp, true), "an old stop cannot cancel the current view");
        send(&mut ws, json!({"t":"displayStop", "id":2})).await;
        loop { if recv_kind(&mut ws, "displayState").await["state"] == "stopped" { break; } }
        assert!(!f.host.display_frame(session, generation, vec![1], timestamp, true));
        assert!(f.delegate.display_commands.lock().unwrap().contains(&(session, DisplayCommand::Stop { generation })));
        f.host.set_display_target(session, generation, Some(1));
        send(&mut ws, json!({"t":"displayTap", "id":2, "x":0.25, "y":0.5})).await;
        send(&mut ws, json!({"t":"ping", "id":988})).await;
        recv_kind(&mut ws, "pong").await;
        f.shared.flush_engine();
        assert_eq!(f.recorder.take(), [Synth::Display { point, action: DisplayAction::Up, flags: 0 }], "stopping must release a drag and reject late taps");

        // A client may reuse its own request ID. Late native failures and
        // cleanup from the prior worker must not cancel that replacement.
        send(&mut ws, json!({"t":"displayStart", "id":2, "displayId":"test", "quality":"auto", "sdp":offer.to_sdp_string()})).await;
        loop {
            let message = recv_kind(&mut ws, "displayState").await;
            if message["id"] == 2 && message["state"] == "connecting" { break; }
        }
        f.host.display_failed(session, generation, "Late failure from the prior capture".into());
        send(&mut ws, json!({"t":"displayStart", "id":99, "displayId":"test", "quality":"auto", "sdp":offer.to_sdp_string()})).await;
        loop {
            let message = recv_kind(&mut ws, "displayState").await;
            if message["id"] == 99 {
                assert_eq!(message["state"], "error");
                assert!(message["message"].as_str().unwrap().contains("already viewing"), "the replacement lost its viewer slot: {message}");
                break;
            }
        }
        send(&mut ws, json!({"t":"displayStop", "id":2})).await;
        loop { if recv_kind(&mut ws, "displayState").await["state"] == "stopped" { break; } }

        // A suspended phone may never deliver Stop. Its lease must still
        // release the viewer slot, even before media negotiation finishes.
        send(&mut ws, json!({"t":"displayStart", "id":3, "displayId":"test", "quality":"auto", "sdp":offer.to_sdp_string()})).await;
        let expired = loop {
            let message = recv_kind(&mut ws, "displayState").await;
            assert_ne!(message["state"], "error", "the prior viewer slot was not released: {message}");
            if message["id"] == 3 && message["state"] == "stopped" { break message; }
        };
        assert!(expired["message"].as_str().unwrap().contains("no longer active"));
        send(&mut ws, json!({"t":"displayStart", "id":4, "displayId":"test", "quality":"auto", "sdp":offer.to_sdp_string()})).await;
        let restarted = recv_kind(&mut ws, "displayState").await;
        assert_eq!(restarted["id"], 4);
        assert_eq!(restarted["state"], "connecting");
        send(&mut ws, json!({"t":"displayStop", "id":4})).await;
    });
}

#[test]
fn existing_pairings_do_not_automatically_gain_screen_access() {
    let device: crate::auth::TrustedDevice = serde_json::from_value(json!({
        "id":"old-phone", "name":"Phone", "model":"Phone", "pairedAt":1,
        "lastSeen":2, "lastAddress":"127.0.0.1"
    }))
    .unwrap();
    assert!(!device.display_allowed);
}

fn latest_display_approval(f: &Fixture) -> crate::api::DisplayApprovalRequest {
    f.delegate
        .events
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find_map(|event| {
            if let HostEvent::DisplayApprovalRequested { request } = event { Some(request.clone()) } else { None }
        })
        .expect("the Mac must receive a separate screen approval request")
}

#[test]
fn requesting_screen_access_cannot_grant_it_and_native_approval_is_bound_to_the_connection() {
    for remembered in [true, false] {
        let f = fixture();
        f.host.set_pin_shown(true);
        f.rt.block_on(async {
            let mut ws = connect(f.port).await;
            let mut request = hello("requesting-phone", json!({"method":"pin", "pin":f.host.pairing_info().pin}));
            request["remember"] = json!(remembered);
            send(&mut ws, request).await;
            recv_kind(&mut ws, "welcome").await;
            send(&mut ws, json!({"t":"displayAccessRequest", "id":7})).await;
            assert_eq!(recv_kind(&mut ws, "displayRequest").await["state"], "pending");
            let request = latest_display_approval(&f);
            assert_eq!(request.remembered, remembered);
            assert_eq!(f.host.pending_display_approvals()[0].id, request.id);
            assert!(!f.host.connected_devices()[0].display_allowed);
            assert!(f.delegate.display_commands.lock().unwrap().is_empty(), "requesting must never begin capture");
            assert!(!f.host.respond_display_approval(request.id + 1, true));
            assert!(f.host.respond_display_approval(request.id, true));
            assert!(f.host.pending_display_approvals().is_empty());
            assert_eq!(recv_kind(&mut ws, "displayAccess").await["allowed"], true);
            assert_eq!(recv_kind(&mut ws, "displayRequest").await["state"], "allowed");
            assert!(f.host.connected_devices()[0].display_allowed);
            assert!(!f.host.respond_display_approval(request.id, true), "an approval can be consumed only once");
            if remembered {
                assert!(f.host.trusted_devices()[0].display_allowed);
            } else {
                assert!(f.host.trusted_devices().is_empty());
            }
        });
    }
}

#[test]
fn screen_approval_cannot_survive_revocation_pause_sleep_repair_or_client_cancellation() {
    for stop in ["revoke", "pause", "sleep", "repair", "cancel"] {
        let f = fixture();
        f.host.set_pin_shown(true);
        f.rt.block_on(async {
            let mut ws = connect(f.port).await;
            send(&mut ws, hello("viewer", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
            recv_kind(&mut ws, "welcome").await;
            send(&mut ws, json!({"t":"displayAccessRequest", "id":5})).await;
            recv_kind(&mut ws, "displayRequest").await;
            let request = latest_display_approval(&f);
            match stop {
                "revoke" => f.host.set_display_allowed("viewer".into(), false),
                "pause" => {
                    f.host.set_paused(true);
                    f.host.set_paused(false);
                }
                "sleep" => {
                    f.host.set_display_awake(false);
                    f.host.set_display_awake(true);
                }
                "repair" => {
                    let mut again = connect(f.port).await;
                    send(&mut again, hello("viewer", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
                    recv_kind(&mut again, "welcome").await;
                }
                "cancel" => {
                    send(&mut ws, json!({"t":"displayAccessCancel", "id":5})).await;
                    recv_kind(&mut ws, "displayRequest").await;
                }
                _ => unreachable!(),
            }
            assert!(!f.host.respond_display_approval(request.id, true), "stale approval survived {stop}");
            assert!(f.host.pending_display_approvals().is_empty(), "stale prompt survived {stop}");
            assert!(!f.host.trusted_devices()[0].display_allowed);
        });
    }
}

#[test]
fn declined_screen_approval_is_rate_limited_across_token_reconnects() {
    let f = fixture();
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("viewer", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        let welcome = recv_kind(&mut ws, "welcome").await;
        send(&mut ws, json!({"t":"displayAccessRequest", "id":5})).await;
        recv_kind(&mut ws, "displayRequest").await;
        assert!(f.host.respond_display_approval(latest_display_approval(&f).id, false));
        assert_eq!(recv_kind(&mut ws, "displayRequest").await["state"], "denied");
        let mut second = connect(f.port).await;
        send(&mut second, hello("viewer", json!({"method":"token", "token":welcome["token"]}))).await;
        recv_kind(&mut second, "welcome").await;
        send(&mut second, json!({"t":"displayAccessRequest", "id":6})).await;
        assert_eq!(recv_kind(&mut second, "displayRequest").await["state"], "error");
        let count = f
            .delegate
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, HostEvent::DisplayApprovalRequested { .. }))
            .count();
        assert_eq!(count, 1);
    });
}

#[test]
fn screen_approval_expires_without_native_interaction() {
    let f = fixture();
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("viewer", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        recv_kind(&mut ws, "welcome").await;
        let session = f.host.connected_devices()[0].session;
        f.shared.displays.request_access(f.shared.clone(), session, 7);
        let request = latest_display_approval(&f);
        tokio::time::pause();
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_secs(61)).await;
        tokio::task::yield_now().await;
        assert!(!f.host.respond_display_approval(request.id, true));
        assert!(!f.host.trusted_devices()[0].display_allowed);
    });
}

#[test]
fn original_pictures_cross_encrypted_data_channels_with_bounded_chunks_and_stop_cleanly() {
    check_hd_transfer(false);
}

#[test]
fn negotiated_hd_patches_follow_their_base_picture_over_the_data_channel() {
    check_hd_transfer(true);
}

fn check_hd_transfer(patches: bool) {
    use std::time::Instant;
    use str0m::change::SdpAnswer;
    use str0m::net::{Protocol, Receive};
    use str0m::{Candidate, Event, Input, Output, Rtc};
    let f = fixture();
    let mut config = f.config.clone();
    config.display_enabled = true;
    f.host.update_config(config);
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("original-peer", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        recv_kind(&mut ws, "welcome").await;
        f.host.set_display_allowed("original-peer".into(), true);
        recv_kind(&mut ws, "displayAccess").await;
        let session = f.host.connected_devices()[0].session;
        send(&mut ws, json!({"t":"displays", "id":1})).await;
        for _ in 0..100 {
            if f.delegate.display_commands.lock().unwrap().contains(&(session, DisplayCommand::List { request_id: 1 })) { break; }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        f.host.display_sources(session, 1, vec![crate::protocol::DisplayInfo { id: "test".into(), name: "Test".into(), width: 1920, height: 1080, main: true }], None);
        recv_kind(&mut ws, "displays").await;
        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let local = socket.local_addr().unwrap();
        let mut receiver = Rtc::builder().build(Instant::now());
        receiver.add_local_candidate(Candidate::host(local, "udp").unwrap());
        while !matches!(receiver.poll_output().unwrap(), Output::Timeout(_)) {}
        let mut change = receiver.sdp_api();
        change.add_channel("cmdpalm.original".into());
        let (offer, pending) = change.apply().unwrap();
        let mut start = json!({"t":"displayStart", "id":2, "displayId":"test", "quality":"original", "sdp":offer.to_sdp_string()});
        if patches { start["patches"] = json!(true); }
        send(&mut ws, start).await;
        let answer = loop {
            let state = recv_kind(&mut ws, "displayState").await;
            assert_ne!(state["state"], "error", "{state}");
            if state["state"] == "answer" { break state; }
        };
        receiver.sdp_api().accept_answer(pending, SdpAnswer::from_sdp_string(answer["sdp"].as_str().unwrap()).unwrap()).unwrap();
        // Larger than the SCTP send buffer: correct delivery requires the
        // sender to honor backpressure rather than enqueueing a whole frame.
        let image: Vec<u8> = (0..300_000).map(|i| (i * 31 + i / 7) as u8).collect();
        // Both arrive while the first picture is in flight. A still screen
        // sends nothing more, so the phone must end on the newest one.
        let skipped: Vec<u8> = image.iter().map(|byte| byte ^ 0x55).collect();
        let newest: Vec<u8> = image.iter().rev().copied().collect();
        let patch = vec![0x57; 32_000];
        let mut pictures: Vec<Vec<u8>> = Vec::new();
        let mut received = Vec::new();
        let mut buffer = [0; 2048];
        let mut pulse = tokio::time::interval(Duration::from_millis(20));
        let began = Instant::now(); let mut generation = None; let mut sent = false;
        while pictures.len() < if patches { 3 } else { 2 } {
            assert!(began.elapsed() < Duration::from_secs(12), "HD picture transfer stalled at {} bytes", received.len());
            let deadline = loop {
                match receiver.poll_output().unwrap() {
                    Output::Timeout(deadline) => break deadline,
                    Output::Transmit(packet) => { socket.send_to(&packet.contents, packet.destination).await.unwrap(); }
                    Output::Event(Event::ChannelData(data)) => {
                        assert!(data.binary); assert!(data.data.len() <= 16 * 1024);
                        let is_patch = pictures.len() == 2;
                        let expected_len = if is_patch { patch.len() } else { image.len() };
                        assert_eq!(&data.data[..4], if is_patch { b"CPAT" } else { b"CPNG" });
                        assert_eq!(u32::from_le_bytes(data.data[8..12].try_into().unwrap()) as usize, expected_len);
                        assert_eq!(u32::from_le_bytes(data.data[12..16].try_into().unwrap()) as usize, received.len());
                        if pictures.is_empty() && received.is_empty() {
                            let generation = generation.unwrap();
                            assert!(f.host.display_frame(session, generation, skipped.clone(), 1, true));
                            assert!(f.host.display_frame(session, generation, newest.clone(), 2, true));
                        }
                        if patches && pictures.len() == 1 && received.is_empty() {
                            assert!(f.host.display_frame(session, generation.unwrap(), patch.clone(), 3, false));
                        }
                        received.extend_from_slice(&data.data[16..]);
                        if received.len() == expected_len { pictures.push(std::mem::take(&mut received)); }
                    }
                    _ => {}
                }
            };
            tokio::select! {
                packet = socket.recv_from(&mut buffer) => {
                    let (size, source) = packet.unwrap();
                    receiver.handle_input(Input::Receive(Instant::now(), Receive::new(Protocol::Udp, source, local, &buffer[..size]).unwrap())).unwrap();
                }
                _ = pulse.tick() => {
                    send(&mut ws, json!({"t":"displayAlive", "id":2})).await;
                    generation = f.delegate.display_commands.lock().unwrap().iter().find_map(|(_, command)| {
                        if let DisplayCommand::Start { generation, original: true, max_dimension, fps, patches: negotiated, .. } = command {
                            assert_eq!(*negotiated, patches);
                            assert_eq!((*max_dimension, *fps), (3840, 4)); Some(*generation)
                        } else { None }
                    }).or(generation);
                    if !sent && let Some(generation) = generation { sent = f.host.display_frame(session, generation, image.clone(), 0, true); }
                }
                _ = tokio::time::sleep_until(deadline.into()) => { receiver.handle_input(Input::Timeout(Instant::now())).unwrap(); }
                message = ws.next() => {
                    if let Some(Ok(Message::Text(text))) = message {
                        let state: Value = serde_json::from_str(&text).unwrap();
                        assert!(!(state["t"] == "displayState" && state["state"] == "stopped"), "{state}");
                    }
                }
            }
        }
        assert!(pictures[0] == image, "encrypted transport must preserve original picture bytes exactly");
        assert!(pictures[1] != skipped, "a picture replaced while waiting must not be sent");
        assert!(pictures[1] == newest, "the newest picture must follow the one in flight");
        if patches { assert_eq!(pictures[2], patch); }
        send(&mut ws, json!({"t":"displayStop", "id":2})).await;
        loop { if recv_kind(&mut ws, "displayState").await["state"] == "stopped" { break; } }
        assert!(!f.host.display_frame(session, generation.unwrap(), image, 1, true));
    });
}

#[test]
fn repeated_display_list_requests_share_one_answer_instead_of_failing() {
    let f = fixture();
    let mut config = f.config.clone();
    config.display_enabled = true;
    f.host.update_config(config);
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("lister", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        recv_kind(&mut ws, "welcome").await;
        f.host.set_display_allowed("lister".into(), true);
        recv_kind(&mut ws, "displayAccess").await;
        let session = f.host.connected_devices()[0].session;
        let lists = |f: &Fixture| {
            let commands = f.delegate.display_commands.lock().unwrap();
            commands.iter().filter(|(_, command)| matches!(command, DisplayCommand::List { .. })).count()
        };
        let display = crate::protocol::DisplayInfo {
            id: "monitor".into(),
            name: "Test".into(),
            width: 1920,
            height: 1080,
            main: true,
        };

        // A second request during the native query receives that query's answer.
        send(&mut ws, json!({"t":"displays", "id":1})).await;
        send(&mut ws, json!({"t":"displays", "id":2})).await;
        send(&mut ws, json!({"t":"ping", "id":1})).await;
        recv_kind(&mut ws, "pong").await;
        assert_eq!(lists(&f), 1, "overlapping requests must not start overlapping native queries");
        f.host.display_sources(session, 1, vec![display.clone()], None);
        let sources = recv_kind(&mut ws, "displays").await;
        assert_eq!(sources["id"], 2, "the answer belongs to the phone's newest request");
        assert_eq!(sources["displays"][0]["id"], "monitor");
        f.host.display_sources(session, 1, vec![], None);

        // A double tap right after an answer still shows the displays.
        send(&mut ws, json!({"t":"displays", "id":3})).await;
        send(&mut ws, json!({"t":"ping", "id":2})).await;
        // A cached list is sent before the pong. Keep it rather than letting
        // recv_kind discard the very response this test is checking.
        let mut cached = None;
        loop {
            let message = recv(&mut ws).await;
            if message["t"] == "displays" {
                cached = Some(message);
            } else if message["t"] == "pong" {
                break;
            }
        }
        // A slow test machine can outlast the repeat window and query again.
        if lists(&f) == 2 {
            f.host.display_sources(session, 3, vec![display], None);
        }
        let repeated = match cached {
            Some(message) => message,
            None => recv_kind(&mut ws, "displays").await,
        };
        assert_eq!(repeated["id"], 3);
        assert_eq!(repeated["displays"][0]["id"], "monitor", "a repeated request must never hide the displays");
    });
}

#[test]
fn display_start_during_a_list_refresh_keeps_the_displays_already_offered() {
    let f = fixture();
    let mut config = f.config.clone();
    config.display_enabled = true;
    f.host.update_config(config);
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("refresher", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        recv_kind(&mut ws, "welcome").await;
        f.host.set_display_allowed("refresher".into(), true);
        recv_kind(&mut ws, "displayAccess").await;
        let session = f.host.connected_devices()[0].session;
        let lists = || {
            let commands = f.delegate.display_commands.lock().unwrap();
            commands.iter().filter(|(_, command)| matches!(command, DisplayCommand::List { .. })).count()
        };
        let display = crate::protocol::DisplayInfo {
            id: "monitor".into(),
            name: "Test".into(),
            width: 1920,
            height: 1080,
            main: true,
        };

        send(&mut ws, json!({"t":"displays", "id":1})).await;
        for _ in 0..100 {
            if lists() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        f.host.display_sources(session, 1, vec![display], None);
        recv_kind(&mut ws, "displays").await;

        tokio::time::sleep(Duration::from_millis(350)).await;
        send(&mut ws, json!({"t":"displays", "id":2})).await;
        for _ in 0..100 {
            if lists() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(lists(), 2, "the refresh must start a second native query that stays unanswered");

        let offer = "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\n";
        send(&mut ws, json!({"t":"displayStart", "id":3, "displayId":"monitor", "quality":"auto", "sdp":offer})).await;
        let state = recv_kind(&mut ws, "displayState").await;
        assert_eq!(state["state"], "connecting", "{state}");
        send(&mut ws, json!({"t":"displayStop", "id":3})).await;
        loop {
            if recv_kind(&mut ws, "displayState").await["state"] == "stopped" {
                break;
            }
        }
    });
}

#[test]
fn pin_pairing_then_token_reconnect() {
    let f = fixture();
    let pin = f.host.pairing_info().pin;
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone-1", json!({"method": "pin", "pin": pin}))).await;
        assert_eq!(recv(&mut ws).await["reason"], "pinClosed", "the PIN only works while the Mac shows it");
    });
    f.host.set_pin_shown(true);
    let token = f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone-1", json!({"method": "pin", "pin": "000001"}))).await;
        assert_eq!(recv(&mut ws).await["reason"], "wrongPin");

        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone-1", json!({"method": "pin", "pin": pin}))).await;
        let welcome = recv(&mut ws).await;
        assert_eq!(welcome["t"], "welcome");
        assert_eq!(welcome["host"]["name"], "Test Mac");
        assert!(welcome["deck"]["pages"].as_array().unwrap().len() >= 2);
        welcome["token"].as_str().unwrap().to_string()
    });
    assert_ne!(f.host.pairing_info().pin, pin, "PIN is single-use");
    assert_eq!(f.host.trusted_devices().len(), 1);

    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone-1", json!({"method": "token", "token": token}))).await;
        let welcome = recv(&mut ws).await;
        assert_eq!(welcome["t"], "welcome");
        assert!(welcome.get("token").is_none(), "no new token on reconnect");

        send(&mut ws, json!({"t": "ping", "id": 7})).await;
        assert_eq!(recv_kind(&mut ws, "pong").await["id"], 7);

        send(&mut ws, json!({"t": "apps"})).await;
        assert_eq!(recv_kind(&mut ws, "apps").await["apps"][0]["name"], "Safari");

        send(&mut ws, json!({"t": "clipboardGet"})).await;
        assert_eq!(recv_kind(&mut ws, "clipboard").await["text"], "from mac");

        send(&mut ws, json!({"t": "action", "id": 3, "action": {"kind": "shell", "command": "true"}})).await;
        let result = recv_kind(&mut ws, "actionResult").await;
        assert_eq!(result["ok"], false, "shell is off by default");

        send(&mut ws, json!({"t": "action", "id": 4, "action": {"kind": "app", "id": "com.apple.Safari"}})).await;
        assert_eq!(recv_kind(&mut ws, "actionResult").await["ok"], true);

        // Clicks are limited to 1–3, so the Mac can't read this one.
        send(&mut ws, json!({"t": "action", "id": 5, "action": {"kind": "mouse", "button": "left", "clicks": 300}}))
            .await;
        let result = recv_kind(&mut ws, "actionResult").await;
        assert_eq!(
            (&result["id"], &result["ok"]),
            (&json!(5), &json!(false)),
            "an unreadable action is still answered"
        );
        send(&mut ws, json!({"t": "deckSave", "deck": {"version": 1, "pages": "none"}})).await;
        assert_eq!(recv_kind(&mut ws, "notice").await["code"], "deck");
    });
    assert_eq!(f.delegate.opened.lock().unwrap().as_slice(), ["com.apple.Safari"]);

    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone-2", json!({"method": "token", "token": "forged"}))).await;
        assert_eq!(recv(&mut ws).await["reason"], "unknown");
    });
}

#[test]
fn combos_from_the_wire_reach_the_engine_and_release_on_disconnect() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("ipad", json!({"method": "pair", "code": code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        // Hold ⌘ like a finger resting on the key, then tap Q.
        send(&mut ws, json!({"t": "key", "code": KEY_COMMAND, "down": true})).await;
        send(&mut ws, json!({"t": "tap", "code": KEY_Q})).await;
        // A click while ⌘ is held must carry the flag and must not release it.
        send(&mut ws, json!({"t": "button", "button": "left", "op": "click"})).await;
        send(&mut ws, json!({"t": "ping", "id": 1})).await;
        recv_kind(&mut ws, "pong").await;
        drop(ws);
    });
    std::thread::sleep(Duration::from_millis(300));
    let events = f.recorder.take();
    let q_down =
        events.iter().find(|e| matches!(e, Synth::Key { code, down: true, .. } if *code == KEY_Q)).expect("Q pressed");
    let Synth::Key { flags: q_flags, .. } = q_down else { unreachable!() };
    assert!(q_flags & flags::COMMAND != 0, "{events:?}");
    let click = events.iter().find(|e| matches!(e, Synth::Button { down: true, .. })).expect("clicked");
    let Synth::Button { flags: click_flags, .. } = click else { unreachable!() };
    assert!(click_flags & flags::COMMAND != 0, "⌘-click");
    let released = events.iter().rposition(
        |e| matches!(e, Synth::Flags { code, flags } if *code == KEY_COMMAND && flags & flags::COMMAND == 0),
    );
    let clicked = events.iter().position(|e| matches!(e, Synth::Button { down: false, .. })).unwrap();
    assert!(released.is_some_and(|r| r > clicked), "⌘ released only after the click, on disconnect: {events:?}");
}

#[test]
fn approval_flow() {
    let f = fixture();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("guest", json!({"method": "approve"}))).await;
        assert_eq!(recv(&mut ws).await["t"], "pending");
        let request = loop {
            let found = f.delegate.events.lock().unwrap().iter().find_map(|e| match e {
                HostEvent::ApprovalRequested { request } => Some(request.clone()),
                _ => None,
            });
            if let Some(request) = found {
                break request;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        assert_eq!(request.device_name, "Test Phone");
        f.host.respond_approval(request.id, true);
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        assert_eq!(f.host.connected_devices().len(), 1);

        f.host.forget_device("guest".into());
        let bye = recv_kind(&mut ws, "bye").await;
        assert!(bye.get("reconnect").is_none(), "a removed device must not reconnect on its own");
    });
    assert!(f.host.trusted_devices().is_empty());
}

#[test]
fn stopping_the_host_tells_a_phone_waiting_for_approval() {
    let f = fixture();
    let (mut ws, request) = f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("waiting", json!({"method": "approve"}))).await;
        assert_eq!(recv(&mut ws).await["t"], "pending");
        let request = loop {
            let found = f.delegate.events.lock().unwrap().iter().find_map(|e| match e {
                HostEvent::ApprovalRequested { request } => Some(request.clone()),
                _ => None,
            });
            if let Some(request) = found {
                break request;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        (ws, request)
    });
    // Shutting the host's runtime down inside the test runtime would panic.
    f.host.stop();
    f.rt.block_on(async {
        let bye = recv_kind(&mut ws, "bye").await;
        assert_eq!(bye["reason"], "The Mac stopped sharing.");
        assert_eq!(bye["reconnect"], true);
    });
    let ended = f
        .delegate
        .events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| matches!(e, HostEvent::ApprovalEnded { id } if *id == request.id))
        .count();
    assert_eq!(ended, 1);
}

#[test]
fn serves_the_web_client_and_guards_icons() {
    let f = fixture();
    f.rt.block_on(async {
        let port = f.port;
        let get_from = |host: String, path: &'static str| async move {
            let mut tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            tcp.write_all(format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes())
                .await
                .unwrap();
            let mut out = Vec::new();
            tcp.read_to_end(&mut out).await.unwrap();
            String::from_utf8_lossy(&out).into_owned()
        };
        let get = |path: &'static str| get_from(format!("127.0.0.1:{port}"), path);
        assert!(get_from(format!("test.local:{port}"), "/").await.starts_with("HTTP/1.1 200"));
        let rebound = get_from(format!("attacker.example:{port}"), "/api/info").await;
        assert!(rebound.starts_with("HTTP/1.1 421"), "names that could be DNS-rebound are refused: {rebound}");
        let mut tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        tcp.write_all(b"GET /api/info HTTP/1.1\r\nConnection: close\r\n\r\n").await.unwrap();
        let mut out = Vec::new();
        tcp.read_to_end(&mut out).await.unwrap();
        assert!(out.starts_with(b"HTTP/1.1 421"), "requests without a Host header are refused");
        let index = get("/").await;
        assert!(index.starts_with("HTTP/1.1 200"), "{index}");
        assert!(index.contains("Cache-Control: no-cache") && index.contains("<title>CmdPalm"));
        let route = get("/settings").await;
        assert!(route.contains("<title>CmdPalm"), "client routes get the app shell");
        let asset = get("/assets/app-1234.js").await;
        assert!(asset.contains("immutable"));
        assert!(get("/assets/missing.js").await.starts_with("HTTP/1.1 404"));
        assert!(get("/../../etc/passwd").await.starts_with("HTTP/1.1 404"));
        assert!(get("/api/icon?id=com.apple.Safari&k=bogus").await.starts_with("HTTP/1.1 403"));
        let info = get("/api/info").await;
        assert!(info.contains("\"name\":\"Test Mac\""));
        assert!(get("/cmdpalm.crt").await.starts_with("HTTP/1.1 200"));
    });
}

#[test]
fn active_app_is_sent_only_to_devices_that_follow_it() {
    let f = fixture();
    f.host.set_pin_shown(true);
    f.host.set_active_app(Some("com.apple.finder".into()));
    f.rt.block_on(async {
        let mut following = connect(f.port).await;
        send(&mut following, hello("following", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        assert_eq!(recv_kind(&mut following, "welcome").await["features"]["activeApp"], true);
        let mut other = connect(f.port).await;
        send(&mut other, hello("other", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        recv_kind(&mut other, "welcome").await;

        send(&mut following, json!({"t":"followActiveApp","enabled":true})).await;
        assert_eq!(recv_kind(&mut following, "activeApp").await["appId"], "com.apple.finder");
        f.host.set_active_app(Some("com.apple.Safari".into()));
        assert_eq!(recv_kind(&mut following, "activeApp").await["appId"], "com.apple.Safari");
        send(&mut other, json!({"t":"ping","id":1})).await;
        assert_eq!(recv(&mut other).await, json!({"t":"pong","id":1}));

        send(&mut following, json!({"t":"followActiveApp","enabled":false})).await;
        send(&mut following, json!({"t":"ping","id":2})).await;
        assert_eq!(recv(&mut following).await, json!({"t":"pong","id":2}));
        f.host.set_active_app(None);
        send(&mut following, json!({"t":"ping","id":3})).await;
        assert_eq!(recv(&mut following).await, json!({"t":"pong","id":3}));
        send(&mut following, json!({"t":"followActiveApp","enabled":true})).await;
        assert_eq!(recv_kind(&mut following, "activeApp").await["appId"], Value::Null);
    });
}

#[test]
fn finding_the_pointer_needs_no_viewing_lease_and_never_posts_input() {
    let f = fixture();
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("pointer-peer", json!({"method":"pin","pin":f.host.pairing_info().pin}))).await;
        let welcome = recv_kind(&mut ws, "welcome").await;
        assert_eq!(welcome["features"]["display"], false);
        assert_eq!(welcome["features"]["findPointer"], true);

        let action = json!({"kind":"system","name":"findPointer"});
        send(&mut ws, json!({"t":"action","id":1,"action":action})).await;
        let reply = recv_kind(&mut ws, "actionResult").await;
        assert_eq!(reply["id"], 1);
        assert_eq!(reply["ok"], true);
        f.host.set_paused(true);
        send(&mut ws, json!({"t":"action","id":2,"action":action})).await;
        let reply = recv_kind(&mut ws, "actionResult").await;
        assert_eq!(reply["id"], 2);
        assert_eq!(reply["ok"], false);
    });
    assert_eq!(f.delegate.calls.lock().unwrap().as_slice(), [("native FindPointer".into(), 0)]);
    assert!(f.recorder.take().is_empty());
    assert!(f.delegate.display_commands.lock().unwrap().is_empty());
}

#[test]
fn app_windows_can_move_without_screen_access_and_obey_pause() {
    let f = fixture();
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("window-peer", json!({"method":"pin","pin":f.host.pairing_info().pin}))).await;
        let welcome = recv_kind(&mut ws, "welcome").await;
        assert_eq!(welcome["features"]["display"], false);
        assert_eq!(welcome["features"]["windowMoves"], true);

        send(&mut ws, json!({"t":"windowDisplays","id":12})).await;
        let reply = recv_kind(&mut ws, "windowDisplays").await;
        assert_eq!(reply["id"], 12);
        assert_eq!(reply["displays"][0]["id"], "external");
        assert!(reply.get("currentDisplayId").is_none());

        send(&mut ws, json!({"t":"windowDisplays","id":15,"appId":"com.apple.Safari"})).await;
        let reply = recv_kind(&mut ws, "windowDisplays").await;
        assert_eq!(reply["id"], 15);
        assert_eq!(reply["currentDisplayId"], "built-in");

        send(&mut ws, json!({"t":"moveWindow","id":13,"appId":"com.apple.Safari","displayId":"external"})).await;
        let reply = recv_kind(&mut ws, "actionResult").await;
        assert_eq!(reply["id"], 13);
        assert_eq!(reply["ok"], true);
        assert_eq!(f.delegate.calls.lock().unwrap().as_slice(), [("move com.apple.Safari to external".into(), 0)]);

        f.host.set_paused(true);
        send(&mut ws, json!({"t":"moveWindow","id":14,"appId":"com.apple.Safari","displayId":"external"})).await;
        let reply = recv_kind(&mut ws, "actionResult").await;
        assert_eq!(reply["id"], 14);
        assert_eq!(reply["ok"], false);
        assert_eq!(f.delegate.calls.lock().unwrap().len(), 1);

        send(&mut ws, json!({"t":"windowDisplays","id":16,"appId":"com.apple.Safari"})).await;
        let reply = recv_kind(&mut ws, "windowDisplays").await;
        assert_eq!(reply["id"], 16);
        assert_eq!(reply["displays"].as_array().unwrap().len(), 2);
        assert!(reply.get("currentDisplayId").is_none());
    });
}

#[test]
fn names_new_home_screen_installations_after_the_current_mac() {
    let f = fixture();
    f.host.set_pin_shown(true);
    std::fs::write(
        std::path::Path::new(&f.config.web_root).join("manifest.webmanifest"),
        r#"{"id":"/","name":"CmdPalm","short_name":"CmdPalm","start_url":"/","display":"standalone"}"#,
    )
    .unwrap();
    f.rt.block_on(async {
        let port = f.port;
        let get = |path: &'static str, etag: String| async move {
            let mut tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let request = format!(
                "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nIf-None-Match: {etag}\r\n\r\n"
            );
            tcp.write_all(request.as_bytes()).await.unwrap();
            let mut output = String::new();
            tcp.read_to_string(&mut output).await.unwrap();
            output
        };
        let manifest_path = "/manifest.webmanifest";
        let first = get(manifest_path, "\"old\"".into()).await;
        let (head, body) = first.split_once("\r\n\r\n").unwrap();
        let etag = head.lines().find_map(|line| line.strip_prefix("ETag: ")).unwrap();
        let manifest: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(manifest["name"], "Test Mac · CmdPalm");
        assert_eq!(manifest["short_name"], "Test Mac");
        assert_eq!(manifest["id"], "/");
        assert_eq!(manifest["start_url"], "/");
        assert!(get(manifest_path, etag.into()).await.starts_with("HTTP/1.1 304"));

        let mut config = f.config.clone();
        config.computer_name = "Studio \"M2\"".into();
        f.host.update_config(config);
        let updated = get(manifest_path, etag.into()).await;
        assert!(updated.starts_with("HTTP/1.1 200"));
        let manifest: serde_json::Value = serde_json::from_str(updated.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(manifest["name"], "Studio \"M2\" · CmdPalm");

        for (index, (name, label)) in [
            ("Rahat's MacBook Pro", "Rah…Book Pro"),
            ("Rahat's Mac Pro", "Rah…Mac Pro"),
            ("Rahat's Mac mini", "Rah…Mac mini"),
            ("Me\u{301}lanie's editing workstation", "Me\u{301}l…kstation"),
        ]
        .into_iter()
        .enumerate()
        {
            let mut config = f.config.clone();
            config.computer_name = name.into();
            f.host.update_config(config);
            let response = get(manifest_path, String::new()).await;
            let manifest: serde_json::Value = serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
            assert_eq!(manifest["name"], format!("{label} · CmdPalm"));
            assert_eq!(manifest["short_name"], label);
            assert_eq!(manifest["id"], "/");
            assert_eq!(manifest["start_url"], "/");

            let info = get("/api/info", String::new()).await;
            let info: serde_json::Value = serde_json::from_str(info.split_once("\r\n\r\n").unwrap().1).unwrap();
            assert_eq!(info["name"], name);
            assert_eq!(info["homeScreenName"], label);

            let mut ws = connect(port).await;
            send(
                &mut ws,
                hello(&format!("mac-label-{index}"), json!({"method":"pin","pin":f.host.pairing_info().pin})),
            )
            .await;
            let welcome = recv_kind(&mut ws, "welcome").await;
            assert_eq!(welcome["host"]["name"], name);
            assert_eq!(welcome["host"]["homeScreenName"], label);
        }
    });
}

#[test]
fn serves_gzip_web_assets_only_when_accepted() {
    let f = fixture();
    f.rt.block_on(async {
        let port = f.port;
        let get = |path: &'static str, headers: String| async move {
            let mut tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            tcp.write_all(
                format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n{headers}\r\n")
                    .as_bytes(),
            )
            .await
            .unwrap();
            let mut out = Vec::new();
            tcp.read_to_end(&mut out).await.unwrap();
            let split = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
            (String::from_utf8_lossy(&out[..split]).into_owned(), out[split + 4..].to_vec())
        };

        let (gzip_head, gzip_body) = get("/assets/app-1234.js", "Accept-Encoding: gzip, br\r\n".into()).await;
        assert!(gzip_head.starts_with("HTTP/1.1 200"), "{gzip_head}");
        assert!(gzip_head.contains("Content-Encoding: gzip"));
        assert!(gzip_head.contains("Content-Type: text/javascript; charset=utf-8"));
        assert!(gzip_head.contains("Vary: Accept-Encoding"));
        assert!(gzip_head.contains("Cache-Control: public, max-age=31536000, immutable"));
        assert_eq!(gzip_body, b"compressed fixture bytes");
        assert!(gzip_head.contains(&format!("Content-Length: {}", gzip_body.len())));
        let gzip_etag = gzip_head
            .split("\r\n")
            .find_map(|line| line.strip_prefix("ETag: "))
            .expect("gzip response has an ETag")
            .to_string();

        let (split_head, split_body) =
            get("/assets/app-1234.js", "Accept-Encoding: br\r\nAccept-Encoding: gzip\r\n".into()).await;
        assert!(split_head.contains("Content-Encoding: gzip"), "{split_head}");
        assert_eq!(split_body, b"compressed fixture bytes");
        let (star_head, star_body) = get("/assets/app-1234.js", "Accept-Encoding: identity;q=0, *\r\n".into()).await;
        assert!(star_head.contains("Content-Encoding: gzip"), "{star_head}");
        assert_eq!(star_body, b"compressed fixture bytes");

        let (identity_head, identity_body) = get("/assets/app-1234.js", String::new()).await;
        assert!(identity_head.starts_with("HTTP/1.1 200"), "{identity_head}");
        assert!(identity_head.contains("Vary: Accept-Encoding"));
        assert!(!identity_head.contains("Content-Encoding:"));
        assert_eq!(identity_body, b"console.log(1)");
        let identity_etag = identity_head
            .split("\r\n")
            .find_map(|line| line.strip_prefix("ETag: "))
            .expect("identity response has an ETag");
        assert_ne!(identity_etag, gzip_etag);

        let (off_head, off_body) = get("/assets/app-1234.js", "Accept-Encoding: gzip;q=0\r\n".into()).await;
        assert!(!off_head.contains("Content-Encoding:"));
        assert_eq!(off_body, b"console.log(1)");

        let (shell_head, shell_body) = get("/", "Accept-Encoding: gzip\r\n".into()).await;
        assert!(shell_head.starts_with("HTTP/1.1 200"), "{shell_head}");
        assert!(shell_head.contains("Vary: Accept-Encoding"));
        assert!(!shell_head.contains("Content-Encoding:"));
        assert_eq!(shell_body, b"<!doctype html><title>CmdPalm</title>");

        let (direct_head, _) = get("/assets/app-1234.js.gz", "Accept-Encoding: gzip\r\n".into()).await;
        assert!(direct_head.starts_with("HTTP/1.1 404"), "{direct_head}");

        for condition in [
            format!("If-None-Match: {gzip_etag}\r\n"),
            format!("If-None-Match: {identity_etag}, W/{gzip_etag}\r\n"),
            format!("If-None-Match: {identity_etag}\r\nIf-None-Match: W/{gzip_etag}\r\n"),
            "If-None-Match: *\r\n".into(),
        ] {
            let (not_modified, empty) =
                get("/assets/app-1234.js", format!("Accept-Encoding: gzip\r\n{condition}")).await;
            assert!(not_modified.starts_with("HTTP/1.1 304"), "{not_modified}");
            assert!(not_modified.contains("Vary: Accept-Encoding"));
            assert!(not_modified.contains(&format!("ETag: {gzip_etag}")));
            assert!(!not_modified.contains("Content-Length:"));
            assert!(empty.is_empty());
        }

        let (other_encoding, body) = get("/assets/app-1234.js", format!("If-None-Match: W/{gzip_etag}\r\n")).await;
        assert!(other_encoding.starts_with("HTTP/1.1 200"), "{other_encoding}");
        assert_eq!(body, b"console.log(1)");
    });
}

#[test]
fn pause_refuses_everything_that_acts_on_the_mac() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        f.host.set_paused(true);
        assert_eq!(recv_kind(&mut ws, "paused").await["paused"], true);

        send(&mut ws, json!({"t": "action", "id": 1, "action": {"kind": "app", "id": "com.apple.Safari"}})).await;
        let result = recv_kind(&mut ws, "actionResult").await;
        assert_eq!(result["ok"], false);
        send(&mut ws, json!({"t": "clipboardGet"})).await;
        assert_eq!(recv_kind(&mut ws, "notice").await["code"], "paused");
        send(&mut ws, json!({"t": "text", "text": "hello", "mode": "unicode"})).await;
        assert_eq!(recv_kind(&mut ws, "notice").await["code"], "paused");
        send(&mut ws, json!({"t": "ping", "id": 2})).await;
        recv_kind(&mut ws, "pong").await;

        f.host.set_paused(false);
        recv_kind(&mut ws, "paused").await;
        send(&mut ws, json!({"t": "action", "id": 3, "action": {"kind": "app", "id": "com.apple.Safari"}})).await;
        assert_eq!(recv_kind(&mut ws, "actionResult").await["ok"], true);
    });
    assert_eq!(
        f.delegate.opened.lock().unwrap().as_slice(),
        ["com.apple.Safari"],
        "only the action after resuming ran"
    );
    assert!(!f.recorder.take().iter().any(|e| matches!(e, Synth::Text { .. })), "paused text is never typed");
}

#[test]
fn disconnect_and_restart_tell_the_phone_whether_to_come_back() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    let token = f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, json!({"t": "hello", "v": 1, "device": {"id": "tab", "name": "Tab", "model": "iPad"}, "auth": {"method": "pair", "code": code}, "remember": true})).await;
        let welcome = recv(&mut ws).await;
        let session = f.host.connected_devices()[0].session;
        f.host.disconnect(session);
        let bye = recv_kind(&mut ws, "bye").await;
        assert!(bye.get("reconnect").is_none(), "{bye}");
        welcome["token"].as_str().unwrap().to_string()
    });
    let mut ws = f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("tab", json!({"method": "token", "token": token}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        ws
    });
    f.host.stop();
    f.rt.block_on(async {
        assert_eq!(recv_kind(&mut ws, "bye").await["reconnect"], true);
    });
}

#[test]
fn only_local_host_names_are_served() {
    use crate::server::local_host;
    for ok in [
        "192.168.1.5:8790",
        "127.0.0.1",
        "[::1]:8790",
        "[fd7a:115c:a1e0::1]:8790",
        "localhost:8790",
        "Studio.local:8790",
        "studio.local.",
        "studio:8790",
        "studio.home.arpa",
        "studio.internal:8790",
    ] {
        assert!(local_host(ok), "{ok}");
    }
    for bad in [
        "evil.example:8790",
        "local",
        ".local",
        "studio.local.evil.example",
        "[evil]:80",
        "[::1]evil.example",
        "[::1]:port",
        "localhost.evil.example",
        "studio.ts.net",
        "studio.local.evil.example:8790",
        "home.arpa",
        "internal",
        "studio..local",
        "stu_dio",
        "",
    ] {
        assert!(!local_host(bad), "{bad}");
    }
}

#[test]
fn trusts_forwarded_headers_only_from_an_allowed_proxy_on_this_mac() {
    use crate::server::{client, parse_head};
    let head = b"GET /ws HTTP/1.1\r\nHost: mac.example.com\r\nX-Forwarded-For: 10.0.0.9, 10.8.0.3\r\nX-Forwarded-Proto: https\r\nX-Forwarded-Host: mac.example.com\r\n";
    let request = parse_head(head).unwrap();
    let loopback: std::net::IpAddr = "127.0.0.1".parse().unwrap();
    let phone: std::net::IpAddr = "10.8.0.3".parse().unwrap();
    let proxied = client(&request, loopback, false, true);
    assert_eq!(proxied.address, phone, "the proxy's own entry is the last one");
    assert!(proxied.secure);
    assert_eq!(proxied.host, Some("mac.example.com"));

    let off = client(&request, loopback, false, false);
    assert_eq!(off.address, loopback, "forwarded headers are ignored unless allowed");
    assert!(!off.secure);

    let lan: std::net::IpAddr = "192.168.1.20".parse().unwrap();
    let direct = client(&request, lan, false, true);
    assert_eq!(direct.address, lan, "a device on the network can't claim another address");
    assert!(!direct.secure);

    let appended = parse_head(b"GET /ws HTTP/1.1\r\nHost: 127.0.0.1:8790\r\nX-Forwarded-For: 10.0.0.9, 10.8.0.3\r\nX-Forwarded-Proto: http, https\r\nX-Forwarded-Host: evil.example, mac.example.com\r\n").unwrap();
    let appended = client(&appended, loopback, false, true);
    assert_eq!(appended.host, Some("mac.example.com"), "the phone can't choose the host by sending its own header");
    assert!(appended.secure);

    let ported = parse_head(b"GET / HTTP/1.1\r\nHost: mac.local\r\nX-Forwarded-For: [fd00::9]:51234\r\n").unwrap();
    assert_eq!(client(&ported, loopback, false, true).address, "fd00::9".parse::<std::net::IpAddr>().unwrap());

    let plain = parse_head(b"GET / HTTP/1.1\r\nHost: 127.0.0.1:8790\r\n").unwrap();
    assert_eq!(client(&plain, "::1".parse().unwrap(), true, true).address, "::1".parse::<std::net::IpAddr>().unwrap());
}

#[test]
fn works_behind_a_reverse_proxy_when_allowed() {
    let f = fixture();
    let mut config = f.config.clone();
    config.link_host = LinkHost::Custom { address: "https://mac.example.com".into() };
    f.host.update_config(config.clone());
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    let port = f.port;
    let get = |extra: &'static str| async move {
        let mut tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let head = format!("GET /api/info HTTP/1.1\r\n{extra}Connection: close\r\n\r\n");
        tcp.write_all(head.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        tcp.read_to_end(&mut out).await.unwrap();
        String::from_utf8_lossy(&out).into_owned()
    };
    let proxied = "Host: mac.example.com\r\nX-Forwarded-For: 10.8.0.3\r\nX-Forwarded-Proto: https\r\n";
    f.rt.block_on(async {
        let info = get(proxied).await;
        assert!(info.contains("\"secure\":false"), "not believed until allowed: {info}");
    });
    config.allow_local_proxy = true;
    f.host.update_config(config);
    f.rt.block_on(async {
        let info = get(proxied).await;
        assert!(info.starts_with("HTTP/1.1 200") && info.contains("\"secure\":true"), "{info}");
        let rewritten =
            get("Host: 127.0.0.1:8790\r\nX-Forwarded-For: 10.8.0.3\r\nX-Forwarded-Host: evil.example\r\n").await;
        assert!(rewritten.starts_with("HTTP/1.1 421"), "forwarded names are checked too: {rewritten}");

        let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let request = tokio_tungstenite::tungstenite::http::Request::builder()
            .uri(format!("ws://127.0.0.1:{port}/ws"))
            .header("Host", "mac.example.com")
            .header("Origin", "https://mac.example.com")
            .header("X-Forwarded-For", "fd00:8::42")
            .header("X-Forwarded-Proto", "https")
            .header("Connection", "Upgrade")
            .header("Upgrade", "websocket")
            .header("Sec-WebSocket-Version", "13")
            .header("Sec-WebSocket-Key", tokio_tungstenite::tungstenite::handshake::client::generate_key())
            .body(())
            .unwrap();
        let (mut ws, _) = tokio_tungstenite::client_async(request, tcp).await.unwrap();
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        let welcome = recv(&mut ws).await;
        assert_eq!(welcome["t"], "welcome");
        assert_eq!(welcome["features"]["secure"], true, "HTTPS ended at the proxy still counts");
    });
    let device = &f.host.connected_devices()[0];
    assert_eq!(device.address, "fd00:8::42");
    assert!(device.secure);
}

#[test]
fn a_proxy_on_ipv6_loopback_gets_the_proxy_limit() {
    use crate::server::ConnectionSlot;
    let f = fixture();
    let mut config = f.config.clone();
    config.allow_local_proxy = true;
    let engine = InputEngine::spawn(SharedRecorder::default, Box::new(|_| {}));
    let shared = Arc::new(Shared::new(config, f.delegate.clone(), &engine, Box::new(|| true)));
    let loopback: std::net::IpAddr = "::1".parse().unwrap();
    let slots: Vec<_> = std::iter::from_fn(|| ConnectionSlot::take(&shared, loopback)).take(100).collect();
    assert_eq!(slots.len(), 64);
}

#[test]
fn phones_on_one_ipv6_network_get_their_own_connections() {
    use crate::server::ConnectionSlot;
    let f = fixture();
    let engine = InputEngine::spawn(SharedRecorder::default, Box::new(|_| {}));
    let shared = Arc::new(Shared::new(f.config.clone(), f.delegate.clone(), &engine, Box::new(|| true)));
    let take = |address: &str| {
        let address: std::net::IpAddr = address.parse().unwrap();
        std::iter::from_fn(|| ConnectionSlot::take(&shared, address)).take(100).collect::<Vec<_>>()
    };
    let first = take("fd00::5");
    assert_eq!(first.len(), 16);
    let second = take("fd00::6");
    assert_eq!(second.len(), 16, "a second phone in the same /64 isn't refused");
    let rest: Vec<_> = (7..20).flat_map(|host| take(&format!("fd00::{host}"))).collect();
    assert_eq!(rest.len(), 32, "one /64 can't take every connection");
    let other = take("fd01::5");
    assert_eq!(other.len(), 16);
    drop(first);
    assert_eq!(take("fd00::5").len(), 16, "closed connections free their slots");
}

#[test]
fn requests_with_a_body_are_refused() {
    let f = fixture();
    f.rt.block_on(async {
        let mut tcp = TcpStream::connect(("127.0.0.1", f.port)).await.unwrap();
        let smuggled = "GET /api/info HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 44\r\n\r\nGET /api/info HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
        tcp.write_all(smuggled.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        tcp.read_to_end(&mut out).await.unwrap();
        let out = String::from_utf8_lossy(&out);
        assert!(out.starts_with("HTTP/1.1 400"), "{out}");
        assert_eq!(out.matches("HTTP/1.1").count(), 1, "the body is never read as a request: {out}");
    });
}

#[test]
fn abandoned_approval_requests_back_off() {
    let f = fixture();
    let ended =
        || f.delegate.events.lock().unwrap().iter().filter(|e| matches!(e, HostEvent::ApprovalEnded { .. })).count();
    f.rt.block_on(async {
        for attempt in 1..=3 {
            let mut ws = connect(f.port).await;
            send(&mut ws, hello("pest", json!({"method": "approve"}))).await;
            assert_eq!(recv(&mut ws).await["t"], "pending");
            drop(ws);
            while ended() < attempt {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("pest", json!({"method": "approve"}))).await;
        let denied = recv(&mut ws).await;
        assert_eq!(denied["reason"], "blocked", "{denied}");
        assert!(denied["retryAfter"].as_u64().is_some());
    });
}

#[test]
fn custom_pairing_addresses() {
    use crate::host::custom_link;
    let pair = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
    assert_eq!(
        custom_link("https://Mac.example.com/", 8790),
        pair("https://Mac.example.com", "https://Mac.example.com"),
        "a URL keeps its own port, so a proxy on 443 works"
    );
    assert_eq!(custom_link(" studio.lan ", 8790), pair("http://studio.lan:8790", "https://studio.lan:8790"));
    assert_eq!(custom_link("studio.lan:9000", 8790), pair("http://studio.lan:9000", "https://studio.lan:9000"));
    assert_eq!(custom_link("http://10.0.0.2:8790", 1), pair("http://10.0.0.2:8790", "https://10.0.0.2:8790"));
    assert_eq!(
        custom_link("fd7a:115c:a1e0::1", 8790),
        pair("http://[fd7a:115c:a1e0::1]:8790", "https://[fd7a:115c:a1e0::1]:8790")
    );
    assert_eq!(custom_link("[::1]", 8790), pair("http://[::1]:8790", "https://[::1]:8790"));
    for bad in ["", "   ", "ftp://studio", "studio/path", "user@studio", "https://", "studio?x"] {
        assert_eq!(custom_link(bad, 8790), None, "{bad:?}");
    }

    let f = fixture();
    let mut config = f.config.clone();
    config.link_host = LinkHost::Custom { address: "https://cmdpalm.example.com".into() };
    f.host.update_config(config);
    let info = f.host.pairing_info();
    assert!(info.link.starts_with("https://cmdpalm.example.com/#pair="), "{}", info.link);
    assert_eq!(info.address, "https://cmdpalm.example.com");
    f.rt.block_on(async {
        let mut tcp = TcpStream::connect(("127.0.0.1", f.port)).await.unwrap();
        tcp.write_all(b"GET /api/info HTTP/1.1\r\nHost: CMDPALM.example.com\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut out = Vec::new();
        tcp.read_to_end(&mut out).await.unwrap();
        assert!(out.starts_with(b"HTTP/1.1 200"), "the custom name is served: {}", String::from_utf8_lossy(&out));
    });

    let mut config = f.config.clone();
    config.link_host = LinkHost::Custom { address: "not a url/".into() };
    f.host.update_config(config);
    assert!(f.host.pairing_info().address.starts_with("http://Test.local:"), "an unusable address falls back");
}

#[test]
fn device_ids_must_be_plain_text() {
    let f = fixture();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello(" spaced ", json!({"method": "approve"}))).await;
        assert_eq!(recv(&mut ws).await["reason"], "incompatible");
    });
}

#[test]
fn phone_settings_are_kept_per_device_and_can_be_copied() {
    let f = fixture();
    let pair = |id: &'static str| {
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        json!({"t": "hello", "v": 1, "device": {"id": id, "name": id, "model": "iPhone"}, "auth": {"method": "pair", "code": code}, "remember": true})
    };
    let token = f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, pair("phone")).await;
        let welcome = recv(&mut ws).await;
        assert!(welcome.get("settings").is_none());
        send(&mut ws, json!({"t": "settingsSave", "settings": {"theme": "light"}, "updatedAt": 20})).await;
        send(&mut ws, json!({"t": "settingsSave", "settings": [1], "updatedAt": 30})).await;
        assert_eq!(recv_kind(&mut ws, "notice").await["code"], "settings");
        welcome["token"].as_str().unwrap().to_string()
    });
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "token", "token": token}))).await;
        let welcome = recv(&mut ws).await;
        assert_eq!(welcome["settings"], json!({"settings": {"theme": "light"}, "updatedAt": 20}));

        let mut tablet = connect(f.port).await;
        send(&mut tablet, pair("tablet")).await;
        assert_eq!(recv(&mut tablet).await["t"], "welcome");
        send(&mut tablet, json!({"t": "settingsList"})).await;
        let list = recv_kind(&mut tablet, "settingsList").await;
        assert_eq!(list["devices"], json!([{"id": "phone", "name": "Test Phone", "model": "iPhone", "updatedAt": 20}]));
        send(&mut tablet, json!({"t": "settingsCopy", "from": "phone"})).await;
        let copied = recv_kind(&mut tablet, "settings").await;
        assert_eq!(copied["settings"]["theme"], "light");
        assert!(copied.get("id").is_none(), "older clients can omit a request id");
        send(&mut tablet, json!({"t": "settingsCopy", "from": "phone", "id": 42})).await;
        let copied = recv_kind(&mut tablet, "settings").await;
        assert_eq!(copied["id"], 42, "echo the request id so previews cannot use a delayed response");
        assert_eq!(copied["settings"]["theme"], "light");
    });
    f.host.forget_device("phone".into());
    f.rt.block_on(async {
        let mut tablet = connect(f.port).await;
        assert_eq!(f.host.trusted_devices().len(), 1);
        send(&mut tablet, pair("tablet")).await;
        recv_kind(&mut tablet, "welcome").await;
        send(&mut tablet, json!({"t": "settingsCopy", "from": "phone"})).await;
        assert_eq!(
            recv_kind(&mut tablet, "notice").await["code"],
            "settings",
            "forgetting a device drops its settings"
        );
    });
}

#[test]
fn voice_stops_after_it_starts_even_when_sent_right_away() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        send(&mut ws, json!({"t": "voiceStart"})).await;
        send(&mut ws, json!({"t": "voiceStop", "cancel": false})).await;
        send(&mut ws, json!({"t": "voiceStart"})).await;
        wait_for_voice(&f.delegate, 3).await;
        drop(ws);
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while f.delegate.voice.lock().unwrap().len() < 4 && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        f.delegate.voice.lock().unwrap().as_slice(),
        ["start", "stop", "start", "stop"],
        "a disconnect stops the voice it left running"
    );
}

#[test]
fn right_side_modifiers_arrive_from_the_wire_and_unknown_bits_are_refused() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        send(&mut ws, json!({"t": "tap", "code": KEY_Q, "mods": 0x100})).await;
        send(&mut ws, json!({"t": "tap", "code": KEY_Q, "mods": 0x1000})).await;
        send(&mut ws, json!({"t": "ping", "id": 1})).await;
        recv_kind(&mut ws, "pong").await;
    });
    std::thread::sleep(Duration::from_millis(200));
    let events = f.recorder.take();
    let right = flags::COMMAND | flags::DEVICE_RIGHT_COMMAND;
    assert_eq!(
        events,
        vec![
            Synth::Flags { code: KEY_RIGHT_COMMAND, flags: right },
            Synth::Key { code: KEY_Q, down: true, flags: right, repeat: false },
            Synth::Key { code: KEY_Q, down: false, flags: right, repeat: false },
            Synth::Flags { code: KEY_RIGHT_COMMAND, flags: 0 },
        ],
        "only the tap with known bits is typed"
    );
}

#[test]
fn deck_steps_wait_for_the_input_queued_before_them() {
    let f = fixture_with(true);
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    // A hundred pieces of text, each followed by a short pause.
    let text = "a".repeat(1600);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        let steps = json!([
            {"kind": "text", "text": text},
            {"kind": "app", "id": "com.apple.Notes"},
            {"kind": "keys", "code": KEY_C, "mods": mods::COMMAND, "char": "c"},
            {"kind": "shortcut", "name": "Tidy"},
            {"kind": "url", "url": " https://example.com\n"},
        ]);
        send(&mut ws, json!({"t": "action", "id": 1, "action": {"kind": "sequence", "steps": steps}})).await;
        let result = recv_kind(&mut ws, "actionResult").await;
        assert_eq!(result["ok"], true, "{result}");
    });
    let events = f.recorder.take();
    let typed = events.iter().filter(|e| matches!(e, Synth::Text { .. })).count();
    assert_eq!(typed, 100);
    assert!(events[typed..].iter().any(|e| matches!(e, Synth::Key { code: KEY_C, down: false, .. })), "{events:?}");
    let all = events.len();
    assert_eq!(
        f.delegate.calls.lock().unwrap().as_slice(),
        [
            ("app com.apple.Notes".to_string(), typed),
            ("shortcut Tidy".to_string(), all),
            ("url https://example.com".to_string(), all),
        ],
        "the app comes forward after the typing, and the shortcut after ⌘C"
    );
}

#[test]
fn a_slow_app_list_never_replaces_a_newer_one() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.delegate.slow_stale_apps.store(true, std::sync::atomic::Ordering::SeqCst);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        send(&mut ws, json!({"t": "apps"})).await;
        // Let the first list start before the app quits and the phone asks again.
        tokio::time::sleep(Duration::from_millis(50)).await;
        send(&mut ws, json!({"t": "apps"})).await;
        assert_eq!(recv_kind(&mut ws, "apps").await["apps"][0]["name"], "Safari");
        tokio::time::sleep(Duration::from_millis(500)).await;
        send(&mut ws, json!({"t": "ping", "id": 1})).await;
        loop {
            let message = recv(&mut ws).await;
            assert_ne!(message["t"], "apps", "the older list arrived after the newer one: {message}");
            if message["t"] == "pong" {
                break;
            }
        }
    });
}

#[test]
fn input_sent_after_a_paste_waits_for_its_command_v() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.delegate.slow_paste.store(true, std::sync::atomic::Ordering::SeqCst);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        send(&mut ws, json!({"t": "text", "text": "hello", "mode": "paste"})).await;
        send(&mut ws, json!({"t": "tap", "code": KEY_RETURN})).await;
        send(&mut ws, json!({"t": "ping", "id": 1})).await;
        recv_kind(&mut ws, "pong").await;
    });
    std::thread::sleep(Duration::from_millis(200));
    let events = f.recorder.take();
    let down = |key| events.iter().position(|e| matches!(e, Synth::Key { code, down: true, .. } if *code == key));
    let (pasted, returned) = (down(KEY_V).expect("⌘V posted"), down(KEY_RETURN).expect("Return posted"));
    assert!(pasted < returned, "Return arrived before the paste: {events:?}");
}

async fn wait_for_voice(delegate: &MockDelegate, count: usize) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while delegate.voice.lock().unwrap().len() < count {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("voice operation did not finish");
}

#[test]
fn feature_updates_describe_the_session_like_its_welcome() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        let welcome = recv_kind(&mut ws, "welcome").await["features"].clone();

        let mut config = f.config.clone();
        config.allow_shell = !config.allow_shell;
        f.host.update_config(config);
        let mut expected = welcome.clone();
        expected["shell"] = json!(!welcome["shell"].as_bool().unwrap());
        assert_eq!(recv_kind(&mut ws, "features").await["features"], expected);

        f.host.permission_changed();
        assert_eq!(recv_kind(&mut ws, "features").await["features"], expected);
    });
}

#[test]
fn disabling_dictation_cancels_recognition_and_refuses_later_audio_and_results() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        recv_kind(&mut ws, "welcome").await;
        send(&mut ws, json!({"t": "voiceStart", "id": 17})).await;
        wait_for_voice(&f.delegate, 1).await;
        let session = f.host.connected_devices()[0].session;
        let mut config = f.config.clone();
        config.voice_available = false;
        f.host.update_config(config);
        let stopped = recv_kind(&mut ws, "voice").await;
        assert_eq!(stopped["state"], "unavailable", "older clients need a voice reply to release their microphone");
        assert_eq!(stopped["id"], 17);
        assert_eq!(recv_kind(&mut ws, "features").await["features"]["voice"], false);
        assert_eq!(f.delegate.voice.lock().unwrap().as_slice(), ["start", "stop"]);
        ws.send(Message::Binary(vec![crate::protocol::binary::AUDIO, 0, 0].into())).await.unwrap();
        f.host.voice_update(
            session,
            crate::api::VoiceUpdate {
                request_id: Some(17),
                state: crate::protocol::VoiceState::Listening,
                text: Some("late text".into()),
                is_final: true,
                message: None,
            },
        );
        send(&mut ws, json!({"t": "ping", "id": 99})).await;
        loop {
            let message = recv(&mut ws).await;
            assert_ne!(message["t"], "voice", "revoked recognition must not reach the phone");
            if message["t"] == "pong" {
                break;
            }
        }
        assert!(!f.delegate.voice.lock().unwrap().contains(&"audio"));
    });
}

#[test]
fn pause_cancels_voice_and_resuming_requires_a_new_start() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        recv_kind(&mut ws, "welcome").await;
        send(&mut ws, json!({"t": "voiceStart", "id": 1})).await;
        wait_for_voice(&f.delegate, 1).await;
        f.host.set_paused(true);
        recv_kind(&mut ws, "paused").await;
        f.host.set_paused(false);
        recv_kind(&mut ws, "paused").await;
        let session = f.host.connected_devices()[0].session;
        f.host.voice_update(
            session,
            crate::api::VoiceUpdate {
                request_id: Some(1),
                state: crate::protocol::VoiceState::Listening,
                text: Some("cancelled phrase".into()),
                is_final: true,
                message: None,
            },
        );
        ws.send(Message::Binary(vec![crate::protocol::binary::AUDIO, 0, 0].into())).await.unwrap();
        send(&mut ws, json!({"t": "ping", "id": 1})).await;
        loop {
            let message = recv(&mut ws).await;
            assert_ne!(message["t"], "voice", "resume must not revive a cancelled dictation");
            if message["t"] == "pong" {
                break;
            }
        }
        assert_eq!(f.delegate.voice.lock().unwrap().as_slice(), ["start", "stop"]);
        send(&mut ws, json!({"t": "voiceStart", "id": 2})).await;
        wait_for_voice(&f.delegate, 3).await;
        ws.send(Message::Binary(vec![crate::protocol::binary::AUDIO, 0, 0].into())).await.unwrap();
        send(&mut ws, json!({"t": "ping", "id": 2})).await;
        recv_kind(&mut ws, "pong").await;
        assert_eq!(f.delegate.voice.lock().unwrap().as_slice(), ["start", "stop", "start", "audio"]);
    });
}

#[test]
fn voice_updates_echo_their_dictation_id() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        recv_kind(&mut ws, "welcome").await;
        send(&mut ws, json!({"t": "voiceStart", "id": 42})).await;
        wait_for_voice(&f.delegate, 1).await;
        let session = f.host.connected_devices()[0].session;
        f.host.voice_update(
            session,
            crate::api::VoiceUpdate {
                request_id: Some(42),
                state: crate::protocol::VoiceState::Stopped,
                text: None,
                is_final: false,
                message: None,
            },
        );
        assert_eq!(recv_kind(&mut ws, "voice").await["id"], 42);
    });
}

#[test]
fn deck_saves_acknowledge_persistence_and_reject_stale_revisions() {
    let f = fixture();
    f.rt.block_on(async {
        let mut phone = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut phone, hello("phone", json!({"method": "pair", "code": code}))).await;
        let initial = recv_kind(&mut phone, "welcome").await;
        let mut tablet = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut tablet, hello("tablet", json!({"method": "pair", "code": code}))).await;
        recv_kind(&mut tablet, "welcome").await;
        let mut changed = initial["deck"].clone();
        changed["pages"][0]["name"] = json!("Phone edit");
        send(&mut phone, json!({"t": "deckSave", "deck": changed, "id": 7, "revision": initial["deckRevision"]})).await;
        let accepted = recv_kind(&mut phone, "deckSaved").await;
        assert_eq!(accepted["ok"], true);
        assert_eq!(accepted["id"], 7);
        assert_eq!(accepted["revision"], 1);
        let disk: Value = serde_json::from_str(
            &std::fs::read_to_string(std::path::Path::new(&f.config.data_dir).join("deck.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(disk["pages"][0]["name"], "Phone edit");
        recv_kind(&mut tablet, "deck").await;
        send(&mut tablet, json!({"t": "deckSave", "deck": initial["deck"], "id": 8, "revision": 0})).await;
        let rejected = recv_kind(&mut tablet, "deckSaved").await;
        assert_eq!(rejected["ok"], false);
        assert_eq!(rejected["id"], 8);
        assert_eq!(rejected["revision"], 1);
        assert!(rejected["message"].as_str().unwrap().contains("another device"));
        assert_eq!(serde_json::from_str::<Value>(&f.host.deck_json()).unwrap()["pages"][0]["name"], "Phone edit");
        let events = f.delegate.events.lock().unwrap();
        assert_eq!(events.iter().filter(|e| matches!(e, HostEvent::DeckChanged)).count(), 1);
    });
}

#[test]
fn failed_deck_writes_are_acknowledged_without_changing_the_deck() {
    let f = fixture();
    std::fs::create_dir(std::path::Path::new(&f.config.data_dir).join("deck.json")).unwrap();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        let initial = recv_kind(&mut ws, "welcome").await;
        let mut changed = initial["deck"].clone();
        changed["pages"][0]["name"] = json!("Must not stick");
        send(&mut ws, json!({"t": "deckSave", "deck": changed, "id": 9, "revision": 0})).await;
        let rejected = recv_kind(&mut ws, "deckSaved").await;
        assert_eq!(rejected["ok"], false);
        assert_eq!(rejected["revision"], 0);
        assert_eq!(serde_json::from_str::<Value>(&f.host.deck_json()).unwrap(), initial["deck"]);
        assert!(!f.delegate.events.lock().unwrap().contains(&HostEvent::DeckChanged));
    });
}

#[test]
fn failed_deck_resets_report_the_error_without_changing_the_deck() {
    let f = fixture();
    let initial = f.host.deck_json();
    let mut changed: Value = serde_json::from_str(&initial).unwrap();
    changed["pages"][0]["name"] = json!("Keep me");
    f.host.set_deck_json(changed.to_string()).unwrap();
    let before = f.host.deck_json();
    let revision = f.shared.state().deck_revision;
    std::fs::remove_file(std::path::Path::new(&f.config.data_dir).join("deck.json")).ok();
    std::fs::create_dir(std::path::Path::new(&f.config.data_dir).join("deck.json")).unwrap();
    assert!(f.host.reset_deck().is_err());
    assert_eq!(f.host.deck_json(), before);
    assert_eq!(f.shared.state().deck_revision, revision);
}

/// A valid deck whose compact JSON is exactly `bytes` long.
fn deck_of_size(bytes: usize) -> crate::deck::Deck {
    const TILES: usize = 5 * 64;
    let build = |base: usize, extra: usize| -> crate::deck::Deck {
        let pages: Vec<Value> = (0..5)
            .map(|p| {
                let tiles: Vec<Value> = (0..64)
                    .map(|i| {
                        let len = base + usize::from(p * 64 + i < extra);
                        json!({"id": format!("t{p}-{i}"), "label": "x", "action": {"kind": "text", "text": "a".repeat(len)}})
                    })
                    .collect();
                json!({"id": format!("p{p}"), "name": "P", "columns": 4, "tiles": tiles})
            })
            .collect();
        serde_json::from_value(json!({"version": 1, "pages": pages})).unwrap()
    };
    let deficit = bytes - serde_json::to_vec(&build(1, 0)).unwrap().len();
    let deck = build(1 + deficit / TILES, deficit % TILES);
    assert_eq!(serde_json::to_vec(&deck).unwrap().len(), bytes);
    deck.validate().unwrap();
    deck
}

/// Valid, within the save limit, and several times larger once indented.
fn deeply_nested_deck() -> crate::deck::Deck {
    let leaves: Vec<Value> = (0..8).map(|_| json!({"kind": "delay", "ms": 0})).collect();
    let level =
        |steps: &Vec<Value>| -> Vec<Value> { (0..8).map(|_| json!({"kind": "sequence", "steps": steps})).collect() };
    let innermost = level(&leaves);
    let middle = level(&innermost);
    let tiles: Vec<Value> = (0..64)
        .map(|i| json!({"id": format!("t{i}"), "label": "x", "action": {"kind": "sequence", "steps": middle}}))
        .collect();
    serde_json::from_value(json!({"version": 1, "pages": [{"id": "p", "name": "P", "columns": 4, "tiles": tiles}]}))
        .unwrap()
}

#[test]
fn exports_stay_importable_when_indenting_would_exceed_the_file_limit() {
    use crate::deck::{MAX_DECK_BYTES, MAX_DECK_FILE_BYTES};
    let f = fixture();
    let deck = deeply_nested_deck();
    assert!(serde_json::to_vec(&deck).unwrap().len() <= MAX_DECK_BYTES);
    assert!(serde_json::to_string_pretty(&deck).unwrap().len() > MAX_DECK_FILE_BYTES);
    f.host.set_deck_json(serde_json::to_string(&deck).unwrap()).unwrap();
    let exported = f.host.deck_json();
    assert!(exported.len() < MAX_DECK_FILE_BYTES);
    assert!(!exported.contains('\n'));
    f.host.set_deck_json(exported).unwrap();
}

#[test]
fn the_default_deck_still_exports_indented() {
    let f = fixture();
    assert!(f.host.deck_json().contains("\n  "));
}

#[test]
fn deck_summary_counts_pages_and_buttons_without_the_json() {
    let f = fixture();
    let default: Value = serde_json::from_str(&f.host.deck_json()).unwrap();
    let pages = default["pages"].as_array().unwrap();
    let buttons: usize = pages.iter().map(|page| page["tiles"].as_array().unwrap().len()).sum();
    assert_eq!(f.host.deck_summary(), DeckSummary { pages: pages.len() as u32, buttons: buttons as u32 });

    let tile = |id: &str| json!({"id": id, "label": "x", "action": {"kind": "delay", "ms": 10}});
    let deck = json!({"version": 1, "pages": [
        {"id": "a", "name": "A", "columns": 4, "tiles": [tile("t1"), tile("t2")]},
        {"id": "b", "name": "B", "columns": 4, "tiles": [tile("t3")]},
    ]});
    f.host.set_deck_json(deck.to_string()).unwrap();
    assert_eq!(f.host.deck_summary(), DeckSummary { pages: 2, buttons: 3 });
    assert!(f.delegate.events.lock().unwrap().contains(&HostEvent::DeckChanged));
}

#[test]
fn deck_size_limit_is_exact() {
    use crate::deck::{DeckError, MAX_DECK_BYTES};
    deck_of_size(MAX_DECK_BYTES).check_size().unwrap();
    let err = deck_of_size(MAX_DECK_BYTES + 1).check_size().unwrap_err();
    assert_eq!(err, DeckError::Oversized(MAX_DECK_BYTES + 1));
    assert!(err.to_string().contains("it’s 1 KB over the limit"), "{err}");
}

#[test]
fn oversized_decks_are_refused_on_import_and_phone_saves() {
    use crate::deck::MAX_DECK_BYTES;
    let f = fixture();
    let big = deck_of_size(MAX_DECK_BYTES + 1_500);
    let json = serde_json::to_string(&big).unwrap();
    assert!(json.len() < crate::server::MAX_MESSAGE - 1024);
    let err = f.host.set_deck_json(json).unwrap_err().to_string();
    assert!(err.contains("too large to save"), "{err}");
    let err = f.host.set_deck_json("{not json".into()).unwrap_err().to_string();
    assert!(err.ends_with("That file isn’t a CmdPalm deck, or it’s damaged."), "{err}");
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        let initial = recv_kind(&mut ws, "welcome").await;
        send(&mut ws, json!({"t": "deckSave", "deck": big, "id": 5, "revision": 0})).await;
        let rejected = recv_kind(&mut ws, "deckSaved").await;
        assert_eq!(rejected["ok"], false);
        assert_eq!(rejected["revision"], 0);
        assert!(rejected["message"].as_str().unwrap().contains("2 KB over the limit"), "{rejected}");
        assert_eq!(serde_json::from_str::<Value>(&f.host.deck_json()).unwrap(), initial["deck"]);
    });
}

#[test]
fn an_oversized_deck_saved_earlier_still_loads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deck.json");
    let big = deck_of_size(crate::deck::MAX_DECK_BYTES + 50_000);
    std::fs::write(&path, serde_json::to_vec(&big).unwrap()).unwrap();
    assert_eq!(crate::host::load_deck(&path), Some(big));
    assert!(path.exists(), "the deck must not be quarantined");
}

#[test]
fn queued_voice_starts_cannot_restart_recording_after_pause_and_resume() {
    let f = fixture();
    let (started, entering) = std::sync::mpsc::channel();
    let (release, ready) = std::sync::mpsc::channel();
    *f.delegate.voice_gate.lock().unwrap() = Some((started, ready));
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        recv_kind(&mut ws, "welcome").await;
        send(&mut ws, json!({"t": "voiceStart", "id": 1})).await;
        entering.recv_timeout(Duration::from_secs(2)).unwrap();
        send(&mut ws, json!({"t": "voiceStart", "id": 2})).await;
        send(&mut ws, json!({"t": "ping", "id": 1})).await;
        recv_kind(&mut ws, "pong").await;
        std::thread::scope(|scope| {
            let pausing = scope.spawn(|| f.host.set_paused(true));
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while !f.host.is_paused() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(f.host.is_paused());
            release.send(()).unwrap();
            pausing.join().unwrap();
        });
        f.host.set_paused(false);
        send(&mut ws, json!({"t": "voiceStart", "id": 3})).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            while !f.delegate.voice_requests.lock().unwrap().contains(&Some(3)) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(*f.delegate.voice_requests.lock().unwrap(), [Some(1), Some(3)]);
    });
}

#[test]
fn stopping_the_host_stops_running_shell_commands_and_background_jobs() {
    let mut f = fixture();
    let mut config = f.config.clone();
    config.allow_shell = true;
    f.host.update_config(config);
    let marker = f._dir.path().join("escaped");
    let started = f._dir.path().join("started");
    let command = format!("(trap '' TERM; touch '{}'; sleep 2; touch '{}') &", started.display(), marker.display());
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        recv_kind(&mut ws, "welcome").await;
        send(
            &mut ws,
            json!({
                "t": "action",
                "id": 1,
                "action": {"kind": "shell", "command": command},
            }),
        )
        .await;
        assert_eq!(recv_kind(&mut ws, "actionResult").await["ok"], true);
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !started.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(started.exists(), "background shell job started");
    f.host.stop();
    // Stopping the server (and quitting the app) must finish tearing down the
    // process group before returning, even if it ignores SIGTERM. Once stop()
    // returns, the background job is already gone and cannot create the marker.
    std::thread::sleep(Duration::from_millis(2300));
    assert!(!marker.exists(), "stopping the host must stop running shell commands and background jobs");
    // Restarting must allow running shell commands again up to the command limit.
    f.port = f.host.start().unwrap();
    let resumed = f._dir.path().join("resumed");
    let command = format!("touch '{}'", resumed.display());
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut ws, hello("phone-2", json!({"method": "pair", "code": code}))).await;
        recv_kind(&mut ws, "welcome").await;
        send(
            &mut ws,
            json!({
                "t": "action",
                "id": 2,
                "action": {"kind": "shell", "command": command},
            }),
        )
        .await;
        assert_eq!(recv_kind(&mut ws, "actionResult").await["ok"], true);
    });
    assert!(resumed.exists(), "shell commands work again after restarting");
}

#[test]
fn websocket_upgrade_preserves_an_already_buffered_hello() {
    let f = fixture();
    f.rt.block_on(async {
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        let hello = serde_json::to_vec(&hello("buffered-phone", json!({"method": "pair", "code": code}))).unwrap();
        let mut bytes = format!("GET /ws HTTP/1.1\r\nHost: localhost:{}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n", f.port).into_bytes();
        bytes.push(0x81);
        if hello.len() < 126 {
            bytes.push(0x80 | hello.len() as u8);
        } else {
            bytes.push(0x80 | 126);
            bytes.extend_from_slice(&(hello.len() as u16).to_be_bytes());
        }
        let mask = [1, 2, 3, 4];
        bytes.extend_from_slice(&mask);
        bytes.extend(hello.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        let mut tcp = TcpStream::connect(("127.0.0.1", f.port)).await.unwrap();
        tcp.write_all(&bytes).await.unwrap();
        let mut head = Vec::new();
        tokio::time::timeout(Duration::from_secs(2), async {
            while !head.ends_with(b"\r\n\r\n") { head.push(tcp.read_u8().await.unwrap()); }
        }).await.unwrap();
        assert!(head.starts_with(b"HTTP/1.1 101"));
        let mut ws = tokio_tungstenite::WebSocketStream::from_raw_socket(tcp, tokio_tungstenite::tungstenite::protocol::Role::Client, None).await;
        assert_eq!(recv_kind(&mut ws, "welcome").await["v"], 1);
    });
}

#[test]
fn malformed_deck_saves_echo_the_request_id_and_current_revision() {
    let f = fixture();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut ws, hello("phone", json!({"method":"pair", "code":code}))).await;
        let welcome = recv_kind(&mut ws, "welcome").await;
        send(&mut ws, json!({"t":"deckSave", "id":42, "deck":{"version":1, "pages":"unreadable"}})).await;
        let result = recv_kind(&mut ws, "deckSaved").await;
        assert_eq!(result["id"], 42);
        assert_eq!(result["ok"], false);
        assert_eq!(result["revision"], welcome["deckRevision"]);
    });
}

#[test]
fn voice_delegate_can_report_a_synchronous_update_without_deadlocking() {
    let f = fixture();
    let callback_host = Arc::new(CoreHost::with_shared(f.shared.clone(), None));
    let weak = Arc::downgrade(&callback_host);
    *f.delegate.voice_callback.lock().unwrap() = Some(Box::new(move |session, request_id| {
        let host = weak.upgrade().unwrap();
        let (done, wait) = std::sync::mpsc::channel();
        // A bounded callback prevents a regressed global lock from hanging the suite.
        std::thread::spawn(move || {
            host.voice_update(
                session,
                crate::api::VoiceUpdate {
                    request_id,
                    state: crate::protocol::VoiceState::Listening,
                    text: Some("ready".into()),
                    is_final: false,
                    message: None,
                },
            );
            let _ = done.send(());
        });
        wait.recv_timeout(Duration::from_secs(1)).expect("voice_update must return while voice_start is in flight");
    }));
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut ws, hello("phone", json!({"method":"pair", "code":code}))).await;
        recv_kind(&mut ws, "welcome").await;
        send(&mut ws, json!({"t":"voiceStart", "id":8})).await;
        let reply = recv_kind(&mut ws, "voice").await;
        assert_eq!(reply["text"], "ready");
        assert_eq!(reply["id"], 8);
    });
}

#[test]
fn a_slow_voice_start_does_not_block_another_devices_audio() {
    let f = fixture();
    f.rt.block_on(async {
        let mut tablet = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut tablet, hello("tablet", json!({"method":"pair", "code":code}))).await;
        recv_kind(&mut tablet, "welcome").await;
        send(&mut tablet, json!({"t":"voiceStart", "id":1})).await;
        wait_for_voice(&f.delegate, 1).await;
        let mut phone = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut phone, hello("phone", json!({"method":"pair", "code":code}))).await;
        recv_kind(&mut phone, "welcome").await;
        let (started, entering) = std::sync::mpsc::channel();
        let (release, ready) = std::sync::mpsc::channel();
        *f.delegate.voice_gate.lock().unwrap() = Some((started, ready));
        send(&mut phone, json!({"t":"voiceStart", "id":2})).await;
        entering.recv_timeout(Duration::from_secs(2)).unwrap();
        tablet.send(Message::Binary(vec![crate::protocol::binary::AUDIO, 0, 0].into())).await.unwrap();
        send(&mut tablet, json!({"t":"ping", "id":15})).await;
        let responsive = tokio::time::timeout(Duration::from_millis(500), recv_kind(&mut tablet, "pong")).await;
        release.send(()).unwrap();
        assert!(responsive.is_ok(), "another device can stream while recognition starts");
        assert!(f.delegate.voice.lock().unwrap().contains(&"audio"));
    });
}

#[test]
fn input_event_marker_is_cmdp() {
    assert_eq!(crate::input_event_marker(), 0x434D_4450);
}
