//! Types shared with Swift through UniFFI.

use unicode_segmentation::UnicodeSegmentation;

use crate::protocol::{AppEntry, AppOp, DisplayInfo, VoiceState};

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct HostConfig {
    /// Preferred TCP port. If it is taken the next free port is used.
    pub port: u16,
    /// Where pairing data, the deck and certificates are stored.
    pub data_dir: String,
    /// Directory containing the built web client.
    pub web_root: String,
    /// Bonjour host name, e.g. `Studio.local`.
    pub host_name: String,
    /// The Mac's display name shown on the phone.
    pub computer_name: String,
    pub app_version: String,
    /// Address used in the pairing link.
    pub link_host: LinkHost,
    /// Believe `X-Forwarded-*` headers on connections from this Mac, for a
    /// reverse proxy in front of CmdPalm. Off by default.
    pub allow_local_proxy: bool,
    pub allow_pin: bool,
    pub allow_approval: bool,
    /// Lets deck buttons run shell commands. Off by default.
    pub allow_shell: bool,
    /// Whether the Mac can transcribe speech streamed from the phone.
    pub voice_available: bool,
    /// Screen mirroring is an explicit opt-in on the Mac.
    pub display_enabled: bool,
}

impl HostConfig {
    pub(crate) fn home_screen_name(&self) -> Option<String> {
        const HEAD_LIMIT: usize = 3;
        const TAIL_LIMIT: usize = 8;

        let name: String = self.computer_name.chars().filter(|c| !c.is_control()).collect();
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        if name.graphemes(true).count() <= HEAD_LIMIT + 1 + TAIL_LIMIT {
            return Some(name.into());
        }

        // Keep part of the preceding word when names share an ending such as "Pro".
        let head: String = name.graphemes(true).take(HEAD_LIMIT).collect();
        let start = name.grapheme_indices(true).rev().nth(TAIL_LIMIT - 1).map_or(0, |(index, _)| index);
        Some(format!("{}…{}", head.trim_end(), name[start..].trim_start()))
    }
}

/// Which address the pairing link and QR code use.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum LinkHost {
    /// The Bonjour name, which survives IP changes.
    HostName,
    /// The current LAN IP address, for networks without mDNS.
    IpAddress,
    /// An address chosen by the person: another of the Mac's addresses (a
    /// VPN's, say), a name from their own DNS, or a URL such as
    /// `https://mac.example.com` for a reverse proxy. Its host name is also
    /// accepted by the server.
    Custom { address: String },
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PairingInfo {
    /// Link encoded in the QR code. Contains the one-time pairing code in the
    /// URL fragment so it never reaches server logs or proxies.
    pub link: String,
    /// Address to type by hand, without the pairing code.
    pub address: String,
    pub secure_address: String,
    pub pin: String,
    pub expires_in_secs: u32,
    pub port: u16,
    pub addresses: Vec<String>,
    /// The subset of `addresses` on VPN interfaces.
    pub vpn_addresses: Vec<String>,
    pub ca_fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ConnectedDevice {
    pub session: u64,
    pub device_id: String,
    pub name: String,
    pub model: String,
    pub address: String,
    pub connected_at: i64,
    pub secure: bool,
    pub remembered: bool,
    pub display_allowed: bool,
}

#[derive(Debug, Default, uniffi::Record)]
pub struct WindowDisplayList {
    pub displays: Vec<DisplayInfo>,
    pub current_display_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ApprovalRequest {
    pub id: u64,
    pub device_name: String,
    pub model: String,
    pub address: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct DeckSummary {
    pub pages: u32,
    pub buttons: u32,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct DisplayApprovalRequest {
    pub id: u64,
    pub session: u64,
    pub device_name: String,
    pub model: String,
    pub address: String,
    pub remembered: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum HostEvent {
    Started {
        port: u16,
        preferred_port_taken: bool,
    },
    Stopped,
    Failed {
        message: String,
    },
    SessionsChanged,
    DevicesChanged,
    DeckChanged,
    PairingChanged,
    ApprovalRequested {
        request: ApprovalRequest,
    },
    /// The request was answered elsewhere or the device gave up.
    ApprovalEnded {
        id: u64,
    },
    DisplayApprovalRequested {
        request: DisplayApprovalRequest,
    },
    DisplayApprovalEnded {
        id: u64,
    },
    Paired {
        name: String,
    },
    /// Something the person at the Mac should know (e.g. missing permission).
    Notice {
        message: String,
    },
    /// Something about the data kept for devices can't be read, saved or
    /// deleted. CmdPalm keeps trying. None once it all worked.
    DeviceDataIssueChanged {
        issue: Option<DeviceDataIssue>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DeviceDataIssue {
    /// Access taken from a device is blocked now, but would come back when
    /// CmdPalm reopens.
    NotSaved,
    /// Settings of paired devices are there but can't be opened, so newer ones
    /// aren't saved either.
    SettingsUnread,
    /// Removed devices have no access, but some of their files are still here.
    FilesLeft,
}

/// Actions that need AppKit or other system services.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum NativeCommand {
    MissionControl,
    Launchpad,
    LockScreen,
    SleepDisplay,
    Sleep,
    FindPointer,
}

/// Implemented in Swift. Called from background threads; implementations
/// must be thread-safe and must not call back into [`crate::host::CoreHost`]
/// synchronously from the main thread while waiting on these calls.
#[uniffi::export(with_foreign)]
pub trait HostDelegate: Send + Sync {
    fn on_event(&self, event: HostEvent);
    fn list_apps(&self) -> Vec<AppEntry>;
    /// PNG data for an app icon at `size` pixels.
    fn app_icon(&self, id: String, size: u32) -> Option<Vec<u8>>;
    fn app_action(&self, id: String, op: AppOp) -> bool;
    fn supports_window_moves(&self) -> bool;
    fn window_displays(&self, app_id: Option<String>) -> WindowDisplayList;
    /// Returns a message if the window could not be moved.
    fn move_window(&self, session: u64, app_id: String, display_id: String) -> Option<String>;
    fn open_url(&self, url: String) -> bool;
    fn native(&self, command: NativeCommand) -> bool;
    fn run_shortcut(&self, name: String) -> bool;
    fn set_volume(&self, value: Option<f32>, muted: Option<bool>);
    fn clipboard_text(&self) -> Option<String>;
    fn set_clipboard_text(&self, text: String);
    /// Save the clipboard and replace it with `text` for a paste.
    fn begin_paste(&self, text: String) -> bool;
    /// Restore the clipboard saved by [`HostDelegate::begin_paste`].
    fn end_paste(&self);
    /// May report updates synchronously through `CoreHost::voice_update`.
    /// Start, audio and stop are serialized per session. Do not synchronously
    /// re-enter pause/stop/config revocation while a voice operation is running.
    fn voice_start(&self, session: u64, locale: Option<String>, request_id: Option<u32>) -> bool;
    /// 16 kHz mono signed 16-bit little-endian PCM.
    fn voice_audio(&self, session: u64, pcm: Vec<u8>);
    fn voice_stop(&self, session: u64, cancel: bool);
    /// Screen capture work is queued by the host, never performed inline.
    fn display_command(&self, session: u64, command: DisplayCommand);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Enum)]
pub enum DisplayProfile {
    #[default]
    ConstrainedBaseline,
    Main,
    ConstrainedHigh,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum DisplayCommand {
    List {
        request_id: u32,
    },
    Start {
        generation: u64,
        display_id: String,
        max_dimension: u32,
        fps: u32,
        bitrate: u32,
        original: bool,
        patches: bool,
        profile: DisplayProfile,
    },
    Configure {
        generation: u64,
        fps: u32,
        bitrate: u32,
    },
    KeyFrame {
        generation: u64,
    },
    Stop {
        generation: u64,
    },
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct VoiceUpdate {
    pub request_id: Option<u32>,
    pub state: VoiceState,
    pub text: Option<String>,
    pub is_final: bool,
    pub message: Option<String>,
}

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum HostError {
    #[error("{message}")]
    Failed { message: String },
}

impl HostError {
    pub fn new(message: impl Into<String>) -> Self {
        HostError::Failed { message: message.into() }
    }
}
