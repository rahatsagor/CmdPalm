//! One WebSocket connection from a device: authentication, then the control
//! loop that turns messages into input, actions and replies.

use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use crate::actions::{self, Job, JobKind};
use crate::api::{ApprovalRequest, ConnectedDevice, HostEvent};
use crate::auth::{self, Verdict};
use crate::deck::validate_action;
use crate::host::{LiveSession, Outgoing, PendingApproval, STOPPED_SHARING, Shared};
use crate::input::{Command, GestureKind, Input, SessionId, TypeMode};
use crate::keycodes::{MAX_KEYCODE, mods};
use crate::prefs::SavedSettings;
use crate::protocol::{
    Action, AuthRequest, ClientMessage, DenyReason, DeviceInfo, DisplayOp, HostInfo, NoticeLevel, PROTOCOL_VERSION,
    ServerMessage, SettingsSource, TextMode, VoiceState, binary,
};
use crate::server::{deck_ticket, save_deck_version};

const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(120);
/// Clients ping every two seconds; a connection silent this long is dead
/// (e.g. the phone locked or left Wi-Fi without closing the socket).
const DEAD_AFTER: Duration = Duration::from_secs(8);
const MAX_PENDING_APPROVALS: usize = 3;
const MAX_TEXT: usize = 64 * 1024;
const ACTION_QUEUE: usize = 32;
const MAX_IN_FLIGHT: usize = 8;
/// A device that stops reading would otherwise block the session loop, and
/// with it heartbeats, Disconnect and shutdown.
const SEND_TIMEOUT: Duration = Duration::from_secs(5);
/// Voice starts a device may have waiting at once.
const MAX_VOICE_STARTS: usize = 4;
/// How long a device's next message may wait for its paste's ⌘V to be
/// queued, should the clipboard be slow to take the text.
const PASTE_QUEUE_TIMEOUT: Duration = Duration::from_secs(3);

enum VoiceOp {
    Start { locale: Option<String>, request_id: Option<u32>, epoch: u64 },
    Stop { cancel: bool, request_id: Option<u32> },
}

/// Runs voice starts and stops one at a time, in the order they arrived, so
/// a quick start then stop, or a disconnect during a start, can't end with
/// recognition still running. Exits once the session drops its sender.
async fn voice_worker(
    shared: Arc<Shared>,
    id: SessionId,
    mut ops: mpsc::UnboundedReceiver<VoiceOp>,
    starts: Arc<AtomicUsize>,
) {
    let gate = shared.voice_gate(id);
    while let Some(op) = ops.recv().await {
        let shared = shared.clone();
        let starts = starts.clone();
        let gate = gate.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let _operation = gate.lock().unwrap_or_else(|p| p.into_inner());
            match op {
                VoiceOp::Start { locale, request_id, epoch } => {
                    let mut voices = shared.voices();
                    starts.fetch_sub(1, AtomicOrdering::SeqCst);
                    if shared.voice_epoch.load(AtomicOrdering::SeqCst) != epoch
                        || shared.should_stop(id)
                        || !shared.config().voice_available
                    {
                        return;
                    }
                    // Register before calling out: a delegate may synchronously
                    // report success or failure through CoreHost::voice_update.
                    voices.active.insert(id, request_id);
                    let accepted = voices.accepted.entry(id).or_default();
                    if !accepted.contains(&request_id) {
                        accepted.push(request_id);
                    }
                    if accepted.len() > 8 {
                        accepted.remove(0);
                    }
                    drop(voices);
                    let started = shared.delegate.voice_start(id, locale, request_id);
                    if !started {
                        let mut voices = shared.voices();
                        if voices.active.get(&id) == Some(&request_id) {
                            voices.active.remove(&id);
                        }
                        if let Some(accepted) = voices.accepted.get_mut(&id) {
                            accepted.retain(|value| *value != request_id);
                        }
                        drop(voices);
                        shared.send_to(
                            id,
                            voice(
                                request_id,
                                VoiceState::Unavailable,
                                Some("Couldn't start speech recognition on the Mac."),
                            ),
                        );
                    }
                }
                VoiceOp::Stop { cancel, request_id } => {
                    let mut voices = shared.voices();
                    if cancel {
                        if request_id.is_none() {
                            voices.accepted.remove(&id);
                        } else if let Some(accepted) = voices.accepted.get_mut(&id) {
                            accepted.retain(|value| *value != request_id);
                        }
                    }
                    if voices.active.get(&id).is_some_and(|active| request_id.is_none() || *active == request_id) {
                        if cancel {
                            voices.active.remove(&id);
                        }
                        drop(voices);
                        shared.delegate.voice_stop(id, cancel);
                    }
                }
            }
        })
        .await;
    }
}

type WsSink<S> = SplitSink<WebSocketStream<S>, Message>;
type WsStream<S> = SplitStream<WebSocketStream<S>>;

async fn send<S: AsyncRead + AsyncWrite + Unpin>(sink: &mut WsSink<S>, message: &ServerMessage) -> bool {
    match serde_json::to_string(message) {
        Ok(json) => matches!(timeout(SEND_TIMEOUT, sink.send(Message::text(json))).await, Ok(Ok(()))),
        Err(_) => true,
    }
}

async fn close<S: AsyncRead + AsyncWrite + Unpin>(sink: &mut WsSink<S>, message: ServerMessage) {
    if send(sink, &message).await {
        let _ = timeout(SEND_TIMEOUT, sink.close()).await;
    }
}

/// The next text message, answering transport-level pings on the way.
async fn next_message<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut WsStream<S>,
) -> Option<Result<ClientMessage, ()>> {
    loop {
        match stream.next().await? {
            Ok(Message::Text(text)) => return Some(serde_json::from_str(&text).map_err(|_| ())),
            Ok(Message::Close(_)) | Err(_) => return None,
            Ok(_) => continue,
        }
    }
}

struct Authorized {
    token: Option<String>,
    remembered: bool,
    newly_paired: bool,
    name: String,
}

struct Refusal(DenyReason, Option<Duration>);

fn deny(reason: DenyReason, retry: Option<Duration>) -> ServerMessage {
    ServerMessage::Denied { reason, retry_after: retry.map(|d| d.as_secs().max(1) as u32) }
}

pub(crate) async fn run<S>(
    shared: Arc<Shared>,
    ws: WebSocketStream<S>,
    peer: IpAddr,
    secure: bool,
    mut shutdown: watch::Receiver<bool>,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut sink, mut stream) = ws.split();
    let hello = match timeout(HELLO_TIMEOUT, next_message(&mut stream)).await {
        Ok(Some(Ok(message))) => message,
        _ => return close(&mut sink, bye("Expected a hello message.", false)).await,
    };
    let ClientMessage::Hello { v, device, auth, remember } = hello else {
        return close(&mut sink, bye("Expected a hello message.", false)).await;
    };
    if v != PROTOCOL_VERSION {
        return close(&mut sink, deny(DenyReason::Incompatible, None)).await;
    }
    if !valid_device_id(&device.id) {
        return close(&mut sink, deny(DenyReason::Incompatible, None)).await;
    }

    let authorized =
        match authenticate(&shared, &device, auth, remember, peer, &mut sink, &mut stream, &mut shutdown).await {
            Ok(authorized) => authorized,
            Err(Some(Refusal(reason, retry))) => return close(&mut sink, deny(reason, retry)).await,
            Err(None) => return,
        };

    let id = shared.next_id();
    let key = auth::random_token(18);
    let (tx, mut outgoing) = mpsc::unbounded_channel();
    let config = shared.config();
    let welcome = 'welcome: {
        let mut state = shared.state();
        // Checked under the same lock as the insert, so a device removed on
        // the Mac since it authenticated can't slip in unseen by the removal.
        if authorized.remembered && !state.trust.contains(&device.id) {
            break 'welcome None;
        }
        let display_allowed = authorized.remembered && state.trust.display_allowed(&device.id);
        state.sessions.insert(
            id,
            LiveSession {
                display_epoch: 0,
                follows_active_app: false,
                info: ConnectedDevice {
                    session: id,
                    device_id: device.id.clone(),
                    name: authorized.name.clone(),
                    model: auth::clean(&device.model, 64),
                    address: peer.to_string(),
                    connected_at: auth::unix_now(),
                    secure,
                    remembered: authorized.remembered,
                    display_allowed,
                },
                key: key.clone(),
                tx,
            },
        );
        // Both read once the session is listed, so what comes too late for
        // this read is still sent to it: features after a change of settings
        // or permission, and phone settings the Mac couldn't open before.
        let key_of_settings = state.trust.settings_key(&device.id).filter(|_| authorized.remembered);
        let saved_settings = key_of_settings.and_then(|key| shared.device_settings().get(&key).cloned());
        let features = shared.features(secure);
        Some(ServerMessage::Welcome {
            v: PROTOCOL_VERSION,
            host: HostInfo {
                name: config.computer_name.clone(),
                home_screen_name: config.home_screen_name(),
                version: config.app_version.clone(),
                os: "macOS".into(),
            },
            session_key: key,
            token: authorized.token,
            features,
            deck: state.deck.clone(),
            deck_revision: state.deck_revision,
            layout: state.layout.clone(),
            volume: state.volume,
            paused: state.paused,
            caps_lock: state.caps_lock,
            settings: saved_settings,
        })
    };
    let Some(welcome) = welcome else {
        return close(&mut sink, deny(DenyReason::Unknown, None)).await;
    };
    if authorized.newly_paired {
        shared.emit(HostEvent::Paired { name: authorized.name.clone() });
        if authorized.remembered {
            shared.emit(HostEvent::DevicesChanged);
        }
    }
    shared.emit(HostEvent::SessionsChanged);
    shared.engine(Command::Alive(id));
    tracing::info!(session = id, device = %authorized.name, %peer, secure, "device connected");

    let (jobs, job_rx) = mpsc::channel(ACTION_QUEUE);
    let worker = tokio::spawn(actions::worker(shared.clone(), id, job_rx));
    let (voice_ops, voice_rx) = mpsc::unbounded_channel();
    let voice_starts = Arc::new(AtomicUsize::new(0));
    tokio::spawn(voice_worker(shared.clone(), id, voice_rx, voice_starts.clone()));
    let mut conn = Connection {
        shared: shared.clone(),
        id,
        device_id: device.id.clone(),
        remembered: authorized.remembered,
        jobs,
        voice_ops,
        voice_starts,
        voice: None,
        last_heard: Instant::now(),
        in_flight: Arc::new(AtomicUsize::new(0)),
        apps_requested: 0,
        apps_sent: Arc::new(Mutex::new(0)),
        paste_queued: None,
    };

    if send(&mut sink, &welcome).await {
        let mut heartbeat = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                incoming = stream.next() => {
                    let Some(Ok(message)) = incoming else { break };
                    conn.last_heard = Instant::now();
                    let reply = match message {
                        Message::Text(text) => conn.text(&text),
                        Message::Binary(data) => { conn.binary(&data); None }
                        Message::Close(_) => break,
                        _ => { shared.engine(Command::Alive(id)); None }
                    };
                    if let Some(reply) = reply && !send(&mut sink, &reply).await {
                        break;
                    }
                    // What the device sends after a paste must not reach the
                    // engine before the paste's ⌘V.
                    if let Some(queued) = conn.paste_queued.take() {
                        let _ = timeout(PASTE_QUEUE_TIMEOUT, queued).await;
                    }
                }
                out = outgoing.recv() => match out {
                    Some(Outgoing::Message(message)) => if !send(&mut sink, &message).await { break },
                    Some(Outgoing::Close { reason, reconnect }) => {
                        let reason = if reason.trim().is_empty() { "Disconnected." } else { reason.as_str() };
                        close(&mut sink, bye(reason, reconnect)).await;
                        break;
                    }
                    None => break,
                },
                _ = heartbeat.tick() => {
                    if conn.last_heard.elapsed() > DEAD_AFTER {
                        tracing::info!(session = id, "device stopped responding");
                        break;
                    }
                }
                _ = shutdown.changed() => {
                    close(&mut sink, bye(STOPPED_SHARING, true)).await;
                    break;
                }
            }
        }
    }

    // Stop typing and running deck actions before releasing held input.
    shared.interrupts.end(id);
    shared.state().sessions.remove(&id);
    shared.displays.forget(&shared, id);
    shared.engine(Command::EndSession(id));
    worker.abort();
    let _ = conn.voice_ops.send(VoiceOp::Stop { cancel: true, request_id: None });
    // Dropping the sender lets the voice worker finish what is queued, then exit.
    drop(conn);
    shared.emit(HostEvent::SessionsChanged);
    tracing::info!(session = id, "device disconnected");
}

/// `Err(None)` means the device went away; `Err(Some(m))` is a refusal.
#[allow(clippy::too_many_arguments)]
async fn authenticate<S>(
    shared: &Arc<Shared>,
    device: &DeviceInfo,
    request: AuthRequest,
    remember: bool,
    peer: IpAddr,
    sink: &mut WsSink<S>,
    stream: &mut WsStream<S>,
    shutdown: &mut watch::Receiver<bool>,
) -> Result<Authorized, Option<Refusal>>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let result = authorize(shared, device, request, remember, peer, sink, stream, shutdown).await;
    // Pairing and reconnecting change the trusted devices. Saving them syncs
    // to disk, so it runs off the network threads.
    let saving = shared.clone();
    let paired = result.as_ref().is_ok_and(|authorized| authorized.newly_paired && authorized.remembered);
    let _ = tokio::task::spawn_blocking(move || saving.device_authorized(paired)).await;
    result
}

#[allow(clippy::too_many_arguments)]
async fn authorize<S>(
    shared: &Arc<Shared>,
    device: &DeviceInfo,
    request: AuthRequest,
    remember: bool,
    peer: IpAddr,
    sink: &mut WsSink<S>,
    stream: &mut WsStream<S>,
    shutdown: &mut watch::Receiver<bool>,
) -> Result<Authorized, Option<Refusal>>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let config = shared.config();
    // An unreadable list is not evidence that a token was revoked. The phone
    // erases its token on Unknown, and a new remembered pairing would overwrite
    // the saved list. Leave both copies alone until the Mac can load it again.
    if (remember || matches!(&request, AuthRequest::Token { .. })) && !shared.state().trust.intact() {
        return Err(Some(Refusal(DenyReason::Busy, Some(Duration::from_secs(5)))));
    }
    let now = Instant::now();
    let fallback_name = || {
        let name = auth::clean(&device.name, 64);
        if name.is_empty() { "Unnamed device".to_string() } else { name }
    };
    let accept = |shared: &Shared| {
        let name = fallback_name();
        let token = remember.then(|| {
            let (token, previous) = {
                let mut state = shared.state();
                let token = state.trust.issue(device, peer);
                let previous = state
                    .sessions
                    .values_mut()
                    .filter(|s| s.info.remembered && s.info.device_id == device.id)
                    .map(|s| {
                        s.info.display_allowed = false;
                        s.display_epoch = s.display_epoch.wrapping_add(1);
                        s.info.session
                    })
                    .collect::<Vec<_>>();
                (token, previous)
            };
            for session in previous {
                shared.displays.forget(shared, session);
                shared.send_to(session, ServerMessage::DisplayAccess { allowed: false });
            }
            token
        });
        Ok(Authorized { token, remembered: remember, newly_paired: true, name })
    };
    match request {
        AuthRequest::Token { token } => {
            let found = shared.state().trust.verify(device, &token, peer);
            match found {
                Some(trusted) => Ok(Authorized {
                    token: None,
                    remembered: true,
                    newly_paired: false,
                    name: auth::visible_name(&trusted.name),
                }),
                None => Err(Some(Refusal(DenyReason::Unknown, None))),
            }
        }
        AuthRequest::Pair { code } => {
            let verdict = shared.state().pairing.check_code(&code, now);
            match verdict {
                Verdict::Accepted => {
                    shared.emit(HostEvent::PairingChanged);
                    accept(shared)
                }
                Verdict::Rejected | Verdict::Closed => Err(Some(Refusal(DenyReason::ExpiredCode, None))),
                Verdict::Locked(wait) => Err(Some(Refusal(DenyReason::Blocked, Some(wait)))),
            }
        }
        AuthRequest::Pin { pin } => {
            if !config.allow_pin {
                return Err(Some(Refusal(DenyReason::Rejected, None)));
            }
            let verdict = shared.state().pairing.check_pin(&pin, peer, now);
            match verdict {
                Verdict::Accepted => {
                    shared.emit(HostEvent::PairingChanged);
                    accept(shared)
                }
                Verdict::Rejected => Err(Some(Refusal(DenyReason::WrongPin, None))),
                Verdict::Closed => Err(Some(Refusal(DenyReason::PinClosed, None))),
                Verdict::Locked(wait) => {
                    shared.emit(HostEvent::PairingChanged);
                    Err(Some(Refusal(DenyReason::Blocked, Some(wait))))
                }
            }
        }
        AuthRequest::Approve => {
            if !config.allow_approval {
                return Err(Some(Refusal(DenyReason::Rejected, None)));
            }
            let id = shared.next_id();
            let (reply, decision) = oneshot::channel();
            let request = ApprovalRequest {
                id,
                device_name: fallback_name(),
                model: auth::clean(&device.model, 64),
                address: peer.to_string(),
            };
            {
                let mut state = shared.state();
                if let Some(wait) = state.pairing.approval_locked(peer, now) {
                    return Err(Some(Refusal(DenyReason::Blocked, Some(wait))));
                }
                // Counted like lockouts, so one IPv6 host can't fill every slot.
                let key = auth::throttle_key(peer);
                let waiting = |p: &PendingApproval| {
                    p.request.address.parse::<IpAddr>().is_ok_and(|address| auth::throttle_key(address) == key)
                };
                if state.approvals.len() >= MAX_PENDING_APPROVALS || state.approvals.values().any(waiting) {
                    return Err(Some(Refusal(DenyReason::Busy, None)));
                }
                state.approvals.insert(id, PendingApproval { request: request.clone(), reply });
            }
            shared.emit(HostEvent::ApprovalRequested { request });
            // A request that is shown and then abandoned counts as unanswered,
            // so connecting and leaving in a loop can't flood the Mac with prompts.
            let declined = || shared.state().pairing.approval_declined(peer, Instant::now());
            if !send(sink, &ServerMessage::Pending).await {
                cancel_approval(shared, id);
                declined();
                return Err(None);
            }
            let mut stopped = false;
            let waited = timeout(APPROVAL_TIMEOUT, async {
                tokio::pin!(decision);
                loop {
                    tokio::select! {
                        answer = &mut decision => return Some(answer.unwrap_or(false)),
                        _ = shutdown.changed() => {
                            stopped = true;
                            return None;
                        }
                        message = next_message(stream) => match message {
                            Some(Ok(ClientMessage::Ping { id })) => {
                                if !send(sink, &ServerMessage::Pong { id }).await { return None }
                            }
                            Some(_) => {}
                            None => return None,
                        }
                    }
                }
            })
            .await;
            match waited {
                Ok(Some(true)) => accept(shared),
                Ok(Some(false)) => {
                    declined();
                    Err(Some(Refusal(DenyReason::Rejected, None)))
                }
                Ok(None) => {
                    cancel_approval(shared, id);
                    if stopped {
                        close(sink, bye(STOPPED_SHARING, true)).await;
                    } else {
                        declined();
                    }
                    Err(None)
                }
                Err(_) => {
                    cancel_approval(shared, id);
                    declined();
                    Err(Some(Refusal(DenyReason::Rejected, None)))
                }
            }
        }
    }
}

fn cancel_approval(shared: &Shared, id: u64) {
    if shared.state().approvals.remove(&id).is_some() {
        shared.emit(HostEvent::ApprovalEnded { id });
    }
}

struct Connection {
    shared: Arc<Shared>,
    id: SessionId,
    device_id: String,
    remembered: bool,
    jobs: mpsc::Sender<Job>,
    voice_ops: mpsc::UnboundedSender<VoiceOp>,
    voice_starts: Arc<AtomicUsize>,
    /// Some(None) is a dictation started by a client without request IDs.
    voice: Option<Option<u32>>,
    last_heard: Instant,
    in_flight: Arc<AtomicUsize>,
    /// App lists asked for, and the newest one sent. Lists are made on
    /// separate threads and can finish out of order.
    apps_requested: u64,
    apps_sent: Arc<Mutex<u64>>,
    /// Resolves once the latest paste's ⌘V is queued.
    paste_queued: Option<oneshot::Receiver<()>>,
}

/// Device IDs are compared byte for byte when a remembered device returns,
/// so accept only IDs that survive storage unchanged.
fn valid_device_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_graphic())
}

fn bye(reason: &str, reconnect: bool) -> ServerMessage {
    ServerMessage::Bye { reason: reason.into(), reconnect }
}

fn valid_key(code: u16, m: u16) -> bool {
    code <= MAX_KEYCODE && m & !mods::ALL_SIDES == 0
}

fn f32_at(data: &[u8], at: usize) -> Option<f64> {
    let bytes: [u8; 4] = data.get(at..at + 4)?.try_into().ok()?;
    let value = f32::from_le_bytes(bytes);
    value.is_finite().then_some(value as f64)
}

impl Connection {
    fn deck_result(&self, id: Option<u32>, ok: bool, message: Option<String>) -> ServerMessage {
        match id {
            Some(id) => ServerMessage::DeckSaved { id, ok, revision: self.shared.state().deck_revision, message },
            None => notice(NoticeLevel::Error, "deck", message.as_deref().unwrap_or("The deck wasn't saved.")),
        }
    }

    fn input(&self, input: Input) {
        self.shared.engine(Command::Input { session: self.id, input });
    }

    fn queue(&self, action: Action, id: Option<u32>) -> Option<ServerMessage> {
        if let Err(err) = validate_action(&action, 0) {
            return Some(ServerMessage::ActionResult { id, ok: false, message: Some(err.to_string()) });
        }
        self.queue_job(JobKind::Action(action), id)
    }

    fn queue_job(&self, kind: JobKind, id: Option<u32>) -> Option<ServerMessage> {
        match self.jobs.try_send(Job { kind, id }) {
            Ok(()) => None,
            Err(_) => Some(ServerMessage::ActionResult {
                id,
                ok: false,
                message: Some("The Mac is still busy with earlier actions.".into()),
            }),
        }
    }

    /// Run work that may block on macOS. A device can only keep a few such
    /// jobs in flight, so a flood of requests can't pile up threads.
    fn blocking<F: FnOnce(&Shared) -> Option<ServerMessage> + Send + 'static>(&self, work: F) {
        if !self.try_blocking(work) {
            self.shared.send_to(
                self.id,
                notice(NoticeLevel::Warning, "busy", "The Mac is still busy. Try again in a moment."),
            );
        }
    }

    /// Like [`Self::blocking`], but returns false instead of answering when
    /// too many jobs are in flight.
    fn try_blocking<F: FnOnce(&Shared) -> Option<ServerMessage> + Send + 'static>(&self, work: F) -> bool {
        if self.in_flight.fetch_add(1, AtomicOrdering::SeqCst) >= MAX_IN_FLIGHT {
            self.in_flight.fetch_sub(1, AtomicOrdering::SeqCst);
            return false;
        }
        let shared = self.shared.clone();
        let id = self.id;
        struct Done(Arc<AtomicUsize>);
        impl Drop for Done {
            fn drop(&mut self) {
                self.0.fetch_sub(1, AtomicOrdering::SeqCst);
            }
        }
        let done = Done(self.in_flight.clone());
        tokio::task::spawn_blocking(move || {
            let _done = done;
            if let Some(reply) = work(&shared) {
                shared.send_to(id, reply);
            }
        });
        true
    }

    fn text(&mut self, text: &str) -> Option<ServerMessage> {
        let Ok(message) = serde_json::from_str::<ClientMessage>(text) else {
            self.shared.engine(Command::Alive(self.id));
            tracing::debug!(session = self.id, "ignoring malformed message");
            return unreadable_reply(text, self.shared.state().deck_revision);
        };
        if self.shared.interrupts.paused()
            && let Some(reply) = paused_reply(&message)
        {
            self.shared.engine(Command::Alive(self.id));
            return reply;
        }
        match message {
            ClientMessage::DisplayAccessRequest { id } => {
                self.shared.displays.request_access(self.shared.clone(), self.id, id);
                None
            }
            ClientMessage::DisplayAccessCancel { id } => {
                self.shared.displays.cancel_access(
                    &self.shared,
                    Some(self.id),
                    Some(id),
                    "cancelled",
                    "The request was cancelled.",
                );
                None
            }
            ClientMessage::Displays { id } => {
                self.shared.displays.list(&self.shared, self.id, id);
                None
            }
            ClientMessage::DisplayStart { id, display_id, sdp, quality, patches } => {
                crate::display::start(self.shared.clone(), self.id, id, display_id, sdp, quality, patches);
                None
            }
            ClientMessage::DisplayStop { id } => {
                self.shared.displays.cancel(&self.shared, Some(self.id), Some(id), "Screen mirroring stopped.");
                None
            }
            ClientMessage::DisplayAlive { id } => {
                self.shared.displays.alive(self.id, id);
                None
            }
            ClientMessage::DisplayFocus { id } => {
                self.shared.displays.input(&self.shared, self.id, id, DisplayOp::Focus, 0.5, 0.5);
                None
            }
            ClientMessage::DisplayTap { id, x, y } => {
                self.shared.displays.input(&self.shared, self.id, id, DisplayOp::Tap, x, y);
                None
            }
            ClientMessage::DisplayTouch { id, op, x, y } => {
                self.shared.displays.input(&self.shared, self.id, id, op, x, y);
                None
            }
            ClientMessage::DisplayTransform { id, x, y, phase, scale, rotation } => {
                let op = DisplayOp::Transform { phase, scale, rotation };
                self.shared.displays.input(&self.shared, self.id, id, op, x, y);
                None
            }
            ClientMessage::Hello { .. } => None,
            ClientMessage::Ping { id } => {
                self.shared.engine(Command::Alive(self.id));
                Some(ServerMessage::Pong { id })
            }
            ClientMessage::Key { code, down, mods, repeat } => {
                if valid_key(code, mods) {
                    self.input(Input::Key { code, down, mods, repeat });
                }
                None
            }
            ClientMessage::Tap { code, mods } => {
                if valid_key(code, mods) {
                    self.input(Input::Tap { code, mods });
                }
                None
            }
            ClientMessage::Button { button, op, mods } => {
                if mods & !mods::ALL_SIDES == 0 {
                    self.input(Input::Button { button, op, mods });
                }
                None
            }
            ClientMessage::Media { key, op } => {
                self.input(Input::Media { key, op });
                None
            }
            ClientMessage::Text { text, mode } => {
                if text.len() > MAX_TEXT {
                    return Some(notice(NoticeLevel::Warning, "tooLong", "That text is too long to send at once."));
                }
                match mode {
                    TextMode::Unicode => self.input(Input::Text { text, mode: TypeMode::Unicode }),
                    TextMode::Keystrokes => self.input(Input::Text { text, mode: TypeMode::Keystrokes }),
                    TextMode::Paste => {
                        let id = self.id;
                        let (queued, wait) = oneshot::channel();
                        self.paste_queued = Some(wait);
                        self.blocking(move |shared| {
                            actions::paste(shared, id, &text, queued)
                                .err()
                                .map(|m| notice(NoticeLevel::Error, "paste", &m))
                        });
                    }
                }
                None
            }
            ClientMessage::Edit { delete, insert } => {
                if insert.len() > MAX_TEXT {
                    return Some(notice(NoticeLevel::Warning, "tooLong", "That text is too long to send at once."));
                }
                self.input(Input::Edit { delete, insert });
                None
            }
            ClientMessage::Action { action, id } => self.queue(action, id),
            ClientMessage::AppAction { id, op } => self.queue(Action::App { id, op }, None),
            ClientMessage::WindowDisplays { id, app_id } => {
                let session = self.id;
                let queued = self.try_blocking(move |shared| {
                    let app_id = app_id.filter(|app_id| {
                        !app_id.is_empty()
                            && app_id.len() <= 512
                            && !shared.should_stop(session)
                            && (shared.permission)()
                    });
                    let list = shared.delegate.window_displays(app_id);
                    Some(ServerMessage::WindowDisplays {
                        id,
                        displays: list.displays,
                        current_display_id: list.current_display_id,
                        message: None,
                    })
                });
                if queued {
                    None
                } else {
                    Some(ServerMessage::WindowDisplays {
                        id,
                        displays: Vec::new(),
                        current_display_id: None,
                        message: Some("The Mac is busy. Open this menu again to retry.".into()),
                    })
                }
            }
            ClientMessage::MoveWindow { id, app_id, display_id } => {
                if app_id.is_empty() || app_id.len() > 512 || display_id.is_empty() || display_id.len() > 128 {
                    return Some(ServerMessage::ActionResult {
                        id: Some(id),
                        ok: false,
                        message: Some("Choose an app and a display.".into()),
                    });
                }
                self.queue_job(
                    JobKind::MoveWindow { app_id, display_id, expires: Instant::now() + Duration::from_secs(8) },
                    Some(id),
                )
            }
            ClientMessage::Release => {
                self.input(Input::ReleaseAll);
                None
            }
            ClientMessage::Apps => {
                // Quitting an app announces two changes (another app comes to
                // the front, then the app quits). If the first, slower list
                // were sent last, the app that quit would come back.
                self.apps_requested += 1;
                let request = self.apps_requested;
                let sent = self.apps_sent.clone();
                let id = self.id;
                self.blocking(move |shared| {
                    let apps = shared.delegate.list_apps();
                    let mut newest = sent.lock().unwrap_or_else(|p| p.into_inner());
                    if *newest < request {
                        *newest = request;
                        shared.send_to(id, ServerMessage::Apps { apps });
                    }
                    None
                });
                None
            }
            ClientMessage::FollowActiveApp { enabled } => {
                self.shared.follow_active_app(self.id, enabled);
                None
            }
            ClientMessage::DeckSave { deck, id, revision } => {
                if let Err(err) = deck.validate() {
                    return Some(self.deck_result(id, false, Some(err.to_string())));
                }
                // Saving syncs to disk, so it runs off the network threads. The
                // ticket, taken in arrival order, keeps an older save from
                // landing after a newer one.
                let ticket = deck_ticket(&self.shared);
                let accepted = self.try_blocking(move |shared| {
                    let result = save_deck_version(shared, deck, ticket, revision);
                    match id {
                        Some(id) => Some(ServerMessage::DeckSaved {
                            id,
                            ok: result.is_ok(),
                            revision: result.as_ref().copied().unwrap_or_else(|_| shared.state().deck_revision),
                            message: result.err().map(|e| e.to_string()),
                        }),
                        None => result.err().map(|err| notice(NoticeLevel::Error, "deck", &err.to_string())),
                    }
                });
                // Reply even when no worker can be started, so the editor
                // keeps its draft instead of waiting for a missing echo.
                (!accepted).then(|| {
                    self.deck_result(
                        id,
                        false,
                        Some("The Mac is still busy, so the deck wasn’t changed. Try again in a moment.".into()),
                    )
                })
            }
            ClientMessage::Volume { value, muted } => {
                let value = value.filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0));
                self.blocking(move |shared| {
                    shared.delegate.set_volume(value, muted);
                    None
                });
                None
            }
            ClientMessage::ClipboardSet { text } => {
                if text.len() > MAX_TEXT {
                    return Some(notice(NoticeLevel::Warning, "tooLong", "That text is too long to send at once."));
                }
                self.blocking(move |shared| {
                    shared.delegate.set_clipboard_text(text);
                    None
                });
                None
            }
            ClientMessage::ClipboardGet => {
                self.blocking(|shared| {
                    let mut text = shared.delegate.clipboard_text().unwrap_or_default();
                    // Limited by size like text sent the other way, so the
                    // phone can always send it back.
                    if text.len() > MAX_TEXT {
                        let end = (0..=MAX_TEXT).rev().find(|&i| text.is_char_boundary(i)).unwrap_or(0);
                        text.truncate(end);
                    }
                    Some(ServerMessage::Clipboard { text })
                });
                None
            }
            ClientMessage::VoiceStart { locale, id: request_id } => {
                if !self.shared.config().voice_available {
                    return Some(voice(
                        request_id,
                        VoiceState::Unavailable,
                        Some("Speech recognition isn't available on this Mac."),
                    ));
                }
                let locale = locale
                    .filter(|l| l.len() <= 32 && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
                if self.voice_starts.fetch_add(1, AtomicOrdering::SeqCst) >= MAX_VOICE_STARTS {
                    self.voice_starts.fetch_sub(1, AtomicOrdering::SeqCst);
                    return Some(voice(
                        request_id,
                        VoiceState::Unavailable,
                        Some("The Mac is still busy. Try again in a moment."),
                    ));
                }
                let epoch = self.shared.voice_epoch.load(AtomicOrdering::SeqCst);
                if self.voice_ops.send(VoiceOp::Start { locale, request_id, epoch }).is_err() {
                    self.voice_starts.fetch_sub(1, AtomicOrdering::SeqCst);
                    return None;
                }
                self.voice = Some(request_id);
                None
            }
            ClientMessage::SettingsSave { settings, updated_at } => {
                if !self.remembered {
                    return None;
                }
                let device = self.device_id.clone();
                self.blocking(move |shared| {
                    let saved = SavedSettings { settings, updated_at };
                    // The device may have been removed on the Mac since it sent
                    // these; saving them would bring its settings back.
                    if !shared.state().trust.contains(&device) {
                        return None;
                    }
                    let sent = saved.updated_at;
                    match shared.save_device_settings(&device, saved) {
                        Ok(true) => None,
                        // The device would build its next change on old settings.
                        Ok(false) => shared
                            .settings_of(&device)
                            .filter(|kept| kept.updated_at > sent)
                            .map(|saved| ServerMessage::SettingsRestored { saved }),
                        Err(err) => Some(notice(NoticeLevel::Error, "settings", &err.to_string())),
                    }
                });
                None
            }
            // Only remembered devices keep settings on the Mac, so only they
            // may see and copy other devices' settings.
            ClientMessage::SettingsList if !self.remembered => {
                Some(ServerMessage::SettingsList { devices: Vec::new() })
            }
            ClientMessage::SettingsCopy { .. } if !self.remembered => Some(notice(
                NoticeLevel::Warning,
                "settings",
                "Pair with “Remember this device” turned on to copy settings from another device.",
            )),
            ClientMessage::SettingsList => {
                let devices = self.shared.state().trust.devices();
                let mut list: Vec<SettingsSource> = devices
                    .into_iter()
                    .filter(|d| d.id != self.device_id)
                    .filter_map(|d| {
                        let saved = self.shared.settings_of(&d.id)?;
                        Some(SettingsSource {
                            name: auth::visible_name(&d.name),
                            model: d.model,
                            updated_at: saved.updated_at,
                            id: d.id,
                        })
                    })
                    .collect();
                list.sort_by_key(|d| std::cmp::Reverse(d.updated_at));
                Some(ServerMessage::SettingsList { devices: list })
            }
            ClientMessage::SettingsCopy { from, id } => match self.shared.settings_of(&from) {
                Some(saved) => Some(ServerMessage::Settings { saved, id }),
                None => {
                    let unread = self.shared.settings_unread(&from);
                    let message = if unread {
                        "The Mac can’t open those settings right now."
                    } else {
                        "Those settings are no longer on this Mac."
                    };
                    Some(notice(NoticeLevel::Warning, "settings", message))
                }
            },
            ClientMessage::VoiceStop { cancel, id: request_id } => {
                if self.voice.is_some() && (request_id.is_none() || self.voice == Some(request_id)) {
                    self.voice = None;
                    let _ = self.voice_ops.send(VoiceOp::Stop { cancel, request_id });
                }
                None
            }
        }
    }

    fn binary(&mut self, data: &[u8]) {
        let Some(&op) = data.first() else { return };
        let input = match (op, data.len()) {
            (binary::MOVE, 9) => f32_at(data, 1).zip(f32_at(data, 5)).map(|(dx, dy)| Input::Move { dx, dy }),
            (binary::SCROLL, 10) => {
                f32_at(data, 2).zip(f32_at(data, 6)).map(|(dx, dy)| Input::Scroll { phase: data[1], dx, dy })
            }
            (binary::FLING, 9) => f32_at(data, 1).zip(f32_at(data, 5)).map(|(vx, vy)| Input::Fling { vx, vy }),
            (binary::TOUCH, 1) => Some(Input::Touch),
            (binary::GESTURE, 7) => GestureKind::from_wire(data[1])
                .zip(f32_at(data, 3))
                .map(|(kind, value)| Input::Gesture { kind, phase: data[2], value }),
            (binary::AUDIO, len) if len > 1 && len % 2 == 1 => {
                self.shared.engine(Command::Alive(self.id));
                if self.voice.is_some() && !self.shared.interrupts.paused() && self.shared.config().voice_available {
                    let gate = self.shared.voice_gate(self.id);
                    let _operation = gate.lock().unwrap_or_else(|p| p.into_inner());
                    if self.shared.interrupts.paused() || !self.shared.voices().active.contains_key(&self.id) {
                        return;
                    }
                    self.shared.delegate.voice_audio(self.id, data[1..].to_vec());
                }
                None
            }
            _ => None,
        };
        match input {
            Some(input) => self.input(input),
            None => self.shared.engine(Command::Alive(self.id)),
        }
    }
}

const PAUSED: &str = "Control is paused on the Mac.";

/// A request the Mac can't read, say from a phone app cached from another
/// version, still gets an answer where the phone waits for one: an action
/// would otherwise count as done once the phone stops waiting, and a deck
/// change would stay on screen without being saved.
fn unreadable_reply(text: &str, revision: u64) -> Option<ServerMessage> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    match value.get("t")?.as_str()? {
        "action" => Some(ServerMessage::ActionResult {
            id: value.get("id").and_then(serde_json::Value::as_u64).and_then(|id| u32::try_from(id).ok()),
            ok: false,
            message: Some("The Mac couldn’t read that action. Reload CmdPalm on this device and try again.".into()),
        }),
        "deckSave" => {
            let message = "The Mac couldn’t read the changed deck, so it wasn’t saved. Reload CmdPalm on this device and try again.";
            let id = value.get("id").and_then(serde_json::Value::as_u64).and_then(|id| u32::try_from(id).ok());
            Some(match id {
                Some(id) => ServerMessage::DeckSaved { id, ok: false, revision, message: Some(message.into()) },
                None => notice(NoticeLevel::Error, "deck", message),
            })
        }
        _ => None,
    }
}

/// While paused, everything that acts on the Mac is refused. `None` means the
/// message is still allowed; `Some(reply)` means it was refused.
fn paused_reply(message: &ClientMessage) -> Option<Option<ServerMessage>> {
    match message {
        ClientMessage::Hello { .. }
        | ClientMessage::Ping { .. }
        | ClientMessage::Release
        | ClientMessage::Apps
        | ClientMessage::FollowActiveApp { .. }
        | ClientMessage::WindowDisplays { .. }
        | ClientMessage::DeckSave { .. }
        | ClientMessage::SettingsSave { .. }
        | ClientMessage::SettingsList
        | ClientMessage::SettingsCopy { .. }
        | ClientMessage::VoiceStop { .. } => None,
        ClientMessage::DisplayStop { .. }
        | ClientMessage::DisplayAlive { .. }
        | ClientMessage::Displays { .. }
        | ClientMessage::DisplayAccessCancel { .. } => None,
        ClientMessage::DisplayAccessRequest { id } => Some(Some(crate::display::access_state(*id, "error", PAUSED))),
        ClientMessage::DisplayStart { id, .. } | ClientMessage::DisplayFocus { id } => {
            Some(Some(crate::display::state(*id, "error", Some(PAUSED))))
        }
        ClientMessage::Action { id, .. } => {
            Some(Some(ServerMessage::ActionResult { id: *id, ok: false, message: Some(PAUSED.into()) }))
        }
        ClientMessage::MoveWindow { id, .. } => {
            Some(Some(ServerMessage::ActionResult { id: Some(*id), ok: false, message: Some(PAUSED.into()) }))
        }
        ClientMessage::AppAction { .. }
        | ClientMessage::Text { .. }
        | ClientMessage::ClipboardSet { .. }
        | ClientMessage::ClipboardGet => Some(Some(notice(NoticeLevel::Warning, "paused", PAUSED))),
        ClientMessage::VoiceStart { id, .. } => Some(Some(voice(*id, VoiceState::Unavailable, Some(PAUSED)))),
        ClientMessage::Key { .. }
        | ClientMessage::Tap { .. }
        | ClientMessage::DisplayTap { .. }
        | ClientMessage::DisplayTouch { .. }
        | ClientMessage::DisplayTransform { .. }
        | ClientMessage::Button { .. }
        | ClientMessage::Media { .. }
        | ClientMessage::Edit { .. }
        | ClientMessage::Volume { .. } => Some(None),
    }
}

fn notice(level: NoticeLevel, code: &str, message: &str) -> ServerMessage {
    ServerMessage::Notice { level, code: code.into(), message: message.into() }
}

fn voice(id: Option<u32>, state: VoiceState, message: Option<&str>) -> ServerMessage {
    ServerMessage::Voice { id, state, text: None, is_final: false, message: message.map(Into::into) }
}
