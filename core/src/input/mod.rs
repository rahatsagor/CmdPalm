//! Input injection.
//!
//! Every synthetic event is produced by a single engine thread ([`engine`]).
//! The engine owns all held-key, button, repeat and momentum state, so events
//! from several devices are serialized and a modifier can never be released by
//! one code path while another still relies on it. The engine emits abstract
//! [`Synth`] events into an [`EventSink`]; [`mac::MacSink`] turns them into
//! CGEvents, and tests use a recording sink to assert exact sequences.

pub mod engine;
#[cfg(target_os = "macos")]
pub mod mac;
pub mod text;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::keycodes::KeyCode;
use crate::protocol::{DisplayOp, MediaKey, MouseButton, PressOp};

pub use engine::{InputEngine, Notice};

pub type SessionId = u64;

/// Written to `kCGEventSourceUserData` on every event CmdPalm posts so they
/// can be told apart from hardware events ("CMDP").
pub const EVENT_MARKER: i64 = 0x434D_4450;

/// `kCGScrollWheelEventScrollPhase` values (`CGScrollPhase`).
pub mod scroll_phase {
    pub const NONE: u8 = 0;
    pub const BEGAN: u8 = 1;
    pub const CHANGED: u8 = 2;
    pub const ENDED: u8 = 4;
    pub const CANCELLED: u8 = 8;
    pub const MAY_BEGIN: u8 = 128;
}

/// `kCGScrollWheelEventMomentumPhase` values (`CGMomentumScrollPhase`).
pub mod momentum_phase {
    pub const NONE: u8 = 0;
    pub const BEGIN: u8 = 1;
    pub const CONTINUE: u8 = 2;
    pub const END: u8 = 3;
}

/// Trackpad gestures that apps handle themselves, such as zooming a map or
/// turning a photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GestureKind {
    /// Pinch to zoom in or out.
    Zoom,
    /// Turn two fingers to rotate.
    Rotate,
    /// Double-tap with two fingers to zoom in on what's under the pointer.
    SmartZoom,
}

impl GestureKind {
    pub fn from_wire(kind: u8) -> Option<Self> {
        match kind {
            1 => Some(Self::Zoom),
            2 => Some(Self::Rotate),
            3 => Some(Self::SmartZoom),
            _ => None,
        }
    }
}

/// A point on the current capture, independent of stream quality and Retina scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DisplayPoint {
    pub display_id: u32,
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DisplayAction {
    Focus,
    Click(MouseButton, i64),
    Down,
    Drag,
    Up,
    /// Deltas are fractions of the display size, anchored at the first touch.
    Scroll {
        dx: f64,
        dy: f64,
        phase: u8,
    },
    Gesture {
        kind: GestureKind,
        phase: u8,
        value: f64,
    },
}

/// A platform-neutral synthetic event. `flags` never includes Caps Lock or
/// the non-coalesced bit; the sink adds those from live system state.
#[derive(Debug, Clone, PartialEq)]
pub enum Synth {
    /// A modifier key changed state (`kCGEventFlagsChanged`). `flags` is the
    /// modifier state *after* the change.
    Flags {
        code: KeyCode,
        flags: u64,
    },
    Key {
        code: KeyCode,
        down: bool,
        flags: u64,
        repeat: bool,
    },
    /// Unicode text injected as a single keyboard event.
    Text {
        text: String,
    },
    /// Relative pointer motion. `drag` names the held button, if any, so the
    /// sink posts the matching `*MouseDragged` event type.
    Move {
        dx: f64,
        dy: f64,
        flags: u64,
        drag: Option<MouseButton>,
    },
    Button {
        button: MouseButton,
        down: bool,
        clicks: i64,
        flags: u64,
    },
    Display {
        point: DisplayPoint,
        action: DisplayAction,
        flags: u64,
    },
    Scroll {
        dx: f64,
        dy: f64,
        phase: u8,
        momentum: u8,
        flags: u64,
    },
    Media {
        key: MediaKey,
        down: bool,
    },
    /// A trackpad gesture event. `phase` uses the `scroll_phase` values;
    /// `value` is the change in magnification or the rotation in degrees.
    Gesture {
        kind: GestureKind,
        phase: u8,
        value: f64,
        flags: u64,
    },
    ToggleCapsLock,
    SetCapsLock(bool),
    Pause(Duration),
}

pub trait EventSink: 'static {
    fn post(&mut self, event: Synth);
    /// Current cursor location in global display points.
    fn cursor(&mut self) -> (f64, f64);
    /// Whether macOS currently lets this process post events.
    fn can_post(&mut self) -> bool {
        true
    }
    /// Whether a password field has enabled Secure Event Input, which makes
    /// macOS drop synthetic keystrokes.
    fn secure_input(&mut self) -> bool {
        false
    }
    /// Whether Caps Lock is on, or `None` where that can't be known.
    fn caps_lock(&mut self) -> Option<bool> {
        None
    }
}

/// Discards events. Used where no window server is available.
#[derive(Debug, Default)]
pub struct NullSink;

impl EventSink for NullSink {
    fn post(&mut self, _event: Synth) {}
    fn cursor(&mut self) -> (f64, f64) {
        (0.0, 0.0)
    }
}

/// Logs events instead of posting them, for trying the client without
/// moving the real pointer.
#[derive(Default)]
pub struct LogSink {
    cursor: (f64, f64),
}

impl EventSink for LogSink {
    fn post(&mut self, event: Synth) {
        match event {
            Synth::Pause(_) => {}
            Synth::Move { .. } => tracing::trace!(target: "cmdpalm::synth", "{event:?}"),
            // Typing stays out of the default log, even in a dry run.
            Synth::Text { text } => {
                tracing::info!(target: "cmdpalm::synth", "Text({} characters)", text.chars().count())
            }
            // Key codes would spell out what was typed.
            Synth::Key { .. } => tracing::debug!(target: "cmdpalm::synth", "Key"),
            _ => tracing::info!(target: "cmdpalm::synth", "{event:?}"),
        }
    }
    fn cursor(&mut self) -> (f64, f64) {
        self.cursor
    }
}

/// Records events for tests that run the engine on its own thread.
#[cfg(test)]
#[derive(Clone, Default)]
pub(crate) struct SharedRecorder(pub std::sync::Arc<std::sync::Mutex<Vec<Synth>>>);

#[cfg(test)]
impl SharedRecorder {
    pub fn take(&self) -> Vec<Synth> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

#[cfg(test)]
impl EventSink for SharedRecorder {
    fn post(&mut self, event: Synth) {
        if !matches!(event, Synth::Pause(_)) {
            self.0.lock().unwrap().push(event);
        }
    }
    fn cursor(&mut self) -> (f64, f64) {
        (100.0, 100.0)
    }
}

/// System timing values the engine mirrors so synthetic input feels native.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tuning {
    pub key_repeat_delay: Duration,
    pub key_repeat_interval: Duration,
    pub double_click_interval: Duration,
    /// Exponential decay rate of scroll momentum, per second.
    pub momentum_friction: f64,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            key_repeat_delay: Duration::from_millis(500),
            key_repeat_interval: Duration::from_millis(83),
            double_click_interval: Duration::from_millis(500),
            momentum_friction: 2.6,
        }
    }
}

/// Character → (key code, wire modifiers) for the active Mac input source.
#[derive(Debug, Clone, Default)]
pub struct LayoutMap {
    pub chars: HashMap<char, (KeyCode, u16)>,
}

impl LayoutMap {
    pub fn from_layout(layout: &crate::protocol::KeyboardLayout) -> Self {
        use crate::keycodes::mods;
        let mut chars = HashMap::new();
        // Insert in reverse preference so the simplest chord wins.
        for cap in layout.keys.iter() {
            for (level, text, mask) in [
                (3, &cap.option_shift, mods::OPTION | mods::SHIFT),
                (2, &cap.option, mods::OPTION),
                (1, &cap.shift, mods::SHIFT),
                (0, &cap.base, 0),
            ] {
                if cap.dead & (1 << level) != 0 {
                    continue;
                }
                let mut it = text.chars();
                if let (Some(ch), None) = (it.next(), it.next())
                    && !ch.is_control()
                {
                    let entry = chars.entry(ch).or_insert((cap.code, mask));
                    if mask.count_ones() < entry.1.count_ones() {
                        *entry = (cap.code, mask);
                    }
                }
            }
        }
        Self { chars }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeMode {
    Unicode,
    Keystrokes,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    Key {
        code: KeyCode,
        down: bool,
        mods: u16,
        repeat: bool,
    },
    Tap {
        code: KeyCode,
        mods: u16,
    },
    /// A combo defined by character (e.g. ⌘Q). Resolved through the active
    /// layout so shortcuts follow the key labelled with that letter.
    CharTap {
        ch: char,
        fallback: KeyCode,
        mods: u16,
    },
    Button {
        button: MouseButton,
        op: PressOp,
        mods: u16,
    },
    Click {
        button: MouseButton,
        clicks: u8,
        mods: u16,
    },
    Move {
        dx: f64,
        dy: f64,
    },
    Scroll {
        phase: u8,
        dx: f64,
        dy: f64,
    },
    Fling {
        vx: f64,
        vy: f64,
    },
    Touch,
    Gesture {
        kind: GestureKind,
        phase: u8,
        value: f64,
    },
    Media {
        key: MediaKey,
        op: PressOp,
    },
    Text {
        text: String,
        mode: TypeMode,
    },
    Edit {
        delete: u32,
        insert: String,
    },
    ToggleCapsLock,
    ReleaseAll,
}

#[derive(Debug)]
struct ShellState {
    running: usize,
    stops: u64,
    closed: bool,
    enabled: bool,
}

impl Default for ShellState {
    fn default() -> Self {
        Self { running: 0, stops: 0, closed: false, enabled: true }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShellDeny {
    Busy,
    Closed,
    Disabled,
}

/// Stops long-running work (typing, deck sequences) without waiting for the
/// engine queue, which may be blocked behind that very work.
#[derive(Debug, Default)]
pub struct Interrupts {
    paused: AtomicBool,
    ended: Mutex<HashSet<SessionId>>,
    /// Synchronizes shell command admission, stop generations and host shutdown.
    shells: (Mutex<ShellState>, std::sync::Condvar),
}

impl Interrupts {
    pub fn set_paused(&self, paused: bool) {
        if paused && !self.paused.swap(true, Ordering::SeqCst) {
            self.stop_shell_commands();
        } else if !paused {
            self.paused.store(false, Ordering::SeqCst);
        }
    }

    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    /// Mark a session as gone. The engine forgets it after `EndSession`.
    pub fn end(&self, session: SessionId) {
        self.ended.lock().unwrap_or_else(|p| p.into_inner()).insert(session);
    }

    pub(crate) fn forget(&self, session: SessionId) {
        self.ended.lock().unwrap_or_else(|p| p.into_inner()).remove(&session);
    }

    pub fn should_stop(&self, session: SessionId) -> bool {
        self.paused() || self.ended.lock().unwrap_or_else(|p| p.into_inner()).contains(&session)
    }

    /// Re-open shell command admission when the host starts.
    pub fn allow_shell_commands(&self) {
        self.shells.0.lock().unwrap_or_else(|p| p.into_inner()).closed = false;
    }

    pub fn set_shell_enabled(&self, enabled: bool) {
        let mut state = self.shells.0.lock().unwrap_or_else(|p| p.into_inner());
        if state.enabled && !enabled {
            state.stops += 1;
        }
        state.enabled = enabled;
    }

    /// Stop the shell commands running now; ones started later carry on.
    pub fn stop_shell_commands(&self) {
        let mut state = self.shells.0.lock().unwrap_or_else(|p| p.into_inner());
        state.stops += 1;
    }

    /// Refuse any further shell launches, signal running ones, and wait up to
    /// `timeout` for their process groups to exit, so stopping or quitting
    /// CmdPalm cannot leave backgrounded children running with inherited
    /// permissions.
    pub fn stop_and_wait_shell_commands(&self, timeout: Duration) {
        let deadline = std::time::Instant::now() + timeout;
        let (lock, cvar) = &self.shells;
        let mut state = lock.lock().unwrap_or_else(|p| p.into_inner());
        state.closed = true;
        state.stops += 1;
        while state.running > 0 {
            let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) else {
                break;
            };
            let (next, result) = cvar.wait_timeout(state, remaining).unwrap_or_else(|p| p.into_inner());
            state = next;
            if result.timed_out() {
                break;
            }
        }
    }

    pub fn shell_stopped_since(&self, stops: u64) -> bool {
        let state = self.shells.0.lock().unwrap_or_else(|p| p.into_inner());
        state.closed || state.stops != stops
    }

    /// Admit a shell command and return the generation it belongs to under the
    /// same lock, so a concurrent stop or shutdown cannot be missed.
    pub(crate) fn try_enter_shell(&self, max: usize) -> Result<u64, ShellDeny> {
        let mut state = self.shells.0.lock().unwrap_or_else(|p| p.into_inner());
        if state.closed {
            return Err(ShellDeny::Closed);
        }
        if !state.enabled {
            return Err(ShellDeny::Disabled);
        }
        if state.running >= max {
            return Err(ShellDeny::Busy);
        }
        state.running += 1;
        Ok(state.stops)
    }

    pub(crate) fn leave_shell(&self) {
        let (lock, cvar) = &self.shells;
        let mut state = lock.lock().unwrap_or_else(|p| p.into_inner());
        state.running = state.running.saturating_sub(1);
        if state.running == 0 {
            cvar.notify_all();
        }
    }
}

pub enum Command {
    Input {
        session: SessionId,
        input: Input,
    },
    Display {
        session: SessionId,
        point: DisplayPoint,
        op: DisplayOp,
        retired: Arc<AtomicBool>,
        deadline: Instant,
    },
    EndDisplay(SessionId),
    Alive(SessionId),
    EndSession(SessionId),
    SetPaused(bool),
    Tuning(Tuning),
    Layout(LayoutMap),
    /// Snapshot the system state before the first welcome is built.
    CapsLock(std::sync::mpsc::Sender<Option<bool>>),
    /// Reply once all previously queued commands are processed.
    Flush(std::sync::mpsc::Sender<()>),
    Shutdown,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keycodes::mods;
    use crate::protocol::{KeyCap, KeyboardLayout};

    fn cap(code: u16, levels: [&str; 4], dead: u8) -> KeyCap {
        KeyCap {
            code,
            base: levels[0].into(),
            shift: levels[1].into(),
            option: levels[2].into(),
            option_shift: levels[3].into(),
            dead,
        }
    }

    fn layout(keys: Vec<KeyCap>) -> KeyboardLayout {
        KeyboardLayout { id: "test".into(), name: "Test".into(), iso: false, keys }
    }

    #[test]
    fn prefers_the_chord_with_fewest_modifiers() {
        let map = LayoutMap::from_layout(&layout(vec![
            cap(0, ["a", "A", "å", "Å"], 0),
            cap(18, ["1", "!", "¡", "⁄"], 0),
            cap(42, ["\\", "|", "«", "»"], 0),
            cap(50, ["`", "~", "`", "`"], 0),
        ]));
        assert_eq!(map.chars[&'a'], (0, 0));
        assert_eq!(map.chars[&'A'], (0, mods::SHIFT));
        assert_eq!(map.chars[&'å'], (0, mods::OPTION));
        assert_eq!(map.chars[&'Å'], (0, mods::OPTION | mods::SHIFT));
        assert_eq!(map.chars[&'!'], (18, mods::SHIFT));
        assert_eq!(map.chars[&'`'], (50, 0));
    }

    #[test]
    fn skips_dead_key_levels() {
        // Option-E on US layouts starts an acute accent sequence; typing it
        // as a keystroke would swallow the next character.
        let map = LayoutMap::from_layout(&layout(vec![
            cap(14, ["e", "E", "´", "´"], 0b0100),
            cap(32, ["u", "U", "¨", "¨"], 0b0100),
            cap(39, ["'", "\"", "æ", "Æ"], 0),
        ]));
        assert_eq!(map.chars[&'´'], (14, mods::OPTION | mods::SHIFT));
        assert_eq!(map.chars[&'¨'], (32, mods::OPTION | mods::SHIFT));
        assert_eq!(map.chars[&'e'], (14, 0));

        let all_dead = LayoutMap::from_layout(&layout(vec![cap(14, ["e", "E", "´", "´"], 0b1100)]));
        assert!(!all_dead.chars.contains_key(&'´'));
    }

    #[test]
    fn ignores_multi_character_and_control_output() {
        let map =
            LayoutMap::from_layout(&layout(vec![cap(36, ["\r", "\r", "", ""], 0), cap(0, ["ab", "A", "", ""], 0)]));
        assert!(!map.chars.contains_key(&'\r'));
        assert!(!map.chars.contains_key(&'a'));
        assert_eq!(map.chars[&'A'], (0, mods::SHIFT));
    }
}
