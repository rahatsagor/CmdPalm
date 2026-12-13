//! The input engine: one thread, one source of truth for held input.
//!
//! Invariants that keep combos reliable:
//! * An OS-level key is pressed exactly once no matter how many devices or
//!   code paths hold it (reference counted in `os_keys`), and released only
//!   when the last holder lets go. No code path releases a key it did not
//!   press, so a stray "key up" can never latch tools like Hyperkey.
//! * Every keyboard, mouse and scroll event carries the flags of the
//!   modifiers currently held, so ⌘-click, ⇧-scroll and ⌥-drag work.
//! * Modifiers that a combo needs but are not already held are pressed just
//!   for that combo and released afterwards ("temporary" modifiers).
//! * A device that stops sending heartbeats has all of its input released.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::text::{Segment, segments};
use super::{
    Command, DisplayAction, DisplayPoint, EventSink, GestureKind, Input, Interrupts, LayoutMap, SessionId, Synth,
    Tuning, TypeMode, momentum_phase, scroll_phase,
};
use crate::keycodes::{self, COMBO_PRESS_ORDER, KEY_CAPS_LOCK, KEY_DELETE, KEY_RETURN, KEY_TAB, KeyCode};
use crate::protocol::{DisplayOp, MediaKey, MouseButton, PressOp, TransformPhase};

/// Time for apps to observe a modifier change before the key that uses it.
pub const MOD_SETTLE: Duration = Duration::from_millis(8);
/// How long a tapped key stays down. Long enough for apps that poll key state.
pub const TAP_HOLD: Duration = Duration::from_millis(12);
/// Hold time per character when typing text as keystrokes.
pub const KEYSTROKE_HOLD: Duration = Duration::from_millis(2);
/// Gap between Unicode text events; some apps drop characters when flooded.
pub const TEXT_GAP: Duration = Duration::from_millis(2);
/// Stop a silent device's key repeat this soon, so a held ⌫ on a dropped
/// link doesn't keep deleting.
pub const REPEAT_WATCHDOG: Duration = Duration::from_millis(3000);
/// Release a device's held input when it has been silent this long. Phones
/// ping every two seconds, so one late ping must not drop a held key or drag.
pub const WATCHDOG_TIMEOUT: Duration = Duration::from_millis(6000);
const WATCHDOG_PERIOD: Duration = Duration::from_millis(250);
const MAX_REPEAT: Duration = Duration::from_secs(60);
/// Ended sessions remembered so late input for them is dropped.
const ENDED_MEMORY: usize = 256;
/// End a scroll gesture whose client stopped sending updates.
pub const SCROLL_STALE: Duration = Duration::from_millis(300);
/// End a zoom or rotation whose client stopped sending updates. Longer than
/// for scrolling: fingers often rest partway through a pinch.
pub const GESTURE_STALE: Duration = Duration::from_millis(1000);
/// Largest single zoom step (a doubling) and rotation step, in degrees.
const MAX_ZOOM_STEP: f64 = 1.0;
const MAX_ROTATE_STEP: f64 = 90.0;
const MOMENTUM_FRAME: Duration = Duration::from_micros(8333);
const MOMENTUM_START_SPEED: f64 = 80.0;
const MOMENTUM_STOP_SPEED: f64 = 12.0;
const MOMENTUM_MAX: Duration = Duration::from_secs(4);
const MOMENTUM_MAX_SPEED: f64 = 12_000.0;
/// How often paced pointer motion is posted (240 Hz).
pub const MOTION_FRAME: Duration = Duration::from_micros(4167);
const PACE_DEFAULT: f64 = 0.016;
const PACE_MIN: f64 = 0.004;
const PACE_MAX: f64 = 0.034;
/// A gap this long means the finger paused; it says nothing about the rate.
const PACE_IDLE: f64 = 0.1;
/// Extra time each packet is spread over, beyond the packet interval, so a
/// packet that arrives a little late finds the pointer still gliding.
const PACE_SLACK_MIN: f64 = 0.002;
const PACE_SLACK_MAX: f64 = 0.010;
const PACE_JITTER_DEFAULT: f64 = 0.002;
const CLICK_SLOP: f64 = 5.0;
const MAX_MOTION: f64 = 4_000.0;
const MAX_EDIT_DELETES: u32 = 4_096;
const NOTICE_INTERVAL: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Notice {
    /// Secure Event Input is on (a password field is focused); macOS drops
    /// synthetic keystrokes until it is turned off.
    SecureInput(SessionId),
    /// CmdPalm lacks Accessibility permission, so events are discarded.
    NoPermission(SessionId),
    /// Caps Lock turned on or off, from the Mac's keyboard or a device.
    CapsLock(bool),
}

/// Handle to the engine thread. Dropping it releases all input and joins.
pub struct InputEngine {
    tx: Sender<Command>,
    interrupts: Arc<Interrupts>,
    thread: Option<JoinHandle<()>>,
}

impl InputEngine {
    pub fn spawn<S, F>(make_sink: F, notify: Box<dyn Fn(Notice) + Send>) -> Self
    where
        S: EventSink,
        F: FnOnce() -> S + Send + 'static,
    {
        let (tx, rx) = mpsc::channel();
        let interrupts = Arc::new(Interrupts::default());
        let engine_interrupts = interrupts.clone();
        let thread = std::thread::Builder::new()
            .name("cmdpalm-input".into())
            .spawn(move || {
                #[cfg(target_os = "macos")]
                super::mac::raise_thread_qos();
                let mut engine = Engine::new(make_sink(), notify);
                engine.interrupts = engine_interrupts;
                engine.run(rx);
            })
            .expect("failed to spawn the input thread");
        Self { tx, interrupts, thread: Some(thread) }
    }

    pub fn sender(&self) -> Sender<Command> {
        self.tx.clone()
    }

    pub fn interrupts(&self) -> Arc<Interrupts> {
        self.interrupts.clone()
    }

    pub fn send(&self, command: Command) {
        let _ = self.tx.send(command);
    }

    pub fn caps_lock(&self) -> Option<bool> {
        let (tx, rx) = mpsc::channel();
        self.tx.send(Command::CapsLock(tx)).ok()?;
        rx.recv_timeout(Duration::from_secs(1)).ok().flatten()
    }

    /// Block until every command queued so far has been processed.
    pub fn flush(&self) {
        let (tx, rx) = mpsc::channel();
        if self.tx.send(Command::Flush(tx)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(5));
        }
    }
}

impl Drop for InputEngine {
    fn drop(&mut self) {
        // Skip input still queued ahead of Shutdown, which releases everything.
        self.interrupts.set_paused(true);
        let _ = self.tx.send(Command::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Session {
    /// Keys this session explicitly holds (down without a matching up).
    keys: BTreeSet<KeyCode>,
    /// Temporary modifiers pressed on behalf of a held key.
    temp: HashMap<KeyCode, Vec<KeyCode>>,
    /// Held mouse buttons and the temporary modifiers pressed for them.
    buttons: Vec<(MouseButton, Vec<KeyCode>)>,
    media: HashSet<MediaKey>,
    last_alive: Instant,
}

impl Session {
    fn new(now: Instant) -> Self {
        Self {
            keys: BTreeSet::new(),
            temp: HashMap::new(),
            buttons: Vec::new(),
            media: HashSet::new(),
            last_alive: now,
        }
    }

    fn holds_anything(&self) -> bool {
        !self.keys.is_empty() || !self.buttons.is_empty() || !self.media.is_empty()
    }
}

struct Repeat {
    session: SessionId,
    code: KeyCode,
    next: Instant,
    /// Repeat ends here even if the key is still held, so a lost key-up
    /// can't keep deleting text forever.
    until: Instant,
}

#[derive(Default)]
struct ClickTracker {
    button: Option<MouseButton>,
    at: Option<Instant>,
    pos: (f64, f64),
    count: i64,
}

impl ClickTracker {
    fn register(&mut self, button: MouseButton, pos: (f64, f64), now: Instant, interval: Duration) -> i64 {
        let continues = self.button == Some(button)
            && self.at.is_some_and(|at| now.duration_since(at) <= interval)
            && (pos.0 - self.pos.0).hypot(pos.1 - self.pos.1) <= CLICK_SLOP;
        self.count = if continues { self.count + 1 } else { 1 };
        self.button = Some(button);
        self.at = Some(now);
        self.pos = pos;
        self.count
    }

    fn current(&self, button: MouseButton) -> i64 {
        if self.button == Some(button) { self.count.max(1) } else { 1 }
    }
}

struct ScrollGesture {
    session: SessionId,
    last: Instant,
}

struct DisplayContact {
    session: SessionId,
    origin: DisplayPoint,
    point: DisplayPoint,
    motion: DisplayMotion,
    last: Instant,
}

enum DisplayMotion {
    Drag,
    Scroll,
    // The phone sends totals, so skipped intermediate frames don't lose motion.
    // None means this axis hasn't started and must not get an end event.
    Transform { scale: Option<f64>, rotation: Option<f64> },
}

/// A zoom or rotation in progress. Both can run at once, as on a trackpad.
struct TouchGesture {
    session: SessionId,
    kind: GestureKind,
    last: Instant,
}

struct Momentum {
    session: SessionId,
    vx: f64,
    vy: f64,
    last: Instant,
    started_at: Instant,
    began: bool,
}

/// Spreads each motion packet over the time until the next one is expected.
///
/// Wi-Fi delivers packets unevenly: two can land together and then none for
/// a frame. Posting each one as a single jump makes the cursor stutter even
/// when the finger moves steadily. Pacing adds roughly one packet interval
/// of delay (8–16 ms) and gives an even glide.
///
/// Spreading over exactly the average interval stalls the pointer whenever a
/// packet is later than average, then makes it catch up: at high pointer
/// speeds each packet carries a long distance, so those stalls read as
/// judder. A little slack, sized by how much the arrival times vary, keeps
/// motion going through a late packet. The steady speed is unchanged.
struct MotionPacer {
    remaining: (f64, f64),
    last_emit: Instant,
    deadline: Instant,
    last_input: Option<Instant>,
    /// Estimated seconds between packets.
    interval: f64,
    /// Average deviation of the packet gaps from `interval`, in seconds.
    jitter: f64,
}

impl MotionPacer {
    fn new(now: Instant) -> Self {
        Self {
            remaining: (0.0, 0.0),
            last_emit: now,
            deadline: now,
            last_input: None,
            interval: PACE_DEFAULT,
            jitter: PACE_JITTER_DEFAULT,
        }
    }

    fn idle(&self) -> bool {
        self.remaining == (0.0, 0.0)
    }

    /// Queue a packet. Call `advance(now)` first so earlier motion keeps its pace.
    fn push(&mut self, dx: f64, dy: f64, now: Instant) {
        if let Some(last) = self.last_input {
            let gap = now.duration_since(last).as_secs_f64();
            if gap < PACE_IDLE {
                let deviation = (gap - self.interval).abs().min(PACE_MAX);
                self.jitter = self.jitter * 0.85 + deviation * 0.15;
                self.interval = (self.interval * 0.8 + gap * 0.2).clamp(PACE_MIN, PACE_MAX);
            }
        }
        self.last_input = Some(now);
        self.remaining.0 += dx;
        self.remaining.1 += dy;
        self.last_emit = now;
        let slack = (self.jitter * 2.0).clamp(PACE_SLACK_MIN, PACE_SLACK_MAX);
        self.deadline = now + Duration::from_secs_f64((self.interval + slack).min(PACE_MAX));
    }

    /// Motion due by `now`.
    fn advance(&mut self, now: Instant) -> Option<(f64, f64)> {
        if self.idle() || now <= self.last_emit {
            return None;
        }
        let step = if now >= self.deadline {
            self.remaining
        } else {
            let span = self.deadline.duration_since(self.last_emit).as_secs_f64();
            let frac = now.duration_since(self.last_emit).as_secs_f64() / span;
            (self.remaining.0 * frac, self.remaining.1 * frac)
        };
        self.remaining.0 -= step.0;
        self.remaining.1 -= step.1;
        if now >= self.deadline {
            self.remaining = (0.0, 0.0);
        }
        self.last_emit = now;
        Some(step)
    }

    fn take(&mut self) -> Option<(f64, f64)> {
        if self.idle() {
            return None;
        }
        Some(std::mem::replace(&mut self.remaining, (0.0, 0.0)))
    }

    fn next_emit(&self) -> Option<Instant> {
        (!self.idle()).then(|| (self.last_emit + MOTION_FRAME).min(self.deadline))
    }
}

pub(crate) struct Engine<S: EventSink> {
    pub(crate) sink: S,
    notify: Box<dyn Fn(Notice) + Send>,
    tuning: Tuning,
    layout: LayoutMap,
    paused: bool,
    os_keys: BTreeMap<KeyCode, u32>,
    os_buttons: HashMap<MouseButton, u32>,
    os_media: HashMap<MediaKey, u32>,
    sessions: HashMap<SessionId, Session>,
    repeat: Option<Repeat>,
    clicks: ClickTracker,
    display_tap: Option<(SessionId, DisplayPoint, Instant)>,
    contact: Option<DisplayContact>,
    scroll: Option<ScrollGesture>,
    gestures: Vec<TouchGesture>,
    momentum: Option<Momentum>,
    motion: MotionPacer,
    last_watchdog: Instant,
    last_notice: HashMap<Notice, Instant>,
    /// Caps Lock as devices were last told.
    caps_lock: Option<bool>,
    suppressing_caps_lock: bool,
    ended: VecDeque<SessionId>,
    pub(crate) interrupts: Arc<Interrupts>,
    /// Set while running, so typing can serve other devices between characters.
    rx: Option<Receiver<Command>>,
    /// Commands put off until the text being typed is finished.
    backlog: VecDeque<Command>,
}

impl<S: EventSink> Engine<S> {
    pub(crate) fn new(sink: S, notify: Box<dyn Fn(Notice) + Send>) -> Self {
        Self {
            interrupts: Arc::new(Interrupts::default()),
            sink,
            notify,
            tuning: Tuning::default(),
            layout: LayoutMap::default(),
            paused: false,
            os_keys: BTreeMap::new(),
            os_buttons: HashMap::new(),
            os_media: HashMap::new(),
            sessions: HashMap::new(),
            repeat: None,
            clicks: ClickTracker::default(),
            display_tap: None,
            contact: None,
            scroll: None,
            gestures: Vec::new(),
            momentum: None,
            motion: MotionPacer::new(Instant::now()),
            last_watchdog: Instant::now(),
            last_notice: HashMap::new(),
            caps_lock: None,
            suppressing_caps_lock: false,
            ended: VecDeque::new(),
            rx: None,
            backlog: VecDeque::new(),
        }
    }

    fn run(&mut self, rx: Receiver<Command>) {
        self.rx = Some(rx);
        loop {
            let command = match self.backlog.pop_front() {
                Some(command) => command,
                None => {
                    let now = Instant::now();
                    let wait = self
                        .next_deadline(now)
                        .map(|deadline| deadline.saturating_duration_since(now))
                        .or_else(|| (!self.sessions.is_empty()).then_some(Duration::from_secs(1)));
                    let Some(rx) = &self.rx else { break };
                    match wait {
                        Some(wait) => match rx.recv_timeout(wait) {
                            Ok(command) => command,
                            Err(RecvTimeoutError::Timeout) => {
                                self.tick(Instant::now());
                                continue;
                            }
                            Err(RecvTimeoutError::Disconnected) => break,
                        },
                        None => match rx.recv() {
                            Ok(command) => command,
                            Err(_) => break,
                        },
                    }
                }
            };
            if !self.handle(command, Instant::now()) {
                break;
            }
            // Drain bursts (e.g. pointer moves) before running timers. Commands
            // put off during typing are older, so they go first.
            while self.backlog.is_empty()
                && let Some(command) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok())
            {
                if !self.handle(command, Instant::now()) {
                    self.release_everything();
                    return;
                }
            }
            self.tick(Instant::now());
        }
        self.release_everything();
    }

    /// Runs what other devices sent while `typing` has text being typed, so
    /// a long text can't hold up their key-ups, releases or the watchdog.
    /// The typing device's later input, other devices' own text, and anything
    /// that must follow the text (flushes, layout changes, shutdown) wait in
    /// `backlog`, in order.
    fn serve_others(&mut self, typing: SessionId) {
        if self.rx.is_none() {
            return;
        }
        while let Some(command) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            let now_ok = match &command {
                Command::Input { session, input } => {
                    *session != typing
                        && !matches!(input, Input::Text { .. } | Input::Edit { .. })
                        && !self.waiting(*session)
                }
                Command::Display { session, .. } | Command::EndDisplay(session) => {
                    *session != typing && !self.waiting(*session)
                }
                Command::Alive(_) => true,
                Command::EndSession(session) => *session != typing && !self.waiting(*session),
                _ => false,
            };
            if now_ok {
                self.handle(command, Instant::now());
            } else {
                self.backlog.push_back(command);
            }
        }
        self.tick(Instant::now());
    }

    /// Whether `session` has commands waiting, which its later ones must follow.
    fn waiting(&self, session: SessionId) -> bool {
        self.backlog.iter().any(|command| match command {
            Command::Input { session: s, .. }
            | Command::Display { session: s, .. }
            | Command::EndDisplay(s)
            | Command::EndSession(s) => *s == session,
            _ => false,
        })
    }

    fn next_deadline(&self, now: Instant) -> Option<Instant> {
        let mut deadline: Option<Instant> = None;
        let mut consider = |at: Instant| {
            deadline = Some(deadline.map_or(at, |d| d.min(at)));
        };
        if let Some(repeat) = &self.repeat {
            consider(repeat.next);
        }
        if let Some(momentum) = &self.momentum {
            consider(momentum.last + MOMENTUM_FRAME);
        }
        if let Some(at) = self.motion.next_emit() {
            consider(at);
        }
        if let Some(scroll) = &self.scroll {
            consider(scroll.last + SCROLL_STALE);
        }
        if let Some(contact) = &self.contact {
            consider(contact.last + WATCHDOG_TIMEOUT);
        }
        for gesture in &self.gestures {
            consider(gesture.last + GESTURE_STALE);
        }
        if self.sessions.values().any(Session::holds_anything) {
            consider((self.last_watchdog + WATCHDOG_PERIOD).max(now));
        }
        deadline
    }

    /// Returns `false` when the engine should stop.
    pub(crate) fn handle(&mut self, command: Command, now: Instant) -> bool {
        match command {
            // A deck action can still be finishing after its device left.
            Command::Input { session, .. } | Command::Alive(session) if self.ended.contains(&session) => {}
            Command::Input { session, input } => {
                self.alive(session, now);
                self.input(session, input, now);
            }
            Command::Display { session, point, op, retired, deadline } => {
                if self.ended.contains(&session)
                    || self.paused
                    || self.interrupts.should_stop(session)
                    || retired.load(Ordering::Acquire)
                    || now >= deadline
                {
                    self.end_display(session, true);
                } else if !self.sink.can_post() {
                    self.end_display(session, true);
                    self.notice(Notice::NoPermission(session), now);
                } else if self.os_buttons.is_empty() {
                    self.alive(session, now);
                    self.display_input(session, point, op, now);
                }
            }
            Command::EndDisplay(session) => self.end_display(session, true),
            Command::Alive(session) => self.alive(session, now),
            Command::EndSession(session) => {
                if self.ended.len() >= ENDED_MEMORY {
                    self.ended.pop_front();
                }
                self.ended.push_back(session);
                // Finish the motion first, so a drag ends where the finger did.
                if !self.paused
                    && let Some((dx, dy)) = self.motion.take()
                {
                    self.post_move(dx, dy);
                }
                self.release_session(session);
                self.sessions.remove(&session);
                self.interrupts.forget(session);
                self.last_notice.retain(|notice, _| match notice {
                    Notice::SecureInput(id) | Notice::NoPermission(id) => *id != session,
                    Notice::CapsLock(_) => true,
                });
            }
            Command::SetPaused(paused) => {
                if paused && !self.paused {
                    self.motion.take();
                    self.release_everything();
                }
                self.paused = paused;
            }
            Command::Tuning(tuning) => self.tuning = tuning,
            Command::Layout(layout) => self.layout = layout,
            Command::CapsLock(reply) => {
                let _ = reply.send(self.sink.caps_lock());
            }
            Command::Flush(reply) => {
                let _ = reply.send(());
            }
            Command::Shutdown => return false,
        }
        true
    }

    fn alive(&mut self, session: SessionId, now: Instant) {
        self.sessions.entry(session).or_insert_with(|| Session::new(now)).last_alive = now;
    }

    pub(crate) fn tick(&mut self, now: Instant) {
        if let Some((dx, dy)) = self.motion.advance(now) {
            self.post_move(dx, dy);
        }
        self.tick_repeat(now);
        self.tick_momentum(now);
        // Heartbeats can continue after a browser loses the final finger lift.
        if let Some(contact) = &self.contact
            && now.duration_since(contact.last) >= WATCHDOG_TIMEOUT
        {
            self.end_display(contact.session, true);
        }
        if let Some(scroll) = &self.scroll
            && now.duration_since(scroll.last) >= SCROLL_STALE
        {
            self.scroll = None;
            self.post_scroll(0.0, 0.0, scroll_phase::ENDED, momentum_phase::NONE);
        }
        let (stale, live): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.gestures).into_iter().partition(|g| now.duration_since(g.last) >= GESTURE_STALE);
        self.gestures = live;
        for gesture in stale {
            self.sink.post(Synth::Gesture {
                kind: gesture.kind,
                phase: scroll_phase::ENDED,
                value: 0.0,
                flags: self.flags(),
            });
        }
        if now.duration_since(self.last_watchdog) >= WATCHDOG_PERIOD {
            self.last_watchdog = now;
            let silent = |id: &SessionId, after: Duration| {
                self.sessions.get(id).is_some_and(|s| now.duration_since(s.last_alive) >= after)
            };
            if self.repeat.as_ref().is_some_and(|r| silent(&r.session, REPEAT_WATCHDOG)) {
                self.repeat = None;
            }
            let stale: Vec<SessionId> = self
                .sessions
                .iter()
                .filter(|(_, s)| s.holds_anything() && now.duration_since(s.last_alive) >= WATCHDOG_TIMEOUT)
                .map(|(id, _)| *id)
                .collect();
            for session in stale {
                tracing::warn!(session, "device went silent while holding input; releasing it");
                self.release_session(session);
            }
        }
        // Checked at least once a second, so a phone shows Caps Lock turned
        // on from the Mac's own keyboard too.
        if !self.suppressing_caps_lock
            && let Some(on) = self.sink.caps_lock()
            && self.caps_lock != Some(on)
        {
            self.caps_lock = Some(on);
            (self.notify)(Notice::CapsLock(on));
        }
    }

    fn input(&mut self, session: SessionId, input: Input, now: Instant) {
        // Interrupts change the moment Pause is pressed or a device leaves,
        // while the matching command can wait behind a long queue of deck steps.
        if input != Input::ReleaseAll && (self.paused || self.interrupts.should_stop(session)) {
            return;
        }
        if matches!(
            input,
            Input::Move { .. }
                | Input::Click { .. }
                | Input::Button { op: PressOp::Down | PressOp::Click, .. }
                | Input::Scroll { .. }
                | Input::Fling { .. }
                | Input::Gesture { phase: scroll_phase::NONE | scroll_phase::BEGAN | scroll_phase::CHANGED, .. }
        ) {
            // A relative pointer must not carry a fullscreen drag to a new destination.
            if let Some(contact) = &self.contact {
                self.end_display(contact.session, true);
            }
            self.display_tap = None;
        }
        // Clicks, keys and scrolls act where the pointer is meant to be now.
        if !matches!(input, Input::Move { .. })
            && let Some((dx, dy)) = self.motion.take()
        {
            self.post_move(dx, dy);
        }
        if !matches!(input, Input::ReleaseAll | Input::Touch) && !self.sink.can_post() {
            self.notice(Notice::NoPermission(session), now);
        }
        if matches!(
            input,
            Input::Key { down: true, .. }
                | Input::Tap { .. }
                | Input::CharTap { .. }
                | Input::Text { .. }
                | Input::Edit { .. }
        ) && self.sink.secure_input()
        {
            self.notice(Notice::SecureInput(session), now);
        }

        match input {
            Input::Key { code, down: true, mods, repeat } => self.key_down(session, code, mods, repeat, now),
            Input::Key { code, down: false, .. } => self.key_up(session, code),
            Input::Tap { code, mods } => self.tap(code, mods, TAP_HOLD),
            Input::CharTap { ch, fallback, mods } => {
                let code = self.resolve_char(ch).unwrap_or(fallback);
                self.tap(code, mods, TAP_HOLD);
            }
            Input::Button { button, op: PressOp::Down, mods } => self.button_down(session, button, mods, now),
            Input::Button { button, op: PressOp::Up, .. } => self.button_up(session, button),
            Input::Button { button, op: PressOp::Click, mods } => self.click(button, 1, mods, now),
            Input::Click { button, clicks, mods } => self.click(button, clicks, mods, now),
            Input::Move { dx, dy } => self.pointer_move(dx, dy, now),
            Input::Scroll { phase, dx, dy } => self.scroll(session, phase, dx, dy, now),
            Input::Fling { vx, vy } => self.fling(session, vx, vy, now),
            Input::Touch => self.stop_momentum(),
            Input::Gesture { kind, phase, value } => self.gesture(session, kind, phase, value, now),
            Input::Media { key, op } => self.media(session, key, op),
            Input::Text { text, mode } => self.type_text(session, &text, mode),
            Input::Edit { delete, insert } => {
                for _ in 0..delete.min(MAX_EDIT_DELETES) {
                    self.serve_others(session);
                    if self.interrupts.should_stop(session) {
                        return;
                    }
                    self.type_key(KEY_DELETE, 0, KEYSTROKE_HOLD);
                }
                self.type_text(session, &insert, TypeMode::Unicode);
            }
            Input::ToggleCapsLock => self.sink.post(Synth::ToggleCapsLock),
            Input::ReleaseAll => self.release_session(session),
        }
    }

    fn notice(&mut self, notice: Notice, now: Instant) {
        let due = self.last_notice.get(&notice).is_none_or(|at| now.duration_since(*at) >= NOTICE_INTERVAL);
        if due {
            self.last_notice.insert(notice, now);
            (self.notify)(notice);
        }
    }

    fn flags(&self) -> u64 {
        self.os_keys.keys().filter_map(|code| keycodes::modifier(*code)).fold(0, |acc, m| acc | m.flags)
    }

    fn held_wire_mods(&self) -> u16 {
        self.os_keys.keys().filter_map(|code| keycodes::modifier(*code)).fold(0, |acc, m| acc | m.wire)
    }

    fn press(&mut self, code: KeyCode) {
        let count = self.os_keys.entry(code).or_insert(0);
        *count += 1;
        if *count > 1 {
            return;
        }
        let event = if keycodes::is_modifier(code) {
            Synth::Flags { code, flags: self.flags() }
        } else {
            Synth::Key { code, down: true, flags: self.flags() | keycodes::intrinsic_flags(code), repeat: false }
        };
        self.sink.post(event);
    }

    fn release(&mut self, code: KeyCode) {
        let Some(count) = self.os_keys.get_mut(&code) else {
            return;
        };
        *count -= 1;
        if *count > 0 {
            return;
        }
        self.os_keys.remove(&code);
        let event = if keycodes::is_modifier(code) {
            Synth::Flags { code, flags: self.flags() }
        } else {
            Synth::Key { code, down: false, flags: self.flags() | keycodes::intrinsic_flags(code), repeat: false }
        };
        self.sink.post(event);
    }

    /// Press the modifiers in `mods` that are not already held. A plain bit
    /// is satisfied by either side's key; a right-side bit only by that key.
    fn press_temp_mods(&mut self, mods: u16) -> Vec<KeyCode> {
        let held = self.held_wire_mods();
        let mut pressed = Vec::new();
        for (bit, code) in COMBO_PRESS_ORDER {
            if mods & bit == 0 {
                continue;
            }
            let satisfied =
                if bit & keycodes::mods::RIGHT != 0 { self.os_keys.contains_key(&code) } else { held & bit != 0 };
            if !satisfied {
                self.press(code);
                pressed.push(code);
            }
        }
        if !pressed.is_empty() {
            self.sink.post(Synth::Pause(MOD_SETTLE));
        }
        pressed
    }

    fn release_temp_mods(&mut self, pressed: Vec<KeyCode>) {
        if pressed.is_empty() {
            return;
        }
        self.sink.post(Synth::Pause(MOD_SETTLE));
        for code in pressed.into_iter().rev() {
            self.release(code);
        }
    }

    fn key_down(&mut self, session: SessionId, code: KeyCode, mods: u16, repeat: bool, now: Instant) {
        if code == KEY_CAPS_LOCK {
            self.sink.post(Synth::ToggleCapsLock);
            return;
        }
        let Some(state) = self.sessions.get(&session) else {
            return;
        };
        if state.keys.contains(&code) {
            return;
        }
        if keycodes::is_modifier(code) {
            self.press(code);
        } else {
            let temp = self.press_temp_mods(mods);
            self.press(code);
            if !temp.is_empty() {
                self.session(session, now).temp.insert(code, temp);
            }
            self.repeat = repeat.then(|| Repeat {
                session,
                code,
                next: now + self.tuning.key_repeat_delay,
                until: now + MAX_REPEAT,
            });
        }
        self.session(session, now).keys.insert(code);
    }

    fn key_up(&mut self, session: SessionId, code: KeyCode) {
        let Some(state) = self.sessions.get_mut(&session) else {
            return;
        };
        if !state.keys.remove(&code) {
            return;
        }
        let temp = state.temp.remove(&code).unwrap_or_default();
        if self.repeat.as_ref().is_some_and(|r| r.session == session && r.code == code) {
            self.repeat = None;
        }
        self.release(code);
        self.release_temp_mods(temp);
    }

    fn tap(&mut self, code: KeyCode, mods: u16, hold: Duration) {
        if code == KEY_CAPS_LOCK {
            self.sink.post(Synth::ToggleCapsLock);
            return;
        }
        // A new key press stops auto-repeat of the previous one, as on hardware.
        self.repeat = None;
        let temp = if keycodes::is_modifier(code) { Vec::new() } else { self.press_temp_mods(mods) };
        if !keycodes::is_modifier(code) && self.os_keys.contains_key(&code) {
            // Another device holds this key. It can't go down again, or come
            // up without letting go of theirs, so it types once more as a repeat.
            let flags = self.flags() | keycodes::intrinsic_flags(code);
            self.sink.post(Synth::Key { code, down: true, flags, repeat: true });
        } else {
            self.press(code);
            self.sink.post(Synth::Pause(hold));
            self.release(code);
        }
        self.release_temp_mods(temp);
    }

    /// Tap a key as part of typed text or a dictation edit. Only the
    /// modifiers the character needs reach the app, not ones a device is
    /// holding, so a held ⌘ can't turn a correction's ⌫ into ⌘⌫.
    fn type_key(&mut self, code: KeyCode, mods: u16, hold: Duration) {
        if keycodes::is_modifier(code) || code == KEY_CAPS_LOCK {
            return self.tap(code, mods, hold);
        }
        self.repeat = None;
        let temp = self.press_temp_mods(mods);
        let flags = self
            .os_keys
            .keys()
            .filter_map(|code| keycodes::modifier(*code))
            .filter(|m| mods & m.wire != 0)
            .fold(keycodes::intrinsic_flags(code), |acc, m| acc | m.flags);
        if self.os_keys.contains_key(&code) {
            // As in `tap`: a key another device holds types once more as a repeat.
            self.sink.post(Synth::Key { code, down: true, flags, repeat: true });
        } else {
            self.sink.post(Synth::Key { code, down: true, flags, repeat: false });
            self.sink.post(Synth::Pause(hold));
            self.sink.post(Synth::Key { code, down: false, flags, repeat: false });
        }
        self.release_temp_mods(temp);
    }

    fn resolve_char(&self, ch: char) -> Option<KeyCode> {
        let lower = ch.to_lowercase().next().unwrap_or(ch);
        match self.layout.chars.get(&lower) {
            Some((code, 0)) => Some(*code),
            _ => None,
        }
    }

    fn tick_repeat(&mut self, now: Instant) {
        let interval = self.tuning.key_repeat_interval.max(Duration::from_millis(15));
        let Some(repeat) = &mut self.repeat else {
            return;
        };
        if now < repeat.next {
            return;
        }
        if now >= repeat.until {
            self.repeat = None;
            return;
        }
        let code = repeat.code;
        // Never replay a burst after a stall; keep cadence from now.
        repeat.next =
            if now.duration_since(repeat.next) > interval * 3 { now + interval } else { repeat.next + interval };
        let flags = self.flags() | keycodes::intrinsic_flags(code);
        self.sink.post(Synth::Key { code, down: true, flags, repeat: true });
    }

    /// Caps Lock would turn letters typed as key presses into capitals, so
    /// it is off while they are typed and comes back on afterwards.
    fn type_text(&mut self, session: SessionId, text: &str, mode: TypeMode) {
        let caps = mode == TypeMode::Keystrokes
            && text.chars().any(char::is_alphabetic)
            && self.sink.caps_lock() == Some(true);
        if caps {
            self.suppressing_caps_lock = true;
            self.sink.post(Synth::SetCapsLock(false));
            self.sink.post(Synth::Pause(MOD_SETTLE));
        }
        self.type_segments(session, text, mode);
        if caps {
            self.sink.post(Synth::SetCapsLock(true));
            self.suppressing_caps_lock = false;
        }
    }

    /// Long text can take minutes to type, so stop between pieces when the
    /// session ends or input is paused.
    fn type_segments(&mut self, session: SessionId, text: &str, mode: TypeMode) {
        self.repeat = None;
        let mut first = true;
        for segment in segments(text) {
            self.serve_others(session);
            if self.interrupts.should_stop(session) {
                return;
            }
            if !first {
                self.sink.post(Synth::Pause(TEXT_GAP));
            }
            first = false;
            match segment {
                Segment::Return => self.type_key(KEY_RETURN, 0, KEYSTROKE_HOLD),
                Segment::Tab => self.type_key(KEY_TAB, 0, KEYSTROKE_HOLD),
                Segment::Text(chunk) if mode == TypeMode::Keystrokes => {
                    let mut pending = String::new();
                    for ch in chunk.chars() {
                        self.serve_others(session);
                        if self.interrupts.should_stop(session) {
                            return;
                        }
                        match self.layout.chars.get(&ch).copied() {
                            Some((code, mods)) => {
                                if !pending.is_empty() {
                                    self.sink.post(Synth::Text { text: std::mem::take(&mut pending) });
                                }
                                self.type_key(code, mods, KEYSTROKE_HOLD);
                            }
                            None => pending.push(ch),
                        }
                    }
                    if !pending.is_empty() {
                        self.sink.post(Synth::Text { text: pending });
                    }
                }
                Segment::Text(chunk) => self.sink.post(Synth::Text { text: chunk }),
            }
        }
    }

    fn post_display(&mut self, point: DisplayPoint, action: DisplayAction) {
        self.sink.post(Synth::Display { point, action, flags: self.flags() });
    }

    fn display_transform(
        &mut self,
        session: SessionId,
        point: DisplayPoint,
        phase: TransformPhase,
        scale: f64,
        rotation: f64,
        now: Instant,
    ) {
        if !scale.is_finite() || scale <= 0.0 || !rotation.is_finite() {
            return;
        }
        if phase == TransformPhase::Begin {
            self.prepare_display();
            self.display_tap = None;
            let motion = DisplayMotion::Transform { scale: None, rotation: None };
            self.contact = Some(DisplayContact { session, origin: point, point, motion, last: now });
        }
        // A late change must not start a new gesture on a replacement capture.
        let Some(contact) = self.contact.as_mut().filter(|c| c.session == session && c.origin == point) else {
            return;
        };
        let DisplayMotion::Transform { scale: zoom, rotation: turn } = &mut contact.motion else { return };
        contact.last = now;
        let step = |kind, last: &mut Option<f64>, total| {
            let delta = match kind {
                GestureKind::Zoom => total / last.unwrap_or(1.0) - 1.0,
                _ => total - last.unwrap_or(0.0),
            };
            if delta == 0.0 {
                return None;
            }
            let phase = if last.replace(total).is_some() { scroll_phase::CHANGED } else { scroll_phase::BEGAN };
            let limit = if kind == GestureKind::Zoom { MAX_ZOOM_STEP } else { MAX_ROTATE_STEP };
            Some(DisplayAction::Gesture { kind, phase, value: delta.clamp(-limit, limit) })
        };
        let actions = [step(GestureKind::Zoom, zoom, scale), step(GestureKind::Rotate, turn, rotation)];
        for action in actions.into_iter().flatten() {
            self.post_display(point, action);
        }
        if phase == TransformPhase::End {
            self.end_display(session, false);
        }
    }

    fn display_input(&mut self, session: SessionId, point: DisplayPoint, op: DisplayOp, now: Instant) {
        if op == DisplayOp::Cancel {
            self.end_display(session, true);
            return;
        }
        if let DisplayOp::Transform { phase, scale, rotation } = op {
            return self.display_transform(session, point, phase, scale, rotation, now);
        }
        if matches!(op, DisplayOp::Move | DisplayOp::End) {
            let Some(contact) =
                self.contact.as_mut().filter(|c| c.session == session && c.origin.display_id == point.display_id)
            else {
                return;
            };
            if matches!(contact.motion, DisplayMotion::Transform { .. }) {
                return;
            }
            let last = contact.point;
            contact.point = point;
            contact.last = now;
            if point != last {
                if matches!(contact.motion, DisplayMotion::Drag) {
                    self.post_display(point, DisplayAction::Drag);
                } else {
                    let origin = contact.origin;
                    self.post_display(
                        origin,
                        DisplayAction::Scroll {
                            dx: point.x - last.x,
                            dy: point.y - last.y,
                            phase: scroll_phase::CHANGED,
                        },
                    );
                }
            }
            if op == DisplayOp::End {
                self.end_display(session, false);
            }
            return;
        }

        self.prepare_display();
        let previous = self.display_tap.take();
        let action = match op {
            DisplayOp::Focus => DisplayAction::Focus,
            DisplayOp::Tap => {
                // Send the first click immediately. Allow a little fingertip drift
                // on the second, but never combine taps across displays or viewers.
                let double = previous.is_some_and(|(owner, last, at)| {
                    owner == session
                        && point.display_id == last.display_id
                        && now.duration_since(at) <= self.tuning.double_click_interval
                        && (point.x - last.x).hypot(point.y - last.y) <= 0.012
                });
                if !double {
                    self.display_tap = Some((session, point, now));
                }
                DisplayAction::Click(MouseButton::Left, if double { 2 } else { 1 })
            }
            DisplayOp::SmartZoom => {
                DisplayAction::Gesture { kind: GestureKind::SmartZoom, phase: scroll_phase::NONE, value: 0.0 }
            }
            DisplayOp::RightClick => DisplayAction::Click(MouseButton::Right, 1),
            DisplayOp::DragStart | DisplayOp::ScrollStart => {
                let dragging = op == DisplayOp::DragStart;
                let motion = if dragging { DisplayMotion::Drag } else { DisplayMotion::Scroll };
                self.contact = Some(DisplayContact { session, origin: point, point, motion, last: now });
                if dragging {
                    DisplayAction::Down
                } else {
                    DisplayAction::Scroll { dx: 0.0, dy: 0.0, phase: scroll_phase::BEGAN }
                }
            }
            DisplayOp::Move | DisplayOp::End | DisplayOp::Cancel | DisplayOp::Transform { .. } => unreachable!(),
        };
        self.post_display(point, action);
    }

    fn prepare_display(&mut self) {
        if let Some(contact) = &self.contact {
            self.end_display(contact.session, true);
        }
        if let Some((dx, dy)) = self.motion.take() {
            self.post_move(dx, dy);
        }
        self.stop_momentum();
        if self.scroll.take().is_some() {
            self.post_scroll(0.0, 0.0, scroll_phase::CANCELLED, momentum_phase::NONE);
        }
        while let Some(gesture) = self.gestures.pop() {
            self.sink.post(Synth::Gesture {
                kind: gesture.kind,
                phase: scroll_phase::CANCELLED,
                value: 0.0,
                flags: self.flags(),
            });
        }
        self.clicks = ClickTracker::default();
    }

    fn end_display(&mut self, session: SessionId, cancelled: bool) {
        if self.display_tap.is_some_and(|(owner, _, _)| owner == session) {
            self.display_tap = None;
        }
        let Some(contact) = self.contact.take_if(|c| c.session == session) else { return };
        let phase = if cancelled { scroll_phase::CANCELLED } else { scroll_phase::ENDED };
        match contact.motion {
            DisplayMotion::Drag => self.post_display(contact.point, DisplayAction::Up),
            DisplayMotion::Scroll => {
                self.post_display(contact.origin, DisplayAction::Scroll { dx: 0.0, dy: 0.0, phase });
            }
            DisplayMotion::Transform { scale, rotation } => {
                for (kind, active) in [(GestureKind::Zoom, scale), (GestureKind::Rotate, rotation)] {
                    if active.is_some() {
                        self.post_display(contact.origin, DisplayAction::Gesture { kind, phase, value: 0.0 });
                    }
                }
            }
        }
    }

    fn held_button(&self) -> Option<MouseButton> {
        [MouseButton::Left, MouseButton::Right, MouseButton::Middle, MouseButton::Back, MouseButton::Forward]
            .into_iter()
            .find(|b| self.os_buttons.contains_key(b))
    }

    fn pointer_move(&mut self, dx: f64, dy: f64, now: Instant) {
        if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) {
            return;
        }
        if let Some((x, y)) = self.motion.advance(now) {
            self.post_move(x, y);
        }
        self.motion.push(dx.clamp(-MAX_MOTION, MAX_MOTION), dy.clamp(-MAX_MOTION, MAX_MOTION), now);
    }

    fn post_move(&mut self, dx: f64, dy: f64) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        let flags = self.flags();
        let drag = self.held_button();
        self.sink.post(Synth::Move { dx, dy, flags, drag });
    }

    fn button_down(&mut self, session: SessionId, button: MouseButton, mods: u16, now: Instant) {
        let Some(state) = self.sessions.get(&session) else {
            return;
        };
        if state.buttons.iter().any(|(b, _)| *b == button) {
            return;
        }
        let temp = self.press_temp_mods(mods);
        let count = self.os_buttons.entry(button).or_insert(0);
        *count += 1;
        if *count == 1 {
            let pos = self.sink.cursor();
            let clicks = self.clicks.register(button, pos, now, self.tuning.double_click_interval);
            let flags = self.flags();
            self.sink.post(Synth::Button { button, down: true, clicks, flags });
        }
        self.session(session, now).buttons.push((button, temp));
    }

    fn button_up(&mut self, session: SessionId, button: MouseButton) {
        let Some(state) = self.sessions.get_mut(&session) else {
            return;
        };
        let Some(index) = state.buttons.iter().position(|(b, _)| *b == button) else {
            return;
        };
        let (_, temp) = state.buttons.remove(index);
        self.release_button(button);
        self.release_temp_mods(temp);
    }

    fn release_button(&mut self, button: MouseButton) {
        let Some(count) = self.os_buttons.get_mut(&button) else {
            return;
        };
        *count -= 1;
        if *count > 0 {
            return;
        }
        self.os_buttons.remove(&button);
        let clicks = self.clicks.current(button);
        let flags = self.flags();
        self.sink.post(Synth::Button { button, down: false, clicks, flags });
    }

    fn click(&mut self, button: MouseButton, clicks: u8, mods: u16, now: Instant) {
        if self.os_buttons.contains_key(&button) {
            // Already held (e.g. drag lock); a click would release someone else's press.
            return;
        }
        let temp = self.press_temp_mods(mods);
        let flags = self.flags();
        let pos = self.sink.cursor();
        let explicit = i64::from(clicks.clamp(1, 3));
        for n in 1..=explicit {
            let count = if explicit > 1 {
                n
            } else {
                self.clicks.register(button, pos, now, self.tuning.double_click_interval)
            };
            self.sink.post(Synth::Button { button, down: true, clicks: count, flags });
            self.sink.post(Synth::Button { button, down: false, clicks: count, flags });
        }
        if explicit > 1 {
            self.clicks = ClickTracker { button: Some(button), at: Some(now), pos, count: explicit };
        }
        self.release_temp_mods(temp);
    }

    fn post_scroll(&mut self, dx: f64, dy: f64, phase: u8, momentum: u8) {
        let flags = self.flags();
        self.sink.post(Synth::Scroll { dx, dy, phase, momentum, flags });
    }

    fn scroll(&mut self, session: SessionId, phase: u8, dx: f64, dy: f64, now: Instant) {
        if !dx.is_finite() || !dy.is_finite() {
            return;
        }
        let (dx, dy) = (dx.clamp(-MAX_MOTION, MAX_MOTION), dy.clamp(-MAX_MOTION, MAX_MOTION));
        self.stop_momentum();
        match phase {
            scroll_phase::BEGAN | scroll_phase::CHANGED => {
                // A gesture that never ended, or another device's, is closed
                // before this one begins.
                let owned = self.scroll.as_ref().is_some_and(|s| s.session == session);
                if (phase == scroll_phase::BEGAN || !owned) && self.scroll.take().is_some() {
                    self.post_scroll(0.0, 0.0, scroll_phase::ENDED, momentum_phase::NONE);
                }
                let phase = if self.scroll.is_some() && phase == scroll_phase::CHANGED {
                    scroll_phase::CHANGED
                } else {
                    scroll_phase::BEGAN
                };
                self.scroll = Some(ScrollGesture { session, last: now });
                self.post_scroll(dx, dy, phase, momentum_phase::NONE);
            }
            // Only the device scrolling ends it; a late end from another
            // device would cut its gesture short.
            scroll_phase::ENDED | scroll_phase::CANCELLED => {
                if self.scroll.as_ref().is_some_and(|s| s.session == session) {
                    self.scroll = None;
                    self.post_scroll(0.0, 0.0, phase, momentum_phase::NONE);
                }
            }
            scroll_phase::NONE => self.post_scroll(dx, dy, scroll_phase::NONE, momentum_phase::NONE),
            _ => {}
        }
    }

    fn gesture(&mut self, session: SessionId, kind: GestureKind, phase: u8, value: f64, now: Instant) {
        if !value.is_finite() {
            return;
        }
        if kind == GestureKind::SmartZoom {
            self.sink.post(Synth::Gesture { kind, phase: scroll_phase::NONE, value: 0.0, flags: self.flags() });
            return;
        }
        let limit = if kind == GestureKind::Zoom { MAX_ZOOM_STEP } else { MAX_ROTATE_STEP };
        let value = value.clamp(-limit, limit);
        let active = self.gestures.iter().position(|g| g.kind == kind);
        match phase {
            scroll_phase::BEGAN | scroll_phase::CHANGED => {
                // As with scrolling, a gesture that never ended, or another
                // device's, is closed before this one begins.
                let continues = match active {
                    Some(i) if phase == scroll_phase::BEGAN || self.gestures[i].session != session => {
                        self.gestures.remove(i);
                        self.sink.post(Synth::Gesture {
                            kind,
                            phase: scroll_phase::ENDED,
                            value: 0.0,
                            flags: self.flags(),
                        });
                        false
                    }
                    Some(i) => {
                        self.gestures[i] = TouchGesture { session, kind, last: now };
                        true
                    }
                    None => false,
                };
                if !continues {
                    self.gestures.push(TouchGesture { session, kind, last: now });
                }
                let phase = if continues { scroll_phase::CHANGED } else { scroll_phase::BEGAN };
                self.sink.post(Synth::Gesture { kind, phase, value, flags: self.flags() });
            }
            scroll_phase::ENDED | scroll_phase::CANCELLED => {
                if let Some(i) = active
                    && self.gestures[i].session == session
                {
                    self.gestures.remove(i);
                    self.sink.post(Synth::Gesture { kind, phase, value: 0.0, flags: self.flags() });
                }
            }
            _ => {}
        }
    }

    fn fling(&mut self, session: SessionId, vx: f64, vy: f64, now: Instant) {
        if !vx.is_finite() || !vy.is_finite() {
            return;
        }
        if self.scroll.take().is_some() {
            self.post_scroll(0.0, 0.0, scroll_phase::ENDED, momentum_phase::NONE);
        }
        let speed = vx.hypot(vy);
        if speed < MOMENTUM_START_SPEED {
            return;
        }
        let scale = (MOMENTUM_MAX_SPEED / speed).min(1.0);
        self.momentum =
            Some(Momentum { session, vx: vx * scale, vy: vy * scale, last: now, started_at: now, began: false });
    }

    fn stop_momentum(&mut self) {
        if let Some(momentum) = self.momentum.take()
            && momentum.began
        {
            self.post_scroll(0.0, 0.0, scroll_phase::NONE, momentum_phase::END);
        }
    }

    fn tick_momentum(&mut self, now: Instant) {
        let friction = self.tuning.momentum_friction.max(0.1);
        let Some(m) = &mut self.momentum else {
            return;
        };
        let dt = now.duration_since(m.last).as_secs_f64();
        if dt < MOMENTUM_FRAME.as_secs_f64() * 0.5 {
            return;
        }
        m.last = now;
        let decay = (-friction * dt).exp();
        m.vx *= decay;
        m.vy *= decay;
        let speed = m.vx.hypot(m.vy);
        if speed < MOMENTUM_STOP_SPEED || now.duration_since(m.started_at) > MOMENTUM_MAX {
            self.stop_momentum();
            return;
        }
        // After a stall, such as long typing, glide on instead of jumping.
        let step = dt.min(MOMENTUM_FRAME.as_secs_f64() * 3.0);
        let (dx, dy) = (m.vx * step, m.vy * step);
        let phase = if m.began { momentum_phase::CONTINUE } else { momentum_phase::BEGIN };
        m.began = true;
        self.post_scroll(dx, dy, scroll_phase::NONE, phase);
    }

    fn media(&mut self, session: SessionId, key: MediaKey, op: PressOp) {
        let Some(state) = self.sessions.get_mut(&session) else {
            return;
        };
        match op {
            PressOp::Down => {
                if state.media.insert(key) {
                    let count = self.os_media.entry(key).or_default();
                    *count += 1;
                    if *count == 1 {
                        self.sink.post(Synth::Media { key, down: true });
                    }
                }
            }
            PressOp::Up => {
                if state.media.remove(&key) {
                    self.release_media(key);
                }
            }
            PressOp::Click => {
                if !self.os_media.contains_key(&key) {
                    self.sink.post(Synth::Media { key, down: true });
                    self.sink.post(Synth::Media { key, down: false });
                }
            }
        }
    }

    fn release_media(&mut self, key: MediaKey) {
        let Some(count) = self.os_media.get_mut(&key) else { return };
        *count -= 1;
        if *count == 0 {
            self.os_media.remove(&key);
            self.sink.post(Synth::Media { key, down: false });
        }
    }

    fn session(&mut self, id: SessionId, now: Instant) -> &mut Session {
        self.sessions.entry(id).or_insert_with(|| Session::new(now))
    }

    fn release_session(&mut self, id: SessionId) {
        self.end_display(id, true);
        if self.repeat.as_ref().is_some_and(|r| r.session == id) {
            self.repeat = None;
        }
        if self.momentum.as_ref().is_some_and(|m| m.session == id) {
            self.stop_momentum();
        }
        if self.scroll.as_ref().is_some_and(|s| s.session == id) {
            self.scroll = None;
            self.post_scroll(0.0, 0.0, scroll_phase::CANCELLED, momentum_phase::NONE);
        }
        let (ended, others): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.gestures).into_iter().partition(|g| g.session == id);
        self.gestures = others;
        for gesture in ended {
            self.sink.post(Synth::Gesture {
                kind: gesture.kind,
                phase: scroll_phase::CANCELLED,
                value: 0.0,
                flags: self.flags(),
            });
        }
        let Some(state) = self.sessions.get_mut(&id) else {
            return;
        };
        let keys = std::mem::take(&mut state.keys);
        let mut temp = std::mem::take(&mut state.temp);
        let buttons = std::mem::take(&mut state.buttons);
        let media = std::mem::take(&mut state.media);

        // Ordinary keys first, while their modifiers are still down.
        for code in keys.iter().copied().filter(|c| !keycodes::is_modifier(*c)) {
            self.release(code);
            self.release_temp_mods(temp.remove(&code).unwrap_or_default());
        }
        for (button, temp) in buttons {
            self.release_button(button);
            self.release_temp_mods(temp);
        }
        for key in media {
            self.release_media(key);
        }
        for code in keys.iter().rev().copied().filter(|c| keycodes::is_modifier(*c)) {
            self.release(code);
        }
    }

    fn release_everything(&mut self) {
        self.stop_momentum();
        let ids: Vec<SessionId> = self.sessions.keys().copied().collect();
        for id in ids {
            self.release_session(id);
        }
    }

    #[cfg(test)]
    pub(crate) fn os_keys_held(&self) -> Vec<KeyCode> {
        self.os_keys.keys().copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keycodes::{flags as f, mods, *};
    use crate::protocol::{KeyCap, KeyboardLayout};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Recorder {
        events: Vec<Synth>,
        cursor: (f64, f64),
    }

    impl EventSink for Recorder {
        fn post(&mut self, event: Synth) {
            self.events.push(event);
        }
        fn cursor(&mut self) -> (f64, f64) {
            self.cursor
        }
    }

    struct Harness {
        engine: Engine<Recorder>,
        now: Instant,
        notices: Arc<Mutex<Vec<Notice>>>,
    }

    const A: SessionId = 1;
    const B: SessionId = 2;
    const CMD: u64 = f::COMMAND | f::DEVICE_LEFT_COMMAND;
    const SHIFT: u64 = f::SHIFT | f::DEVICE_LEFT_SHIFT;

    impl Harness {
        fn new() -> Self {
            let notices = Arc::new(Mutex::new(Vec::new()));
            let sink_notices = notices.clone();
            let mut h = Self {
                engine: Engine::new(Recorder::default(), Box::new(move |n| sink_notices.lock().unwrap().push(n))),
                now: Instant::now(),
                notices,
            };
            h.cmd(Command::Alive(A));
            h.cmd(Command::Alive(B));
            h
        }
        fn cmd(&mut self, command: Command) {
            self.engine.handle(command, self.now);
        }
        fn input(&mut self, session: SessionId, input: Input) {
            self.cmd(Command::Input { session, input });
        }
        fn display(&mut self, op: DisplayOp, x: f64, y: f64) {
            self.cmd(Command::Display {
                session: A,
                point: DisplayPoint { display_id: 7, x, y },
                op,
                retired: Arc::new(false.into()),
                deadline: self.now + Duration::from_millis(500),
            });
        }
        fn key(&mut self, session: SessionId, code: KeyCode, down: bool) {
            self.input(session, Input::Key { code, down, mods: 0, repeat: false });
        }
        fn advance(&mut self, ms: u64) {
            self.now += Duration::from_millis(ms);
            self.engine.tick(self.now);
        }
        /// Events since the last call, without pauses.
        fn take(&mut self) -> Vec<Synth> {
            std::mem::take(&mut self.engine.sink.events).into_iter().filter(|e| !matches!(e, Synth::Pause(_))).collect()
        }
        fn take_raw(&mut self) -> Vec<Synth> {
            std::mem::take(&mut self.engine.sink.events)
        }
    }

    #[test]
    fn display_double_taps_respect_mac_timing_location_and_viewer_lifetime() {
        let mut h = Harness::new();
        h.cmd(Command::Tuning(Tuning { double_click_interval: Duration::from_millis(300), ..Tuning::default() }));
        h.display(DisplayOp::Tap, 0.3, 0.5);
        h.advance(250);
        h.display(DisplayOp::Tap, 0.305, 0.5);
        h.display(DisplayOp::Tap, 0.3, 0.5);
        h.advance(310);
        h.display(DisplayOp::Tap, 0.3, 0.5);
        h.display(DisplayOp::Tap, 0.5, 0.5);
        h.cmd(Command::EndDisplay(A));
        h.display(DisplayOp::Tap, 0.5, 0.5);
        h.display(DisplayOp::RightClick, 0.5, 0.5);
        let clicks: Vec<_> = h
            .take()
            .into_iter()
            .map(|event| match event {
                Synth::Display { action: DisplayAction::Click(button, count), .. } => (button, count),
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        use MouseButton::{Left, Right};
        assert_eq!(clicks, [(Left, 1), (Left, 2), (Left, 1), (Left, 1), (Left, 1), (Left, 1), (Right, 1)]);
    }

    #[test]
    fn display_transform_combines_axes_and_applies_the_last_sample_before_lift() {
        use GestureKind::{Rotate, Zoom};
        use TransformPhase::{Begin, Change, End};
        use scroll_phase::{BEGAN, CHANGED, ENDED};
        let mut h = Harness::new();
        let op = |phase, scale, rotation| DisplayOp::Transform { phase, scale, rotation };
        let point = DisplayPoint { display_id: 7, x: 0.25, y: 0.5 };
        let gesture = |kind, phase, value| Synth::Display {
            point,
            action: DisplayAction::Gesture { kind, phase, value },
            flags: 0,
        };
        h.display(op(Begin, 1.5, 0.0), 0.25, 0.5);
        h.display(op(Change, 1.0, 20.0), 0.75, 0.5); // different anchor
        h.display(op(Change, 0.0, 20.0), 0.25, 0.5); // unusable scale
        h.display(op(Change, 1.5, -30.0), 0.25, 0.5);
        h.display(op(End, 0.75, -40.0), 0.25, 0.5);
        h.display(op(Change, 2.0, 60.0), 0.25, 0.5);
        assert_eq!(
            h.take(),
            [
                gesture(Zoom, BEGAN, 0.5),
                gesture(Rotate, BEGAN, -30.0),
                gesture(Zoom, CHANGED, -0.5),
                gesture(Rotate, CHANGED, -10.0),
                gesture(Zoom, ENDED, 0.0),
                gesture(Rotate, ENDED, 0.0),
            ]
        );
    }

    #[test]
    fn display_transform_cancels_both_axes_once_on_interruption() {
        for reason in ["stop", "watchdog", "release", "other pointer", "pause"] {
            let mut h = Harness::new();
            let op = |phase| DisplayOp::Transform { phase, scale: 4.0, rotation: -120.0 };
            h.display(op(TransformPhase::Begin), 0.25, 0.5);
            h.cmd(Command::EndDisplay(B));
            match reason {
                "stop" => h.cmd(Command::EndDisplay(A)),
                "watchdog" => h.advance(6100),
                "release" => h.input(A, Input::ReleaseAll),
                "other pointer" => h.input(B, Input::Move { dx: 1.0, dy: 0.0 }),
                _ => h.cmd(Command::SetPaused(true)),
            }
            h.display(op(TransformPhase::End), 0.25, 0.5);
            let actions: Vec<_> = h
                .take()
                .into_iter()
                .filter_map(|event| match event {
                    Synth::Display { action: DisplayAction::Gesture { kind, phase, value }, .. } => {
                        Some((kind, phase, value))
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(
                actions,
                [
                    (GestureKind::Zoom, scroll_phase::BEGAN, 1.0),
                    (GestureKind::Rotate, scroll_phase::BEGAN, -90.0),
                    (GestureKind::Zoom, scroll_phase::CANCELLED, 0.0),
                    (GestureKind::Rotate, scroll_phase::CANCELLED, 0.0),
                ],
                "{reason}"
            );
        }
    }

    #[test]
    fn display_scroll_uses_the_original_target_and_includes_the_final_delta() {
        let mut h = Harness::new();
        let point = DisplayPoint { display_id: 7, x: 0.25, y: 0.5 };
        let scroll =
            |dx, dy, phase| Synth::Display { point, flags: 0, action: DisplayAction::Scroll { dx, dy, phase } };
        h.display(DisplayOp::ScrollStart, 0.25, 0.5);
        h.display(DisplayOp::Move, 0.5, 0.25);
        h.display(DisplayOp::End, 0.5, 0.125);
        h.display(DisplayOp::Move, 0.5, 0.0);
        assert_eq!(
            h.take(),
            [
                scroll(0.0, 0.0, scroll_phase::BEGAN),
                scroll(0.25, -0.25, scroll_phase::CHANGED),
                scroll(0.0, -0.125, scroll_phase::CHANGED),
                scroll(0.0, 0.0, scroll_phase::ENDED),
            ]
        );
    }

    #[test]
    fn retired_and_overdue_display_input_can_release_but_not_move_or_click() {
        let mut h = Harness::new();
        for retired in [true, false] {
            let point = DisplayPoint { display_id: 7, x: 0.25, y: 0.5 };
            h.display(DisplayOp::DragStart, point.x, point.y);
            let deadline = if retired { h.now + Duration::from_millis(500) } else { h.now };
            for op in [DisplayOp::Move, DisplayOp::Tap] {
                h.cmd(Command::Display {
                    session: A,
                    point: DisplayPoint { x: 0.75, ..point },
                    op,
                    retired: Arc::new(retired.into()),
                    deadline,
                });
            }
            assert_eq!(
                h.take(),
                [
                    Synth::Display { point, action: DisplayAction::Down, flags: 0 },
                    Synth::Display { point, action: DisplayAction::Up, flags: 0 },
                ]
            );
        }
    }

    #[test]
    fn display_drag_cannot_steal_another_button_and_always_releases_once() {
        let mut h = Harness::new();
        h.input(B, Input::Button { button: MouseButton::Left, op: PressOp::Down, mods: 0 });
        h.take();
        h.display(DisplayOp::DragStart, 0.1, 0.25);
        h.display(DisplayOp::Tap, 0.1, 0.25);
        assert!(h.take().is_empty());
        h.input(B, Input::ReleaseAll);
        h.take();
        let start = DisplayPoint { display_id: 7, x: 0.1, y: 0.25 };
        let end = DisplayPoint { x: 0.3, ..start };
        for reason in ["up", "cancel", "release", "silence", "pause", "disconnect"] {
            h.display(DisplayOp::DragStart, start.x, start.y);
            h.input(B, Input::ReleaseAll);
            h.display(DisplayOp::Move, end.x, end.y);
            match reason {
                "up" => h.display(DisplayOp::End, end.x, end.y),
                "cancel" => h.cmd(Command::EndDisplay(A)),
                "release" => h.input(A, Input::ReleaseAll),
                "silence" => h.advance(6500),
                "pause" => {
                    h.cmd(Command::SetPaused(true));
                    h.cmd(Command::SetPaused(false));
                }
                _ => h.cmd(Command::EndSession(A)),
            }
            h.display(DisplayOp::End, end.x, end.y);
            assert_eq!(
                h.take(),
                [
                    Synth::Display { point: start, action: DisplayAction::Down, flags: 0 },
                    Synth::Display { point: end, action: DisplayAction::Drag, flags: 0 },
                    Synth::Display { point: end, action: DisplayAction::Up, flags: 0 },
                ],
                "{reason}"
            );
        }
    }

    fn flags_ev(code: KeyCode, flags: u64) -> Synth {
        Synth::Flags { code, flags }
    }
    fn key_ev(code: KeyCode, down: bool, flags: u64) -> Synth {
        Synth::Key { code, down, flags, repeat: false }
    }

    #[test]
    fn combo_presses_missing_modifiers_with_settle_time() {
        let mut h = Harness::new();
        h.input(A, Input::Tap { code: KEY_C, mods: mods::COMMAND });
        assert_eq!(
            h.take_raw(),
            vec![
                flags_ev(KEY_COMMAND, CMD),
                Synth::Pause(MOD_SETTLE),
                key_ev(KEY_C, true, CMD),
                Synth::Pause(TAP_HOLD),
                key_ev(KEY_C, false, CMD),
                Synth::Pause(MOD_SETTLE),
                flags_ev(KEY_COMMAND, 0),
            ]
        );
        assert!(h.engine.os_keys_held().is_empty());
    }

    #[test]
    fn right_side_modifiers_press_the_right_key() {
        const RCMD: u64 = f::COMMAND | f::DEVICE_RIGHT_COMMAND;
        let mut h = Harness::new();
        h.input(A, Input::Tap { code: KEY_C, mods: mods::RIGHT_COMMAND });
        assert_eq!(
            h.take(),
            vec![
                flags_ev(KEY_RIGHT_COMMAND, RCMD),
                key_ev(KEY_C, true, RCMD),
                key_ev(KEY_C, false, RCMD),
                flags_ev(KEY_RIGHT_COMMAND, 0),
            ]
        );
        assert!(h.engine.os_keys_held().is_empty());

        // Held for a key, released with it, as hyper key tools expect.
        h.input(A, Input::Key { code: KEY_A, down: true, mods: mods::RIGHT_OPTION | mods::SHIFT, repeat: false });
        h.key(A, KEY_A, false);
        let ropt = f::ALTERNATE | f::DEVICE_RIGHT_OPTION;
        assert_eq!(
            h.take(),
            vec![
                flags_ev(KEY_RIGHT_OPTION, ropt),
                flags_ev(KEY_SHIFT, ropt | SHIFT),
                key_ev(KEY_A, true, ropt | SHIFT),
                key_ev(KEY_A, false, ropt | SHIFT),
                flags_ev(KEY_SHIFT, ropt),
                flags_ev(KEY_RIGHT_OPTION, 0),
            ]
        );
        assert!(h.engine.os_keys_held().is_empty());
    }

    #[test]
    fn a_right_side_request_is_not_satisfied_by_the_left_key() {
        const RCMD: u64 = f::COMMAND | f::DEVICE_RIGHT_COMMAND;
        let mut h = Harness::new();
        h.key(A, KEY_COMMAND, true);
        h.take();
        // A plain ⌘ is already there; a right ⌘ is pressed as well.
        h.input(A, Input::Tap { code: KEY_C, mods: mods::COMMAND });
        h.input(A, Input::Tap { code: KEY_V, mods: mods::RIGHT_COMMAND });
        assert_eq!(
            h.take(),
            vec![
                key_ev(KEY_C, true, CMD),
                key_ev(KEY_C, false, CMD),
                flags_ev(KEY_RIGHT_COMMAND, CMD | RCMD),
                key_ev(KEY_V, true, CMD | RCMD),
                key_ev(KEY_V, false, CMD | RCMD),
                flags_ev(KEY_RIGHT_COMMAND, CMD),
            ]
        );
        h.key(A, KEY_COMMAND, false);
        assert_eq!(h.take(), vec![flags_ev(KEY_COMMAND, 0)]);

        // A held right ⌘ satisfies a plain ⌘ without pressing the left key.
        h.key(A, KEY_RIGHT_COMMAND, true);
        h.input(A, Input::Tap { code: KEY_C, mods: mods::COMMAND | mods::RIGHT_COMMAND });
        h.key(A, KEY_RIGHT_COMMAND, false);
        assert_eq!(
            h.take(),
            vec![
                flags_ev(KEY_RIGHT_COMMAND, RCMD),
                key_ev(KEY_C, true, RCMD),
                key_ev(KEY_C, false, RCMD),
                flags_ev(KEY_RIGHT_COMMAND, 0),
            ]
        );
    }

    #[test]
    fn a_disconnect_releases_right_side_modifiers_held_for_a_key() {
        let mut h = Harness::new();
        h.input(A, Input::Key { code: KEY_A, down: true, mods: mods::RIGHT_COMMAND, repeat: false });
        h.take();
        h.cmd(Command::EndSession(A));
        let events = h.take();
        assert_eq!(
            events,
            vec![key_ev(KEY_A, false, f::COMMAND | f::DEVICE_RIGHT_COMMAND), flags_ev(KEY_RIGHT_COMMAND, 0)]
        );
        assert!(h.engine.os_keys_held().is_empty());
    }

    #[test]
    fn multi_modifier_combo_uses_cumulative_flags_and_reverse_release() {
        let mut h = Harness::new();
        h.input(A, Input::Tap { code: KEY_4, mods: mods::COMMAND | mods::SHIFT });
        assert_eq!(
            h.take(),
            vec![
                flags_ev(KEY_SHIFT, SHIFT),
                flags_ev(KEY_COMMAND, SHIFT | CMD),
                key_ev(KEY_4, true, SHIFT | CMD),
                key_ev(KEY_4, false, SHIFT | CMD),
                flags_ev(KEY_COMMAND, SHIFT),
                flags_ev(KEY_SHIFT, 0),
            ]
        );
    }

    #[test]
    fn held_modifier_is_reused_not_pressed_again() {
        let mut h = Harness::new();
        h.key(A, KEY_COMMAND, true);
        assert_eq!(h.take(), vec![flags_ev(KEY_COMMAND, CMD)]);
        // The client may or may not repeat the held modifier in `mods`.
        h.input(A, Input::Tap { code: KEY_C, mods: 0 });
        h.input(A, Input::Tap { code: KEY_V, mods: mods::COMMAND });
        assert_eq!(
            h.take(),
            vec![
                key_ev(KEY_C, true, CMD),
                key_ev(KEY_C, false, CMD),
                key_ev(KEY_V, true, CMD),
                key_ev(KEY_V, false, CMD),
            ]
        );
        h.key(A, KEY_COMMAND, false);
        assert_eq!(h.take(), vec![flags_ev(KEY_COMMAND, 0)]);
    }

    #[test]
    fn command_tab_switcher_holds_command_across_taps() {
        let mut h = Harness::new();
        h.key(A, KEY_COMMAND, true);
        for _ in 0..3 {
            h.input(A, Input::Tap { code: KEY_TAB, mods: 0 });
        }
        h.key(A, KEY_COMMAND, false);
        let events = h.take();
        let flag_events = events.iter().filter(|e| matches!(e, Synth::Flags { .. })).count();
        assert_eq!(flag_events, 2, "command must be pressed once and released once: {events:?}");
        assert_eq!(
            events.iter().filter(|e| matches!(e, Synth::Key { code: KEY_TAB, down: true, flags: CMD, .. })).count(),
            3
        );
    }

    #[test]
    fn clicks_and_scrolls_keep_held_modifiers_and_carry_their_flags() {
        let mut h = Harness::new();
        h.key(A, KEY_COMMAND, true);
        h.take();
        h.input(A, Input::Button { button: MouseButton::Left, op: PressOp::Click, mods: 0 });
        h.input(A, Input::Scroll { phase: scroll_phase::BEGAN, dx: 0.0, dy: 4.0 });
        h.input(A, Input::Move { dx: 3.0, dy: 1.0 });
        h.input(A, Input::Text { text: "x".into(), mode: TypeMode::Unicode });
        let events = h.take();
        assert!(events.iter().all(|e| !matches!(e, Synth::Flags { .. })), "nothing may release ⌘: {events:?}");
        assert!(matches!(events[0], Synth::Button { down: true, flags: CMD, clicks: 1, .. }));
        assert!(matches!(events[2], Synth::Scroll { flags: CMD, phase: scroll_phase::BEGAN, .. }));
        assert!(matches!(events[3], Synth::Move { flags: CMD, drag: None, .. }));
        assert_eq!(h.engine.os_keys_held(), vec![KEY_COMMAND]);
    }

    #[test]
    fn one_shot_modifiers_on_click_are_temporary() {
        let mut h = Harness::new();
        h.input(A, Input::Button { button: MouseButton::Left, op: PressOp::Click, mods: mods::COMMAND });
        let events = h.take();
        assert_eq!(events.first(), Some(&flags_ev(KEY_COMMAND, CMD)));
        assert_eq!(events.last(), Some(&flags_ev(KEY_COMMAND, 0)));
        assert!(matches!(events[1], Synth::Button { down: true, flags: CMD, .. }));
    }

    #[test]
    fn sticky_modifier_on_key_down_is_held_until_key_up() {
        let mut h = Harness::new();
        h.input(A, Input::Key { code: KEY_A, down: true, mods: mods::SHIFT, repeat: false });
        assert_eq!(h.take(), vec![flags_ev(KEY_SHIFT, SHIFT), key_ev(KEY_A, true, SHIFT)]);
        h.key(A, KEY_A, false);
        assert_eq!(h.take(), vec![key_ev(KEY_A, false, SHIFT), flags_ev(KEY_SHIFT, 0)]);
    }

    #[test]
    fn right_side_modifiers_keep_their_device_bit() {
        let mut h = Harness::new();
        h.key(A, KEY_RIGHT_COMMAND, true);
        h.input(A, Input::Tap { code: KEY_Q, mods: mods::COMMAND });
        let right = f::COMMAND | f::DEVICE_RIGHT_COMMAND;
        assert_eq!(
            h.take(),
            vec![flags_ev(KEY_RIGHT_COMMAND, right), key_ev(KEY_Q, true, right), key_ev(KEY_Q, false, right)]
        );
    }

    #[test]
    fn stray_releases_and_duplicate_presses_are_ignored() {
        let mut h = Harness::new();
        h.key(A, KEY_CONTROL, false);
        h.key(A, KEY_A, false);
        assert!(h.take().is_empty(), "never release a key we did not press");
        h.key(A, KEY_CONTROL, true);
        h.key(A, KEY_CONTROL, true);
        assert_eq!(h.take().len(), 1);
    }

    #[test]
    fn modifiers_are_reference_counted_across_devices() {
        let mut h = Harness::new();
        h.key(A, KEY_COMMAND, true);
        h.key(B, KEY_COMMAND, true);
        h.key(A, KEY_COMMAND, false);
        assert_eq!(h.take(), vec![flags_ev(KEY_COMMAND, CMD)]);
        h.key(B, KEY_COMMAND, false);
        assert_eq!(h.take(), vec![flags_ev(KEY_COMMAND, 0)]);
    }

    #[test]
    fn ending_a_session_releases_keys_then_modifiers() {
        let mut h = Harness::new();
        h.key(A, KEY_COMMAND, true);
        h.key(A, KEY_SHIFT, true);
        h.key(A, KEY_A, true);
        h.input(A, Input::Button { button: MouseButton::Left, op: PressOp::Down, mods: 0 });
        h.input(A, Input::Media { key: MediaKey::FastForward, op: PressOp::Down });
        h.take();
        h.cmd(Command::EndSession(A));
        let events = h.take();
        assert_eq!(events[0], key_ev(KEY_A, false, CMD | SHIFT));
        assert!(matches!(events[1], Synth::Button { down: false, .. }));
        assert_eq!(events[2], Synth::Media { key: MediaKey::FastForward, down: false });
        assert_eq!(events[3], flags_ev(KEY_SHIFT, CMD));
        assert_eq!(events[4], flags_ev(KEY_COMMAND, 0));
        assert!(h.engine.os_keys_held().is_empty());
    }

    #[test]
    fn watchdog_releases_silent_devices() {
        let mut h = Harness::new();
        h.key(A, KEY_OPTION, true);
        h.take();
        h.advance(1000);
        h.cmd(Command::Alive(A));
        h.advance(3500);
        assert!(h.take().is_empty(), "one late heartbeat keeps input held");
        h.advance(2000);
        assert!(h.take().is_empty());
        h.advance(600);
        assert_eq!(h.take(), vec![flags_ev(KEY_OPTION, 0)]);
    }

    #[test]
    fn a_silent_device_stops_repeating_before_it_is_released() {
        let mut h = Harness::new();
        h.input(A, Input::Key { code: KEY_DELETE, down: true, mods: 0, repeat: true });
        h.take();
        h.advance(REPEAT_WATCHDOG.as_millis() as u64);
        assert!(h.engine.repeat.is_none(), "repeat stops on a link that went quiet");
        h.take();
        h.advance(1000);
        assert!(h.take().is_empty(), "the key stays down without repeating");
        h.advance(2000);
        assert_eq!(h.take(), vec![key_ev(KEY_DELETE, false, 0)]);
    }

    #[test]
    fn input_already_queued_stops_when_paused_or_disconnected() {
        let mut h = Harness::new();
        h.key(A, KEY_COMMAND, true);
        h.take();
        // The host flips the interrupt at once; SetPaused is still queued.
        h.engine.interrupts.set_paused(true);
        h.input(A, Input::Tap { code: KEY_A, mods: mods::SHIFT });
        h.input(A, Input::Button { button: MouseButton::Left, op: PressOp::Click, mods: 0 });
        h.input(A, Input::Media { key: MediaKey::PlayPause, op: PressOp::Click });
        assert!(h.take().is_empty(), "queued steps are dropped");
        h.cmd(Command::SetPaused(true));
        assert_eq!(h.take(), vec![flags_ev(KEY_COMMAND, 0)]);
        h.engine.interrupts.set_paused(false);
        h.cmd(Command::SetPaused(false));

        h.engine.interrupts.end(B);
        h.input(B, Input::Tap { code: KEY_A, mods: 0 });
        assert!(h.take().is_empty(), "a device that left can't type");
        h.input(A, Input::Tap { code: KEY_A, mods: 0 });
        assert_eq!(h.take().len(), 2, "other devices are unaffected");
    }

    #[test]
    fn pausing_releases_and_blocks_input() {
        let mut h = Harness::new();
        h.key(A, KEY_COMMAND, true);
        h.take();
        h.cmd(Command::SetPaused(true));
        assert_eq!(h.take(), vec![flags_ev(KEY_COMMAND, 0)]);
        h.input(A, Input::Tap { code: KEY_A, mods: 0 });
        assert!(h.take().is_empty());
        h.cmd(Command::SetPaused(false));
        h.input(A, Input::Tap { code: KEY_A, mods: 0 });
        assert_eq!(h.take().len(), 2);
    }

    #[test]
    fn held_keys_auto_repeat_with_system_timing() {
        let mut h = Harness::new();
        h.cmd(Command::Tuning(Tuning {
            key_repeat_delay: Duration::from_millis(300),
            key_repeat_interval: Duration::from_millis(50),
            ..Tuning::default()
        }));
        h.input(A, Input::Key { code: KEY_DELETE, down: true, mods: 0, repeat: true });
        h.take();
        h.advance(299);
        assert!(h.take().is_empty());
        h.advance(1);
        h.advance(50);
        h.advance(50);
        let repeats = h.take();
        assert_eq!(repeats.len(), 3);
        assert!(repeats.iter().all(|e| matches!(e, Synth::Key { code: KEY_DELETE, down: true, repeat: true, .. })));
        h.key(A, KEY_DELETE, false);
        h.advance(200);
        assert_eq!(h.take(), vec![key_ev(KEY_DELETE, false, 0)]);
    }

    #[test]
    fn tapping_another_key_stops_repeat() {
        let mut h = Harness::new();
        h.input(A, Input::Key { code: KEY_A, down: true, mods: 0, repeat: true });
        h.input(A, Input::Tap { code: KEY_C, mods: 0 });
        h.take();
        h.advance(2000);
        assert!(h.take().iter().all(|e| !matches!(e, Synth::Key { repeat: true, .. })));
    }

    #[test]
    fn clicks_count_like_the_system() {
        let mut h = Harness::new();
        let click = |h: &mut Harness| {
            h.input(A, Input::Button { button: MouseButton::Left, op: PressOp::Click, mods: 0 });
            match h.take()[0] {
                Synth::Button { clicks, .. } => clicks,
                ref other => panic!("{other:?}"),
            }
        };
        assert_eq!(click(&mut h), 1);
        h.advance(100);
        assert_eq!(click(&mut h), 2);
        h.advance(100);
        assert_eq!(click(&mut h), 3);
        h.advance(600);
        assert_eq!(click(&mut h), 1);
        h.advance(100);
        h.engine.sink.cursor = (40.0, 0.0);
        assert_eq!(click(&mut h), 1, "moving away starts a new click sequence");
    }

    #[test]
    fn double_tap_and_hold_drags_with_click_count_two() {
        let mut h = Harness::new();
        h.input(A, Input::Button { button: MouseButton::Left, op: PressOp::Click, mods: 0 });
        h.advance(120);
        h.input(A, Input::Button { button: MouseButton::Left, op: PressOp::Down, mods: 0 });
        h.input(A, Input::Move { dx: 10.0, dy: 0.0 });
        h.input(A, Input::Button { button: MouseButton::Left, op: PressOp::Up, mods: 0 });
        let events = h.take();
        assert!(matches!(events[2], Synth::Button { down: true, clicks: 2, .. }));
        assert!(matches!(events[3], Synth::Move { drag: Some(MouseButton::Left), .. }));
        assert!(matches!(events[4], Synth::Button { down: false, clicks: 2, .. }));
    }

    fn moved(events: &[Synth]) -> (f64, f64, usize) {
        events.iter().fold((0.0, 0.0, 0), |(x, y, n), e| match e {
            Synth::Move { dx, dy, .. } => (x + dx, y + dy, n + 1),
            _ => (x, y, n),
        })
    }

    #[test]
    fn bunched_motion_is_spread_out_and_none_is_lost() {
        let mut h = Harness::new();
        // A steady 60 Hz stream establishes the packet interval.
        for _ in 0..10 {
            h.input(A, Input::Move { dx: 6.0, dy: -3.0 });
            for _ in 0..4 {
                h.advance(4);
            }
        }
        h.take();
        // The last packet of the stream is still gliding.
        let carried = h.engine.motion.remaining;
        // Two packets arrive together, as happens on Wi-Fi.
        h.input(A, Input::Move { dx: 6.0, dy: 0.0 });
        h.input(A, Input::Move { dx: 6.0, dy: 0.0 });
        let (x, _, _) = moved(&h.take());
        assert!(x < 1.0, "a burst must not jump at once: {x}");
        let mut steps = 0;
        for _ in 0..10 {
            h.advance(4);
            if !h.engine.sink.events.is_empty() {
                steps += 1;
            }
        }
        let (x, y, _) = moved(&h.take());
        assert!(steps >= 3, "motion is posted over several frames: {steps}");
        assert!(
            (x - 12.0 - carried.0).abs() < 1e-9 && (y - carried.1).abs() < 1e-9,
            "all motion arrives: {x},{y} (carried {carried:?})"
        );
    }

    #[test]
    fn a_late_packet_does_not_stall_the_pointer() {
        let mut h = Harness::new();
        // A steady 60 Hz stream: 16 ms between packets, posted in 4 ms frames.
        for _ in 0..20 {
            h.input(A, Input::Move { dx: 40.0, dy: 0.0 });
            for _ in 0..4 {
                h.advance(4);
            }
        }
        h.take();
        // The next packet is 4 ms late. Every frame until it lands still moves.
        h.input(A, Input::Move { dx: 40.0, dy: 0.0 });
        let mut stalled = 0;
        for _ in 0..5 {
            h.advance(4);
            if moved(&h.take()).2 == 0 {
                stalled += 1;
            }
        }
        h.input(A, Input::Move { dx: 40.0, dy: 0.0 });
        assert_eq!(stalled, 0, "the pointer stalled for {stalled} frames waiting for a late packet");
        for _ in 0..20 {
            h.advance(4);
        }
        let (x, _, _) = moved(&h.take());
        assert!(x > 0.0);
    }

    #[test]
    fn steady_motion_keeps_its_speed_and_nothing_is_lost() {
        let mut h = Harness::new();
        for _ in 0..30 {
            h.input(A, Input::Move { dx: 30.0, dy: 0.0 });
            for _ in 0..4 {
                h.advance(4);
            }
        }
        // Once settled, each 16 ms carries one packet's worth of motion.
        h.take();
        let mut per_packet = Vec::new();
        for _ in 0..10 {
            h.input(A, Input::Move { dx: 30.0, dy: 0.0 });
            for _ in 0..4 {
                h.advance(4);
            }
            per_packet.push(moved(&h.take()).0);
        }
        for step in &per_packet {
            assert!((step - 30.0).abs() < 3.0, "uneven motion: {per_packet:?}");
        }
        h.advance(100);
        assert!(h.engine.motion.idle(), "all motion is posted once the finger stops");
    }

    #[test]
    fn a_click_first_posts_motion_still_in_flight() {
        let mut h = Harness::new();
        h.input(A, Input::Move { dx: 20.0, dy: 10.0 });
        h.input(A, Input::Button { button: MouseButton::Left, op: PressOp::Click, mods: 0 });
        let events = h.take();
        let (x, y, _) = moved(&events);
        assert_eq!((x, y), (20.0, 10.0));
        assert!(matches!(events.last(), Some(Synth::Button { down: false, .. })));
        assert!(matches!(events[events.len() - 3], Synth::Move { .. }));
    }

    #[test]
    fn a_disconnect_mid_drag_finishes_the_motion_before_letting_go() {
        let mut h = Harness::new();
        h.input(A, Input::Button { button: MouseButton::Left, op: PressOp::Down, mods: 0 });
        h.input(A, Input::Move { dx: 20.0, dy: 0.0 });
        h.cmd(Command::EndSession(A));
        h.advance(50);
        let events = h.take();
        assert_eq!(moved(&events).0, 20.0);
        let up = events.iter().position(|e| matches!(e, Synth::Button { down: false, .. })).unwrap();
        assert!(events[..up].iter().any(|e| matches!(e, Synth::Move { drag: Some(MouseButton::Left), .. })));
        assert!(!events[up..].iter().any(|e| matches!(e, Synth::Move { .. })));
    }

    #[test]
    fn pausing_drops_motion_in_flight() {
        let mut h = Harness::new();
        h.input(A, Input::Move { dx: 20.0, dy: 0.0 });
        h.cmd(Command::SetPaused(true));
        h.advance(50);
        assert_eq!(moved(&h.take()).2, 0);
    }

    #[test]
    fn explicit_double_click_counts_up() {
        let mut h = Harness::new();
        h.input(A, Input::Click { button: MouseButton::Left, clicks: 2, mods: 0 });
        let counts: Vec<i64> = h
            .take()
            .into_iter()
            .filter_map(|e| match e {
                Synth::Button { clicks, .. } => Some(clicks),
                _ => None,
            })
            .collect();
        assert_eq!(counts, vec![1, 1, 2, 2]);
    }

    #[test]
    fn scroll_phases_are_completed_and_momentum_follows_a_fling() {
        let mut h = Harness::new();
        h.input(A, Input::Scroll { phase: scroll_phase::CHANGED, dx: 0.0, dy: 5.0 });
        h.input(A, Input::Scroll { phase: scroll_phase::CHANGED, dx: 0.0, dy: 5.0 });
        h.input(A, Input::Fling { vx: 0.0, vy: 1500.0 });
        let phases: Vec<(u8, u8)> = h
            .take()
            .into_iter()
            .filter_map(|e| match e {
                Synth::Scroll { phase, momentum, .. } => Some((phase, momentum)),
                _ => None,
            })
            .collect();
        assert_eq!(phases, vec![(1, 0), (2, 0), (4, 0)]);

        h.advance(8);
        h.advance(8);
        let events = h.take();
        assert!(matches!(events[0], Synth::Scroll { momentum: momentum_phase::BEGIN, dy, .. } if dy > 0.0));
        assert!(matches!(events[1], Synth::Scroll { momentum: momentum_phase::CONTINUE, .. }));

        h.input(A, Input::Touch);
        assert_eq!(
            h.take(),
            vec![Synth::Scroll { dx: 0.0, dy: 0.0, phase: 0, momentum: momentum_phase::END, flags: 0 }]
        );
    }

    #[test]
    fn momentum_decays_to_a_stop() {
        let mut h = Harness::new();
        h.input(A, Input::Fling { vx: 0.0, vy: 900.0 });
        for _ in 0..1000 {
            h.advance(8);
        }
        let events = h.take();
        assert!(matches!(events.last(), Some(Synth::Scroll { momentum: momentum_phase::END, .. })));
        assert!(h.engine.momentum.is_none());
    }

    #[test]
    fn a_new_scroll_gesture_ends_the_previous_one() {
        let mut h = Harness::new();
        h.input(A, Input::Scroll { phase: scroll_phase::BEGAN, dx: 0.0, dy: 1.0 });
        h.input(B, Input::Scroll { phase: scroll_phase::BEGAN, dx: 0.0, dy: 2.0 });
        h.input(B, Input::Scroll { phase: scroll_phase::ENDED, dx: 0.0, dy: 0.0 });
        let phases: Vec<u8> = h
            .take()
            .into_iter()
            .filter_map(|e| match e {
                Synth::Scroll { phase, .. } => Some(phase),
                _ => None,
            })
            .collect();
        assert_eq!(phases, [scroll_phase::BEGAN, scroll_phase::ENDED, scroll_phase::BEGAN, scroll_phase::ENDED]);
    }

    #[test]
    fn only_the_device_scrolling_can_end_its_gesture_and_another_takes_over() {
        let mut h = Harness::new();
        let scroll = |phase| Input::Scroll { phase, dx: 0.0, dy: 1.0 };
        h.input(A, scroll(scroll_phase::BEGAN));
        h.input(B, scroll(scroll_phase::ENDED));
        h.input(A, scroll(scroll_phase::CHANGED));
        h.input(B, scroll(scroll_phase::CHANGED));
        h.cmd(Command::EndSession(A));
        let phases: Vec<u8> = h
            .take()
            .into_iter()
            .filter_map(|e| match e {
                Synth::Scroll { phase, .. } => Some(phase),
                _ => None,
            })
            .collect();
        assert_eq!(phases, [scroll_phase::BEGAN, scroll_phase::CHANGED, scroll_phase::ENDED, scroll_phase::BEGAN]);

        h.input(B, Input::Gesture { kind: GestureKind::Zoom, phase: scroll_phase::BEGAN, value: 0.1 });
        h.input(A, Input::Gesture { kind: GestureKind::Zoom, phase: scroll_phase::ENDED, value: 0.0 });
        assert!(h.engine.gestures.iter().any(|g| g.session == B), "another device's end leaves the zoom going");
    }

    #[test]
    fn a_key_another_device_holds_still_types() {
        let mut h = Harness::new();
        h.key(A, KEY_DELETE, true);
        h.take();
        h.input(B, Input::Edit { delete: 2, insert: String::new() });
        h.input(B, Input::Tap { code: KEY_DELETE, mods: 0 });
        let events = h.take();
        let repeats = events
            .iter()
            .filter(|e| matches!(e, Synth::Key { code: KEY_DELETE, down: true, repeat: true, .. }))
            .count();
        assert_eq!(repeats, 3, "{events:?}");
        assert!(!events.iter().any(|e| matches!(e, Synth::Key { down: false, .. })), "A's hold carries on");
    }

    fn gestures(events: Vec<Synth>) -> Vec<(GestureKind, u8, f64)> {
        events
            .into_iter()
            .filter_map(|e| match e {
                Synth::Gesture { kind, phase, value, .. } => Some((kind, phase, value)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn zoom_and_rotation_run_side_by_side() {
        use GestureKind::{Rotate, Zoom};
        use scroll_phase::{BEGAN, CHANGED, ENDED};
        let mut h = Harness::new();
        h.input(A, Input::Gesture { kind: Zoom, phase: BEGAN, value: 0.1 });
        h.input(A, Input::Gesture { kind: Rotate, phase: BEGAN, value: 5.0 });
        h.input(A, Input::Gesture { kind: Zoom, phase: CHANGED, value: 9.0 });
        h.input(A, Input::Gesture { kind: Rotate, phase: ENDED, value: 0.0 });
        h.input(A, Input::Gesture { kind: Zoom, phase: ENDED, value: 0.0 });
        assert_eq!(
            gestures(h.take()),
            [
                (Zoom, BEGAN, 0.1),
                (Rotate, BEGAN, 5.0),
                (Zoom, CHANGED, MAX_ZOOM_STEP),
                (Rotate, ENDED, 0.0),
                (Zoom, ENDED, 0.0)
            ]
        );
        // An end with nothing in progress posts nothing.
        h.input(A, Input::Gesture { kind: Zoom, phase: ENDED, value: 0.0 });
        assert!(h.take().is_empty());
    }

    #[test]
    fn a_change_without_a_start_begins_the_gesture() {
        let mut h = Harness::new();
        h.input(A, Input::Gesture { kind: GestureKind::Zoom, phase: scroll_phase::CHANGED, value: 0.2 });
        assert_eq!(gestures(h.take()), [(GestureKind::Zoom, scroll_phase::BEGAN, 0.2)]);
    }

    #[test]
    fn gestures_end_when_abandoned_or_released() {
        let mut h = Harness::new();
        h.input(A, Input::Gesture { kind: GestureKind::Rotate, phase: scroll_phase::BEGAN, value: 3.0 });
        h.take();
        h.advance(GESTURE_STALE.as_millis() as u64 + 50);
        assert_eq!(gestures(h.take()), [(GestureKind::Rotate, scroll_phase::ENDED, 0.0)]);

        h.input(A, Input::Gesture { kind: GestureKind::Zoom, phase: scroll_phase::BEGAN, value: 0.1 });
        h.input(B, Input::Gesture { kind: GestureKind::Rotate, phase: scroll_phase::BEGAN, value: 1.0 });
        h.take();
        h.input(A, Input::ReleaseAll);
        assert_eq!(gestures(h.take()), [(GestureKind::Zoom, scroll_phase::CANCELLED, 0.0)]);
    }

    #[test]
    fn smart_zoom_is_a_single_event() {
        let mut h = Harness::new();
        h.input(A, Input::Gesture { kind: GestureKind::SmartZoom, phase: scroll_phase::ENDED, value: f64::NAN });
        h.input(A, Input::Gesture { kind: GestureKind::SmartZoom, phase: scroll_phase::NONE, value: 0.0 });
        assert_eq!(gestures(h.take()), [(GestureKind::SmartZoom, scroll_phase::NONE, 0.0)]);
    }

    #[test]
    fn momentum_stops_when_its_device_leaves() {
        let mut h = Harness::new();
        h.input(A, Input::Fling { vx: 0.0, vy: 1500.0 });
        h.advance(8);
        h.take();
        h.input(B, Input::ReleaseAll);
        h.advance(8);
        assert!(!h.take().is_empty(), "another device letting go leaves it gliding");
        h.cmd(Command::EndSession(A));
        assert_eq!(
            h.take(),
            vec![Synth::Scroll { dx: 0.0, dy: 0.0, phase: 0, momentum: momentum_phase::END, flags: 0 }]
        );
        h.advance(8);
        assert!(h.take().is_empty());
    }

    #[test]
    fn momentum_glides_on_after_a_stall() {
        let mut h = Harness::new();
        h.input(A, Input::Fling { vx: 0.0, vy: 3000.0 });
        h.advance(500);
        let [Synth::Scroll { dy, .. }] = h.take()[..] else { panic!("one momentum frame") };
        assert!(dy > 0.0 && dy < 3000.0 * MOMENTUM_FRAME.as_secs_f64() * 3.0, "{dy}");
    }

    #[test]
    fn abandoned_scroll_gesture_is_ended() {
        let mut h = Harness::new();
        h.input(A, Input::Scroll { phase: scroll_phase::BEGAN, dx: 0.0, dy: 1.0 });
        h.take();
        h.advance(400);
        assert!(matches!(h.take()[..], [Synth::Scroll { phase: scroll_phase::ENDED, .. }]));
    }

    #[test]
    fn char_combos_follow_the_mac_layout() {
        let mut h = Harness::new();
        // AZERTY: the key labelled "q" sits at the ANSI "a" position.
        let layout = KeyboardLayout {
            id: "fr".into(),
            name: "French".into(),
            iso: true,
            keys: vec![
                KeyCap {
                    code: KEY_A,
                    base: "q".into(),
                    shift: "Q".into(),
                    option: String::new(),
                    option_shift: String::new(),
                    dead: 0,
                },
                KeyCap {
                    code: KEY_Q,
                    base: "a".into(),
                    shift: "A".into(),
                    option: String::new(),
                    option_shift: String::new(),
                    dead: 0,
                },
            ],
        };
        h.cmd(Command::Layout(LayoutMap::from_layout(&layout)));
        h.input(A, Input::CharTap { ch: 'Q', fallback: KEY_Q, mods: mods::COMMAND });
        let events = h.take();
        assert!(events.contains(&key_ev(KEY_A, true, CMD)), "{events:?}");
        h.input(A, Input::CharTap { ch: 'z', fallback: 0x06, mods: mods::COMMAND });
        assert!(h.take().contains(&key_ev(0x06, true, CMD)), "unknown chars fall back to ANSI");
    }

    #[test]
    fn keystroke_typing_uses_layout_and_unicode_fallback() {
        let mut h = Harness::new();
        let layout = KeyboardLayout {
            id: "us".into(),
            name: "US".into(),
            iso: false,
            keys: vec![KeyCap {
                code: KEY_A,
                base: "a".into(),
                shift: "A".into(),
                option: "å".into(),
                option_shift: "Å".into(),
                dead: 0,
            }],
        };
        h.cmd(Command::Layout(LayoutMap::from_layout(&layout)));
        h.input(A, Input::Text { text: "aA😀\n".into(), mode: TypeMode::Keystrokes });
        assert_eq!(
            h.take(),
            vec![
                key_ev(KEY_A, true, 0),
                key_ev(KEY_A, false, 0),
                flags_ev(KEY_SHIFT, SHIFT),
                key_ev(KEY_A, true, SHIFT),
                key_ev(KEY_A, false, SHIFT),
                flags_ev(KEY_SHIFT, 0),
                Synth::Text { text: "😀".into() },
                key_ev(KEY_RETURN, true, 0),
                key_ev(KEY_RETURN, false, 0),
            ]
        );
    }

    #[test]
    fn dictation_edits_delete_then_insert() {
        let mut h = Harness::new();
        h.input(A, Input::Edit { delete: 2, insert: "lo".into() });
        assert_eq!(
            h.take(),
            vec![
                key_ev(KEY_DELETE, true, 0),
                key_ev(KEY_DELETE, false, 0),
                key_ev(KEY_DELETE, true, 0),
                key_ev(KEY_DELETE, false, 0),
                Synth::Text { text: "lo".into() },
            ]
        );
    }

    #[test]
    fn typed_text_ignores_held_modifiers() {
        let mut h = Harness::new();
        let layout = KeyboardLayout {
            id: "us".into(),
            name: "US".into(),
            iso: false,
            keys: vec![KeyCap {
                code: KEY_A,
                base: "a".into(),
                shift: "A".into(),
                option: "å".into(),
                option_shift: "Å".into(),
                dead: 0,
            }],
        };
        h.cmd(Command::Layout(LayoutMap::from_layout(&layout)));
        h.key(B, KEY_COMMAND, true);
        h.take();
        h.input(A, Input::Edit { delete: 1, insert: String::new() });
        h.input(A, Input::Text { text: "aA\n".into(), mode: TypeMode::Keystrokes });
        assert_eq!(
            h.take(),
            vec![
                key_ev(KEY_DELETE, true, 0),
                key_ev(KEY_DELETE, false, 0),
                key_ev(KEY_A, true, 0),
                key_ev(KEY_A, false, 0),
                flags_ev(KEY_SHIFT, SHIFT | CMD),
                key_ev(KEY_A, true, SHIFT),
                key_ev(KEY_A, false, SHIFT),
                flags_ev(KEY_SHIFT, CMD),
                key_ev(KEY_RETURN, true, 0),
                key_ev(KEY_RETURN, false, 0),
            ],
            "another device's ⌘ never turns typing into shortcuts"
        );
        // The ⌘ itself stays held for the device holding it.
        h.input(B, Input::Tap { code: KEY_Q, mods: 0 });
        assert!(h.take().contains(&key_ev(KEY_Q, true, CMD)));
    }

    #[test]
    fn arrows_with_control_carry_fn_and_keypad_bits() {
        let mut h = Harness::new();
        h.input(A, Input::Tap { code: KEY_LEFT, mods: mods::CONTROL });
        let ctrl = f::CONTROL | f::DEVICE_LEFT_CONTROL;
        assert!(h.take().contains(&key_ev(KEY_LEFT, true, ctrl | f::SECONDARY_FN | f::NUMERIC_PAD)));
    }

    #[test]
    fn caps_lock_toggles_instead_of_holding() {
        let mut h = Harness::new();
        h.key(A, KEY_CAPS_LOCK, true);
        h.key(A, KEY_CAPS_LOCK, false);
        assert_eq!(h.take(), vec![Synth::ToggleCapsLock]);
        assert!(h.engine.os_keys_held().is_empty());
    }

    #[test]
    fn lone_modifier_tap_presses_and_releases() {
        let mut h = Harness::new();
        h.input(A, Input::Tap { code: KEY_FUNCTION, mods: 0 });
        assert_eq!(h.take(), vec![flags_ev(KEY_FUNCTION, f::SECONDARY_FN), flags_ev(KEY_FUNCTION, 0)]);
    }

    #[test]
    fn media_keys_are_released_with_the_session() {
        let mut h = Harness::new();
        h.input(A, Input::Media { key: MediaKey::VolumeUp, op: PressOp::Click });
        assert_eq!(
            h.take(),
            vec![
                Synth::Media { key: MediaKey::VolumeUp, down: true },
                Synth::Media { key: MediaKey::VolumeUp, down: false }
            ]
        );
    }

    #[test]
    fn one_device_cannot_release_another_devices_held_media_key() {
        let mut h = Harness::new();
        let key = MediaKey::Rewind;
        for session in [A, B] {
            h.input(session, Input::Media { key, op: PressOp::Down });
        }
        assert_eq!(h.take(), vec![Synth::Media { key, down: true }]);
        h.cmd(Command::EndSession(A));
        h.input(B, Input::Media { key, op: PressOp::Click });
        assert!(h.take().is_empty(), "disconnects and clicks must leave the remaining hold alone");
        h.input(B, Input::Media { key, op: PressOp::Up });
        assert_eq!(h.take(), vec![Synth::Media { key, down: false }]);

        h.input(B, Input::Media { key, op: PressOp::Down });
        h.take();
        h.cmd(Command::SetPaused(true));
        assert_eq!(h.take(), vec![Synth::Media { key, down: false }]);
    }

    #[test]
    fn drag_lock_blocks_conflicting_clicks() {
        let mut h = Harness::new();
        h.input(A, Input::Button { button: MouseButton::Left, op: PressOp::Down, mods: 0 });
        h.input(B, Input::Button { button: MouseButton::Left, op: PressOp::Click, mods: 0 });
        assert_eq!(h.take().len(), 1, "a click must not release a held drag");
    }

    /// A Mac whose Caps Lock state the test controls.
    struct Caps {
        events: Vec<Synth>,
        on: bool,
    }

    impl EventSink for Caps {
        fn post(&mut self, event: Synth) {
            match event {
                Synth::ToggleCapsLock => self.on = !self.on,
                Synth::SetCapsLock(on) => self.on = on,
                _ => {}
            }
            self.events.push(event);
        }
        fn cursor(&mut self) -> (f64, f64) {
            (0.0, 0.0)
        }
        fn caps_lock(&mut self) -> Option<bool> {
            Some(self.on)
        }
    }

    #[test]
    fn keystroke_typing_turns_caps_lock_off_for_the_letters() {
        let mut engine = Engine::new(Caps { events: Vec::new(), on: true }, Box::new(|_| {}));
        engine.layout.chars.insert('h', (KEY_A, 0));
        let now = Instant::now();
        let text = |text: &str, mode| Command::Input { session: A, input: Input::Text { text: text.into(), mode } };
        engine.handle(text("h", TypeMode::Keystrokes), now);
        let events = std::mem::take(&mut engine.sink.events);
        assert_eq!(events.first(), Some(&Synth::SetCapsLock(false)), "{events:?}");
        assert_eq!(events.last(), Some(&Synth::SetCapsLock(true)), "{events:?}");
        assert!(events.iter().any(|e| matches!(e, Synth::Key { code: KEY_A, down: true, flags: 0, .. })));
        assert!(engine.sink.on, "Caps Lock is back on");

        // Unicode text and text without letters are typed as they are.
        engine.handle(text("h", TypeMode::Unicode), now);
        engine.handle(text("42", TypeMode::Keystrokes), now);
        assert!(!engine.sink.events.iter().any(|e| matches!(e, Synth::SetCapsLock(_))));
    }

    #[test]
    fn runtime_typing_hides_synthetic_caps_lock_changes() {
        let notices = Arc::new(Mutex::new(Vec::new()));
        let captured = notices.clone();
        let mut engine = Engine::new(
            Caps { events: Vec::new(), on: true },
            Box::new(move |notice| captured.lock().unwrap().push(notice)),
        );
        engine.layout.chars.insert('h', (KEY_A, 0));
        let (tx, rx) = mpsc::channel();
        engine.rx = Some(rx);
        engine.tick(Instant::now());
        engine.handle(
            Command::Input { session: A, input: Input::Text { text: "hhh".into(), mode: TypeMode::Keystrokes } },
            Instant::now(),
        );
        engine.tick(Instant::now());
        assert_eq!(*notices.lock().unwrap(), [Notice::CapsLock(true)]);
        assert!(engine.sink.on);
        drop(tx);
        let input = InputEngine::spawn(|| Caps { events: Vec::new(), on: true }, Box::new(|_| {}));
        assert_eq!(input.caps_lock(), Some(true), "the initial state does not wait for the first watchdog tick");
    }

    #[test]
    fn devices_hear_when_caps_lock_changes() {
        let notices = Arc::new(Mutex::new(Vec::new()));
        let n2 = notices.clone();
        let sink = Caps { events: Vec::new(), on: false };
        let mut engine = Engine::new(sink, Box::new(move |n| n2.lock().unwrap().push(n)));
        let now = Instant::now();
        engine.tick(now);
        engine.handle(
            Command::Input {
                session: A,
                input: Input::Key { code: KEY_CAPS_LOCK, down: true, mods: 0, repeat: false },
            },
            now,
        );
        engine.tick(now);
        assert_eq!(*notices.lock().unwrap(), vec![Notice::CapsLock(false), Notice::CapsLock(true)]);
    }

    #[test]
    fn missing_permission_is_reported_once_per_interval() {
        struct Denied(Recorder);
        impl EventSink for Denied {
            fn post(&mut self, e: Synth) {
                self.0.post(e)
            }
            fn cursor(&mut self) -> (f64, f64) {
                (0.0, 0.0)
            }
            fn can_post(&mut self) -> bool {
                false
            }
        }
        let notices = Arc::new(Mutex::new(Vec::new()));
        let n2 = notices.clone();
        let mut engine = Engine::new(Denied(Recorder::default()), Box::new(move |n| n2.lock().unwrap().push(n)));
        let now = Instant::now();
        for _ in 0..5 {
            engine.handle(Command::Input { session: A, input: Input::Tap { code: KEY_A, mods: 0 } }, now);
        }
        assert_eq!(*notices.lock().unwrap(), vec![Notice::NoPermission(A)]);
        let _ = Harness::new().notices;
    }

    #[test]
    fn long_typing_stops_when_the_session_ends_or_input_pauses() {
        // Ends the session from "another thread" once the first piece is typed,
        // the way a disconnect arrives while the engine is busy typing.
        struct Interrupting {
            events: Vec<Synth>,
            interrupts: Arc<Interrupts>,
            pause: bool,
        }
        impl EventSink for Interrupting {
            fn post(&mut self, e: Synth) {
                if matches!(e, Synth::Text { .. } | Synth::Key { down: true, .. }) {
                    if self.pause {
                        self.interrupts.set_paused(true);
                    } else {
                        self.interrupts.end(A);
                    }
                }
                self.events.push(e);
            }
            fn cursor(&mut self) -> (f64, f64) {
                (0.0, 0.0)
            }
        }
        let text = "word ".repeat(200);
        for (pause, mode) in [(false, TypeMode::Unicode), (true, TypeMode::Keystrokes)] {
            let interrupts = Arc::new(Interrupts::default());
            let sink = Interrupting { events: Vec::new(), interrupts: interrupts.clone(), pause };
            let mut engine = Engine::new(sink, Box::new(|_| {}));
            engine.interrupts = interrupts.clone();
            engine.layout.chars.insert('w', (KEY_A, 0));
            let now = Instant::now();
            engine.handle(Command::Input { session: A, input: Input::Text { text: text.clone(), mode } }, now);
            let typed =
                engine.sink.events.iter().filter(|e| matches!(e, Synth::Text { .. } | Synth::Key { down: true, .. }));
            assert_eq!(typed.count(), 1, "stops after the piece in progress: {:?}", engine.sink.events);
            assert!(engine.os_keys_held().is_empty());

            if !pause {
                engine.handle(Command::EndSession(A), now);
                assert!(!interrupts.should_stop(A), "the engine forgets ended sessions");
                let before = engine.sink.events.len();
                let late = Input::Text { text: "late".into(), mode: TypeMode::Unicode };
                engine.handle(Command::Input { session: A, input: late }, now);
                assert_eq!(engine.sink.events.len(), before, "input for an ended session is dropped");
                assert!(!engine.sessions.contains_key(&A));
            }
        }
    }

    #[test]
    fn other_devices_are_served_while_a_long_text_is_typed() {
        let mut h = Harness::new();
        let (tx, rx) = mpsc::channel();
        h.engine.rx = Some(rx);
        h.engine.layout.chars.insert('w', (KEY_A, 0));
        let (flushed_tx, flushed) = mpsc::channel();
        let key = |code, down| Input::Key { code, down, mods: 0, repeat: false };
        tx.send(Command::Input { session: B, input: key(KEY_Q, true) }).unwrap();
        tx.send(Command::Input { session: A, input: Input::Tap { code: KEY_C, mods: 0 } }).unwrap();
        tx.send(Command::Flush(flushed_tx)).unwrap();
        tx.send(Command::Input { session: B, input: key(KEY_Q, false) }).unwrap();
        h.input(A, Input::Text { text: "w".repeat(50), mode: TypeMode::Keystrokes });

        let events = h.take();
        let at = |code, down| {
            events.iter().position(|e| matches!(e, Synth::Key { code: c, down: d, .. } if *c == code && *d == down))
        };
        let last_typed = events.iter().rposition(|e| matches!(e, Synth::Key { code: KEY_A, .. })).unwrap();
        assert!(at(KEY_Q, true).unwrap() < last_typed, "another device's key goes through mid-text");
        assert!(at(KEY_Q, false).unwrap() < last_typed, "and so does its key-up");
        assert_eq!(at(KEY_C, true), None, "the typing device's next key waits for its text");
        assert!(flushed.try_recv().is_err(), "a flush waits for the text queued before it");

        while let Some(command) = h.engine.backlog.pop_front() {
            h.engine.handle(command, h.now);
        }
        assert!(h.take().contains(&key_ev(KEY_C, true, 0)));
        assert!(flushed.try_recv().is_ok());
    }

    #[test]
    fn key_repeat_stops_after_a_minute() {
        let mut engine = Engine::new(Recorder::default(), Box::new(|_| {}));
        let now = Instant::now();
        engine.handle(
            Command::Input { session: A, input: Input::Key { code: KEY_A, down: true, mods: 0, repeat: true } },
            now,
        );
        // The device stays connected, only its key-up never arrives.
        let mut at = now;
        while at < now + MAX_REPEAT - Duration::from_secs(1) {
            at += Duration::from_millis(500);
            engine.handle(Command::Alive(A), at);
            engine.tick(at);
        }
        assert!(engine.repeat.is_some());
        at += Duration::from_secs(2);
        engine.handle(Command::Alive(A), at);
        engine.tick(at);
        assert!(engine.repeat.is_none(), "a lost key-up can't repeat forever");
    }
}
