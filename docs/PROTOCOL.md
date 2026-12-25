# Wire protocol

The phone app and the Mac use a control WebSocket. Screen video uses a
separate local WebRTC connection. This page describes
protocol version **1**. The definitions live in
[`core/src/protocol.rs`](../core/src/protocol.rs) and are mirrored in
[`web/src/lib/protocol.ts`](../web/src/lib/protocol.ts).

## Transport

The Mac listens on one TCP port (8790 by default, or the next free port if
that one is taken). The same port serves plain HTTP and TLS; the server looks
at the first byte of each connection to tell them apart.

| Path | Purpose |
| --- | --- |
| `/` and other paths | The phone app (static files). |
| `/ws` | The WebSocket. The `Origin` header, when present, must match `Host` (see below for proxies). |
| `/api/info` | `{"name", "homeScreenName", "version", "protocol", "secure"}`. `homeScreenName` is the short install label or null. No authentication. |
| `/api/icon?id=<bundle id>&size=<px>&k=<session key>` | App icon as PNG, 64 to 512 px. Needs the `sessionKey` from `welcome`. |
| `/cmdpalm.crt` | The Mac's certificate authority (DER), for installing on the phone. |

Only `GET` and `HEAD` without a body are accepted, and `/ws` needs `GET`. The `Host` header must be present and be
an IP address, `localhost`, a single-label name, a name under `.local`,
`.home.arpa` or `.internal`, or the host of the custom pairing address set on
the Mac. Anything else gets `421`,
so a website can't reach the server through DNS rebinding. Messages are
limited to 1 MiB.

When **Accept connections through a proxy on this Mac** is on, a reverse
proxy on the Mac itself may connect over loopback. For loopback connections
with `X-Forwarded-For`, the server
takes the client address from the last entry of the last `X-Forwarded-For`
header (with or without a port), treats the connection as encrypted when the
last `X-Forwarded-Proto` header is `https`, and checks the last
`X-Forwarded-Host` header (or `Host`) in place of `Host`, including for the
WebSocket `Origin` check. The forwarded headers are ignored otherwise, and
always on connections from other machines. The app must be served from `/`.

An Origin must use the effective connection's `http` or `https` scheme and
the same host and port. An omitted default port is equivalent to `:80` for
HTTP or `:443` for HTTPS, including behind an allowed proxy. Request lines
must use an origin-form target and HTTP/1.0 or HTTP/1.1; header names cannot
contain whitespace. Bytes after an upgrade request's headers are retained
as WebSocket input.

Text frames carry JSON objects with a `t` field naming the message type.
Field names are camelCase. Pointer data uses binary frames.

## Session

```text
phone                          Mac
  │ hello ───────────────────▶ │
  │                            │  checks token / code / PIN,
  │ ◀─────────────── pending   │  or asks the person at the Mac
  │ ◀── welcome  (or denied)   │
  │ ping ──▶  ◀── pong         │  every 2 s
  │ input, actions ──▶         │
  │ ◀── state updates          │
  │ ◀── bye                    │  disconnected, removed, shutting down
```

The first message must be `hello`, within 10 seconds:

```json
{
  "t": "hello",
  "v": 1,
  "device": { "id": "uuid", "name": "Living room iPhone", "model": "iPhone" },
  "auth": { "method": "token", "token": "…" },
  "remember": true
}
```

`device.id` is a stable random ID of up to 128 printable ASCII characters
without spaces; the phone app uses a UUID. Other IDs are `denied` as
`incompatible`.

`auth.method` is one of:

| Method | Fields | Meaning |
| --- | --- | --- |
| `token` | `token` | Reconnect with the token issued at pairing. |
| `pair` | `code` | The single-use code from the QR link (`/#pair=<code>`). |
| `pin` | `pin` | The six-digit PIN shown on the Mac. It works only while the Mac shows it, and for three minutes after. |
| `approve` | | Ask the person at the Mac to accept. The Mac replies `pending` and waits up to two minutes. |

On success the Mac sends `welcome`:

| Field | Meaning |
| --- | --- |
| `v` | Protocol version. |
| `host` | `{name, homeScreenName?, version, os}`. `homeScreenName` is the short install label. |
| `sessionKey` | Short-lived key for `/api/icon`. |
| `token` | Present after a new pairing with `remember: true`. Store it and use it for `token` auth. |
| `features` | `{voice, shell, secure, permission}`: voice typing available, shell commands allowed, connection is TLS, Mac has Accessibility permission. Additional capabilities are listed below. |
| `deck` | The current deck (see below). |
| `deckRevision` | The revision of the current deck during this host run. Missing on older hosts. Send it with `deckSave` to avoid overwriting newer changes. |
| `layout` | The Mac's keyboard layout, if known. |
| `volume` | `{value: 0–1, muted}`, if the output device has a volume control. |
| `capsLock` | Whether Caps Lock is on. Missing from Macs that don't report it. |
| `paused` | Input is paused on the Mac. |
| `settings` | `{settings, updatedAt}`: the settings this device saved with `settingsSave`, if the Mac has any (see [Phone settings](#phone-settings)). |

Newer hosts also advertise these flags in `features`. Missing flags mean
unsupported. None of them grants the device access to the screen.

| Flag | Meaning |
| --- | --- |
| `display` | Screen mirroring is enabled globally. |
| `displayRequests` | Devices may request native approval to view a display. |
| `displayOriginal` | Lossless HD text is supported. |
| `displayTap` | A viewer can send clicks on the live picture. Requires Accessibility. |
| `displayTouch` | A viewer can also right-click, scroll and drag on the live picture. |
| `displayTransform` | A viewer can send a pinch, rotation or Smart Zoom at a point on the live picture. |
| `windowMoves` | Apps can list destinations and move windows. Moving requires Accessibility, not screen mirroring. |
| `activeApp` | Deck can subscribe to the front app's bundle ID. |
| `findPointer` | The `findPointer` system action briefly highlights the existing pointer on the Mac. No movement, click, screen access or pointer coordinates are involved in the request or reply. |

If the connection is refused, the Mac sends `denied` and closes the connection:

| `reason` | Meaning |
| --- | --- |
| `unknown` | The token is unknown or was revoked. Pair again. |
| `wrongPin` | The PIN is wrong, or it changed since the phone saw it. |
| `pinClosed` | The PIN isn't shown on the Mac right now. Open the CmdPalm menu on the Mac and try again. Not counted as a wrong attempt. |
| `expiredCode` | The QR code is wrong, expired or already used. |
| `rejected` | The person at the Mac declined or didn't answer in time, or this pairing method is turned off. |
| `blocked` | Too many wrong PINs, or too many approval requests declined, unanswered or abandoned. `retryAfter` gives seconds to wait. |
| `busy` | Too many approval requests are waiting, or the Mac cannot safely load its saved device list. Keep a saved token and offer retry. `retryAfter`, when present, gives seconds to wait. |
| `incompatible` | Unsupported protocol version or invalid device info. |

The phone sends `ping` (`{"t":"ping","id":n}`) every two seconds and the Mac
answers `pong` with the same `id`. A connection silent for 8 seconds is
treated as gone, and everything that device was holding (keys, buttons) is
released. Before that, a held key stops repeating after 3 seconds without any
message, and held keys and buttons are released after 6.

## Phone → Mac

### Input

Key codes are macOS virtual key codes (ANSI positions, `kVK_*`). Modifiers are
a bitmask:

| Bit | Modifier |
| --- | --- |
| 1 | Command |
| 2 | Shift |
| 4 | Option |
| 8 | Control |
| 16 | Fn |
| 256 | Right Command |
| 512 | Right Shift |
| 1024 | Right Option |
| 2048 | Right Control |

A plain modifier bit is satisfied by either side's key when one is already
held, and otherwise presses the left key. A right-side bit presses that exact
key, for apps that tell the two apart, such as a hyper key on right ⌘. Deck
actions use the plain bits only. The Mac ignores a message with any other bit.

| Message | Fields | Meaning |
| --- | --- | --- |
| `key` | `code`, `down`, `mods`, `repeat` (default true) | Press or release a key. `mods` are held only around this key. The Mac repeats held keys at its own repeat rate unless `repeat` is false. |
| `tap` | `code`, `mods` | Press and release as one combo. Use this for shortcuts so a lost packet can't leave a modifier stuck. |
| `button` | `button`, `op`, `mods` | Mouse button `left`, `right`, `middle`, `back` or `forward`; `op` is `down`, `up` or `click`. |
| `media` | `key`, `op` | `volumeUp`, `volumeDown`, `mute`, `brightnessUp`, `brightnessDown`, `playPause`, `next`, `previous`, `fastForward`, `rewind`, `illuminationUp`, `illuminationDown`, `illuminationToggle`. |
| `text` | `text`, `mode` | Type text, up to 64 KiB; longer text gets a `notice` with code `tooLong`. `mode` is `unicode` (default), `keystrokes` (real key presses through the Mac's layout) or `paste`. |
| `edit` | `delete`, `insert` | Delete characters before the caret (at most 4 096), then type `insert` (up to 64 KiB; longer gets a `notice` with code `tooLong`). Used for live typing and autocorrect. |
| `release` | | Release everything this device holds. |

### Binary frames

Little-endian. The first byte is the type.

| Byte | Layout | Meaning |
| --- | --- | --- |
| `0x01` | `dx: f32, dy: f32` | Move the pointer by this many points. |
| `0x02` | `phase: u8, dx: f32, dy: f32` | Scroll by pixels. Phases: 0 none (a plain wheel step), 1 began, 2 changed, 4 ended, 8 cancelled. A new `began` ends a gesture still in progress. |
| `0x03` | `vx: f32, vy: f32` | Fingers lifted while scrolling at this velocity (px/s). The Mac continues with momentum. |
| `0x04` | | A finger touched the surface; stops momentum. |
| `0x05` | `kind: u8, phase: u8, value: f32` | A trackpad gesture for apps to handle. Kinds: 1 zoom (`value` is the change in magnification, as a fraction), 2 rotate (degrees, counterclockwise), 3 smart zoom (phase and value unused). Phases as for scrolling; zoom and rotation can run at once, and the Mac ends one that stops getting updates for a second. |
| `0x10` | `pcm: i16…` | Microphone audio for voice typing: 16 kHz, mono. |

The phone combines relative motion while the socket is backed up. It drops
unsent batches after 100 ms, on pause, on release-all or on disconnect.
Fresh deltas precede clicks and button lifts. End and cancel messages do not
wait for the backlog to drain.

### Actions

`{"t":"action","action":{…},"id":n}` runs an action. If `id` is given, the Mac
answers with `actionResult` (`{id, ok, message?}`). A failed action without an
`id` still gets an `actionResult`, with no `id`, and so does an action the Mac
can't read. Actions are the same objects deck buttons store, tagged by `kind`:

| `kind` | Fields |
| --- | --- |
| `keys` | `code`, `mods`, `char` (optional letter, so the shortcut follows the key with that label on non-QWERTY layouts) |
| `text` | `text`, `enter` |
| `media` | `key` |
| `app` | `id` (bundle identifier), `op`: `open`, `toggle`, `hide`, `quit` |
| `url` | `url`, with surrounding spaces ignored. `javascript:` and `data:` are refused. `file:` and links that open a terminal, file server or screen-sharing session (`ssh:`, `telnet:`, `x-man-page:`, `smb:`, `cifs:`, `afp:`, `nfs:`, `ftp:`, `sftp:`, `ftps:`, `dav:`, `davs:`, `webdav:`, `webdavs:`, `vnc:`) only work while shell commands are allowed |
| `system` | `name`, e.g. `missionControl`, `launchpad`, `lockScreen`, `screenshotArea`; see `SystemAction` |
| `shortcut` | `name` of a macOS Shortcuts automation; waits for a successful exit before the next sequence step, with a 60-second timeout |
| `shell` | `command`; refused unless allowed on the Mac. Pausing input, turning shell commands off, stopping the server or quitting stops running commands and their background process groups. |
| `mouse` | `button`, `clicks` |
| `delay` | `ms`, up to 10 000 |
| `sequence` | `steps`: up to 64 actions, nested at most 3 deep |

### Other requests

| Message | Fields | Reply |
| --- | --- | --- |
| `apps` | | `apps` |
| `followActiveApp` | `enabled` | With `features.activeApp`, subscribe the session to `activeApp` messages. Enabling sends the current bundle ID as `appId` (or null), then changes while subscribed. |
| `appAction` | `id`, `op` | `appsChanged` once the app responds |
| `windowDisplays` | `id`, optional `appId` | `windowDisplays` with the request ID, available extended displays, optional `currentDisplayId` for the app’s front window, and an optional error message. |
| `moveWindow` | `id`, `appId`, `displayId` | With `features.windowMoves`, returns `actionResult` with the same ID. Uses Accessibility to move the app’s front standard window. |
| `deckSave` | `deck`, optional `id` and `revision` | `deck` to every device after persistence succeeds. With `id`, also returns `deckSaved` with that ID, success and revision. A stale `revision` is rejected. Without `id`, failures use a `notice` with code `deck`. |
| `volume` | `value?`, `muted?` | `volume` |
| `clipboardSet` | `text`, up to 64 KiB | a `notice` with code `tooLong` if it is longer |
| `clipboardGet` | | `clipboard`, cut to 64 KiB (UTF-8) |
| `voiceStart` | `locale?`, optional `id` unique to this dictation | `voice` updates with the same `id` |
| `voiceStop` | `cancel`, optional `id` | final `voice` update when not cancelled; a stale ID cannot stop a newer dictation |
| `settingsSave` | `settings`, `updatedAt` | none; a `notice` with code `settings` on failure |
| `settingsList` | | `settingsList` |
| `settingsCopy` | `from` (device ID), optional `id` (request ID) | `settings` with the same `id` if supplied, or a `notice` with code `settings` |

## Mac → phone

| Message | Fields | Sent when |
| --- | --- | --- |
| `apps` | `apps: [{id, name, running, active, hidden}]` | Answer to `apps`. |
| `appsChanged` | | Apps launched, quit, hid or changed focus. Request `apps` again if the list is visible. |
| `activeApp` | `appId: string or null` | Current front app's bundle ID on subscription, then each change until unsubscribed. |
| `windowDisplays` | `id`, `displays`, `currentDisplayId?`, `message?` | Answer to `windowDisplays`. The current display may be unknown. A refresh uses a new ID; ignore answers to older requests. |
| `deck` | `deck`, `revision` | The deck changed. Revisions are present on updated hosts. |
| `deckSaved` | `id`, `ok`, `revision`, `message?` | Answer to a `deckSave` with a valid ID, after persistence succeeds or the save is refused, including an unreadable deck body. Keep the edit’s draft until this reply. |
| `layout` | `layout` | The Mac's input source changed. |
| `volume` | `value`, `muted` | Output volume changed. |
| `volumeUnavailable` | | The output device has no volume control (HDMI, for example). |
| `paused` | `paused` | Input was paused or resumed on the Mac. While paused, the Mac ignores input and refuses actions, text, clipboard and voice: `action` gets a failed `actionResult`, `voiceStart` gets `voice` with `unavailable`, and the others get a `notice` with code `paused`. Live typing (`edit`) is ignored like other input. Saving the deck and phone settings still works. |
| `capsLock` | `on` | Caps Lock turned on or off, from the Mac's own keyboard or a phone. Text typed as key presses turns it off for its letters and back on afterwards, without this message. |
| `features` | `features` | Permissions or settings changed. |
| `notice` | `level`, `code`, `message` | Something the person should know, e.g. `secureInput` when a password field blocks typing. |
| `clipboard` | `text` | Answer to `clipboardGet`. |
| `voice` | `id?`, `state`, `text?`, `final`, `message?` | Voice typing: `listening`, `stopped`, `unavailable` or `error`. The ID identifies the dictation that produced this reply, including late final text. |
| `actionResult` | `id?`, `ok`, `message?` | Answer to an `action` with an `id`, a `moveWindow`, or a failed action without an ID. |
| `settingsList` | `devices: [{id, name, model, updatedAt}]` | Answer to `settingsList`: other paired devices with saved settings, newest first. |
| `settings` | `settings`, `updatedAt`, optional `id` | Answer to `settingsCopy`: that device's saved settings, with the request ID echoed if supplied. |
| `settingsRestored` | `settings`, `updatedAt` | This device's own settings, when the Mac has newer ones than the device knows of (see [Phone settings](#phone-settings)). |
| `bye` | `reason`, `reconnect?` | Stop using this connection immediately, without waiting for the socket to close. `reconnect: true` means the Mac stopped or restarted its server and the phone may reconnect with its token on its own; otherwise (disconnected or removed on the Mac, protocol errors) it waits for the person to reconnect. |

### Save and dictation lifetimes

The optional Deck revisions, save IDs and voice IDs extend protocol 1 without
changing older requests. Updated clients wait for `deckSaved`; for an older
host without revisions, they accept an echo of the requested deck instead.
Only revision-aware saves detect conflicts. Undo history belongs to this
connection and is discarded after a remote edit or reconnect.

Pausing control or disabling voice cancels active recognition and invalidates
queued starts and late recognition results. Audio from the cancelled stream
is refused even after control resumes; the phone must send a new `voiceStart`.
Clients must release microphone tracks when paused, disconnected or voice is
disabled. Tagged replies from earlier dictations cannot end the active one.

On a normal dictation stop, send any buffered PCM before `voiceStop` so the
last partial audio packet reaches recognition. On cancellation, discard that
audio and release the microphone immediately instead.

### Keyboard layout

```json
{
  "id": "com.apple.keylayout.ABC",
  "name": "ABC",
  "iso": false,
  "keys": [{ "code": 0, "base": "a", "shift": "A", "option": "å", "optionShift": "Å" }]
}
```

`dead` is a bitmask of levels that start a dead-key sequence (bit 0 base,
1 shift, 2 option, 3 option-shift). Their labels are for display only, and the
Mac never uses them to type a character.

## Deck

```json
{
  "version": 1,
  "pages": [
    {
      "id": "main",
      "name": "Main",
      "columns": 4,
      "tiles": [
        {
          "id": "t1",
          "label": "Screenshot",
          "icon": { "kind": "symbol", "name": "camera" },
          "color": "#3b82f6",
          "action": { "kind": "system", "name": "screenshotArea" }
        }
      ]
    }
  ]
}
```

Limits: 1 to 24 pages, 1 to 8 columns and up to 64 tiles per page,
80-character labels, nonempty IDs of up to 128 bytes, and 4 096 bytes (UTF-8) of text,
URL or shell command per action. App IDs and shortcut names are limited to
512 bytes, a `keys` action's `char` to 16 bytes, an emoji icon to 64 bytes
and a symbol name to 128. `color` is `#rgb`, `#rgba`, `#rrggbb` or
`#rrggbbaa`. The Mac rejects a deck that breaks these limits, and the sender
gets a `notice` explaining why.

The whole deck, as compact JSON, may be up to 1 044 480 bytes (UTF-8), 4 KiB
under the 1 MiB message limit so a `deckSave` always fits. The Mac refuses a
larger save or import, but still loads a larger deck saved earlier so it can
be exported or trimmed.

Page IDs must be unique, and button IDs must be unique within their page.
A page can include an `appId` (Mac bundle ID) for Follow active app. The
phone follows the first page with that link, preferring an exact match for
Keynote over a link to the other Keynote version. It subscribes only while
Deck is visible, unpinned and control is not paused.

## Screen mirroring

Screen mirroring is additive to protocol version 1. Only send its requests to a
host that advertises `features.display` (false means it is supported but off).
It works on HTTP and HTTPS; the browser only receives video and never needs
`getUserMedia`, `getDisplayMedia`, or WebCodecs. The native Mac app captures
through ScreenCaptureKit and hardware-encodes H.264, or lossless PNG for HD
text. Pictures and video never enter the
control socket or a recording file.

The Mac's global Display setting, native screen-capture permission, and a
separate native device grant are required. Stored device grants default to
false, survive token reconnects, and reset on re-pairing. Temporary pairings
have a grant for that session only and cannot inherit a remembered device's
grant by claiming its ID. No phone message grants screen access.
When `features.displayRequests` is true, a connected phone may ask for native
approval, even if the global setting is off. Only the Mac owner's native
Allow action grants access. Requests expire after 60 seconds, are limited to
one pending request per session and eight overall, and have per-device/address
and global cooldowns. Revocation, pause, lock/sleep, re-pairing, cancellation,
and disconnect invalidate them. A request never starts capture automatically.

| Phone request | Fields | Meaning |
| --- | --- | --- |
| `displays` | `id` | Request the current authorized display list. Requests are bounded and rate limited: one sent while the Mac is still listing receives that list under the newest `id`, and one sent within 300 ms of an answer receives the same list again. A list request does not affect an active viewer. |
| `displayAccessRequest` | `id` | Request native approval when `features.displayRequests` is true. |
| `displayAccessCancel` | `id` | Cancel this session's matching pending request. |
| `displayStart` | `id`, `displayId`, `quality`, `sdp`, optional `patches` | Start a WebRTC offer with exactly one media section; SDP is limited to 64 KiB. `auto`, `battery`, and `sharp` use a receive-only video transceiver. `original` requires `features.displayOriginal` and uses only a data section. The display must have appeared in this session's latest list. |
| `displayAlive` | `id` | Renew the active viewing lease every second while visible. After four seconds without a renewal it expires. A late renewal cannot restart it. |
| `displayStop` | `id` | Stop only the matching viewer owned by this session. |
| `displayFocus` | `id` | Move the pointer to the active display. Also requires Accessibility. Selecting a display does not move the pointer. |
| `displayTap` | `id`, `x`, `y` | With `features.displayTap`, post a left click. Nearby taps within the Mac's double-click interval count as a double-click. |
| `displayTouch` | `id`, `op`, `x`, `y` | With `features.displayTouch`, send `rightClick`, `scrollStart`, `dragStart`, `move`, `end` or `cancel`. `smartZoom` also requires `features.displayTransform`. |
| `displayTransform` | `id`, `phase`, `x`, `y`, `scale`, `rotation` | With `features.displayTransform`, send `begin`, `change` or `end` for a two-finger transform. |

| Mac message | Fields | Meaning |
| --- | --- | --- |
| `displays` | `id`, `displays`, `canRequest`, optional `message` | A source is `{id, name, width, height, main}`. IDs are display UUIDs; dimensions describe the source, not the scaled video. A failure has an empty list and a useful message. `canRequest` permits showing the approval request button. |
| `displayAccess` | `allowed` | The Mac changed this device's viewing grant. Refresh the list; do not automatically start a viewer. |
| `displayRequest` | `id`, `state`, optional `message` | `pending`, `allowed`, `denied`, `expired`, `cancelled`, or `error`. IDs match the phone's access request. Approval enables listing, not automatic viewing. |
| `displayState` | `id`, `state`, optional `sdp`, optional `message` | `connecting`, `answer` with SDP, `streaming`, `stopped`, or `error`. `streaming` means native capture was requested; the phone must wait for actual video playback before showing it as live. |

Display input requires Accessibility and the current viewing lease. `id` is
the viewer's `displayStart` request, never a native display ID. Both axes are
absolute fractions in `[0, 1)` from the top left of the Mac picture before
phone zoom, pan and rotation. A scroll stays anchored at its start. `move`
may skip intermediate positions; `end` includes the final position. `cancel`
releases without moving. `move` and `end` without a matching start are ignored.
The host cancels held input on capture replacement, stop, release, permission
loss or six seconds without a contact update, even if heartbeats continue.

`displayTransform` uses the **initial** midpoint as `x`, `y` throughout.
`scale` is the positive distance ratio since the start (1 at rest) and
`rotation` is cumulative degrees counterclockwise (0 at rest). Each sample
includes both totals so intermediate changes may be dropped. The host emits
trackpad events only for axes that moved. `end` applies the final sample and
ends both axes. `displayTouch` with `op: "cancel"` interrupts both without
applying a pending change. Changes and ends cannot start a transform or
retarget another display. This is not a virtual touch digitizer.

The phone sends its offer as soon as it sets the local description, while
ICE gathering continues. The Mac uses ICE Lite and includes its candidates
in the answer. The browser initiates connectivity checks, so the Mac learns
the phone's address even when the offer has no candidates. No second offer
or candidate messages are needed. There are no external STUN/TURN servers
or cloud relays.
The Mac binds available IPv4/IPv6 interfaces explicitly so ICE retains the
correct local destination, including on VPN interfaces. A TCP-only reverse
proxy does not provide a media path. WebRTC encrypts media automatically, but
HTTP signaling remains vulnerable to on-path modification.

Only one viewer may be active. Every start has a unique host generation,
independent of client request IDs. Revocation, pause, lock, sleep, disconnect,
expired lease, and native capture failure cancel that generation. Late
native frames cannot revive a cancelled stream. The phone ignores answers and
stop messages for another request; a stale Stop cannot end a newer viewer.
Monitor removal stops the selected view instead of choosing another source.
Native source resolution/rotation changes rebuild capture with a new keyframe.

A failed UDP send is treated as packet loss. The Mac ends the viewer only when
sends keep failing for five seconds. While a viewer is active the Mac holds a
power assertion that keeps its displays from idle sleeping.

Capture buffers and encoded-frame queues are bounded. Capture is scaled to
the requested quality and negotiated H.264 level; bandwidth feedback adjusts
bitrate and frame rate. The sender begins at an IDR, and drops before encoding
or recovers at an IDR after an encoded queue discontinuity. The phone tears
down its peer and clears the video on deactivation, hiding, or disconnect.
Pinning the preview lets the same viewer stay active on other CmdPalm tabs
while the page is visible. After stopping, the phone requires another View tap.

HD text (`original`) uses an ordered reliable data channel named
`cmdpalm.original`, protected by DTLS. The host captures RGB pictures at up to
four updates per second and preserves source pixels up to 3840 on the longer
edge and 3840 × 2160 pixels in total, in any shape or orientation. A display
within both limits is never resampled. It encodes lossless PNGs without
upscaling, and receivers refuse pictures beyond either limit.
Clients that send `patches: true` can also receive changed regions after a full
picture. Older clients receive full pictures throughout.

Every binary message is at most 16 KiB. Its 16-byte header contains the
four ASCII bytes `CPNG` (full picture) or `CPAT` (patch), followed by three
little-endian u32 values for sequence, total payload length, and byte offset.
A full payload contains the PNG. A patch payload begins with four little-endian
u16 values for x, y, full width, and full height, followed by the cropped PNG.
Coordinates are measured in pixels from the top left. Each payload is limited
to 16 MiB. Receivers validate chunk order, PNG dimensions, and patch bounds.

The sender holds one transfer and one waiting update, caps SCTP buffering at
256 KiB, and ends a transfer that takes more than 12 seconds. A full picture
may replace a waiting update. Dependent patches travel in order, and the Mac
accumulates unsent changes while the waiting slot is occupied. Unexpected
channels or application messages from the phone end the viewer. The same
single-viewer grants, stop controls, and visible lease apply to both modes.

## Phone settings

Each remembered device can keep its own settings on the Mac, so they survive
a cleared browser and can be copied to another device. The phone's own
storage stays the source of truth; the Mac stores the object as it is.

```json
{ "t": "settingsSave", "settings": { "version": 1, "settings": { "theme": "dark" }, "keyboards": [] }, "updatedAt": 1750000000000 }
```

- `settings` must be a JSON object of at most 128 KiB. Its contents are up to
  the phone; the phone app sends `{version, settings, keyboards}` and leaves
  out per-device values such as the device name.
- `updatedAt` is when the person last changed a setting, in milliseconds since
  1970. The Mac keeps a save only if it is not older than the copy it has. It
  answers an older one with `settingsRestored`, which carries its own copy.
- Only devices paired with `remember: true` are stored; for others,
  `settingsSave` is ignored. There is no reply on success.
- `welcome` carries the saved copy as `settings: {settings, updatedAt}`. The
  phone applies it when it is newer than its own settings and otherwise sends
  `settingsSave`.
- If the Mac can't open its copy, `welcome` has no `settings` and
  `settingsSave` gets a `notice` with code `settings`, so an unread copy is
  never replaced. Try again later. Once the Mac can open it, it sends
  `settingsRestored`; treat that like `settings` in `welcome`.
- `settingsList` lists the other paired devices that have saved settings.
  `settingsCopy` with one of their `id`s answers with
  `{"t":"settings","settings":{…},"updatedAt":n}`. An optional numeric `id`
  is echoed in the reply so the phone can ignore a delayed answer to an older
  request. Reading this snapshot changes nothing on either device.
- The phone previews the available settings sections and custom keyboards.
  On confirmation it applies only checked sections, preserving preferences
  missing from older snapshots. Selected keyboards update matching IDs in
  place or are appended; other keyboards, their order, and the active keyboard
  are preserved. The resulting setup is saved as this device's own with a new
  `updatedAt`. Selections exceeding keyboard or backup-size limits are rejected
  before any changes are applied.
- Deck pages, app links and buttons are shared by the Mac. Deck button size
  and Follow active app can be copied; the selected page and pin stay local.
- Quick Actions are a separate device preference: `showQuickActions` and
  `quickActions`, an ordered list of up to five `{label, action}` entries.
  Each tap sends an ordinary `action` (`keys`, `system`, `media`, `app`,
  `shortcut` or `mouse`). Loading or copying a row never runs its actions.

These messages are allowed while input is paused.
