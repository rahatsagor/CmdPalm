# Security

CmdPalm lets another device type and click on your Mac, so the bar for who may
connect is high. This page describes how that works and how to report a
problem.

## Reporting a vulnerability

Please report vulnerabilities privately through
[GitHub security advisories](https://github.com/rahatsagor/CmdPalm/security/advisories/new)
rather than in a public issue. Include the CmdPalm version, what an attacker
needs (same network, a paired device, physical access), and steps to
reproduce. You should hear back within a week.

Only the latest release receives fixes.

## How devices are trusted

- **Pairing.** A device can pair in three ways:
  - the single-use code in the QR code (144 bits of randomness),
  - the six-digit PIN shown on the Mac,
  - approval on the Mac, which shows a prompt you have to accept.

  PIN and approval can each be turned off in **Settings → Phone Setup**. The
  code and PIN change every 10 minutes and after each pairing that uses
  either of them. The PIN also changes after each lockout.
- **Guessing.** The PIN only works while the Mac shows it in the CmdPalm menu
  or settings, and for three minutes after, so nobody can try PINs while you
  aren't pairing. After 5 wrong PINs an address is locked out, starting at
  30 seconds and doubling up to 15 minutes. IPv6 addresses are counted per
  /64 network, so one device can't dodge the lockout by switching addresses.
  Wrong PINs are forgotten after an hour without any, so occasional typos
  don't add up to longer lockouts. After 20 wrong PINs within a minute, from
  any mix of addresses, pairing by PIN pauses for everyone until the minute
  has passed. QR pairing and Mac-side approval remain available, so PIN
  guessing from another device cannot block them.
- **Approval requests.** Each address (or IPv6 /64 network) can wait on one
  request at a time. After 3 requests in a row are declined, left
  unanswered or abandoned by the device, that address has to wait before
  asking again, from 30 seconds up to 15 minutes. Device names and models
  are shown without invisible formatting characters, so a request can't
  disguise itself, and pressing Return never approves one.
- **Remembered devices** receive a random token. The Mac stores only a SHA-256
  hash of it, together with the device ID, in
  `~/Library/Application Support/CmdPalm`. Removing a device in
  **Settings → Devices** revokes its token, deletes the phone settings kept
  for it, damaged copies included, and disconnects it immediately. If the Mac
  can't write that to disk, the device stays blocked while CmdPalm runs but
  could reconnect after it reopens, so CmdPalm shows a warning and keeps
  retrying until it's saved.
  Files it can't delete are erased in place and deleted later, also after
  CmdPalm reopens. If it can neither delete nor change a file, it warns you
  and keeps trying. A removed device that pairs again starts with no saved
  settings. Only if the list of paired devices is damaged before such a file
  could be deleted can its old settings come back to it.
- **Other websites** can't drive CmdPalm from a browser on your network: the
  server rejects WebSocket connections whose `Origin` doesn't match its own
  address, and answers only requests addressed to names public DNS can't
  serve, which blocks DNS rebinding: an IP address, `localhost`, a name
  without dots, a name under `.local`, `.home.arpa` or `.internal`, or the
  custom address you set on the Mac.
- **Connection limits.** Each address can hold at most 16 connections, and an
  IPv6 /64 network can hold 64. Idle connections are closed and recycled, so another
  device on the network can't use up the connections your phone needs. An
  allowed proxy on the Mac may hold up to 64, since it connects for every
  phone that uses it.

## Network

CmdPalm listens on one port (8790 by default) on your local network. That
port speaks both HTTP and HTTPS.

- **HTTP** is the default because phones can open it without any setup. On
  HTTP, anyone who can watch your Wi-Fi traffic could see what you type, and
  could copy a remembered device's token and use it to connect as that
  device until you remove it. Use HTTP only on networks you trust, and
  remove any device you no longer use. The phone shows **Not encrypted**
  while it is connected over HTTP.
- **HTTPS** uses a certificate authority created on your Mac the first time
  CmdPalm runs. Its private key never leaves the Mac. The authority is
  limited by name constraints to local addresses, so even if it were stolen
  it could not be used to impersonate public websites. Install it on your
  phone from **Settings → Phone Setup → Encrypted Connection**, and compare
  the SHA-256 fingerprint shown there if you want to be sure. The
  [encrypted connection guide](https://cmdpalm.app/docs/encrypted-connection/)
  walks through installing, checking and removing it.
  The generated certificates cover `.local` and `localhost` names and the
  supported local IPv4 ranges. Use the encrypted address shown by CmdPalm.
  Accepting a hostname over HTTP does not add it to the certificate: custom
  names under `.home.arpa` or `.internal`, dotless names and IPv6 need a
  reverse proxy with its own certificate for HTTPS.
- **A reverse proxy on the Mac** is ignored unless you turn on **Accept
  connections through a proxy on this Mac** in **Settings → Advanced**. With
  it on, CmdPalm believes the `X-Forwarded-For`, `X-Forwarded-Proto` and
  `X-Forwarded-Host` headers on connections from the Mac itself, so each
  phone behind the proxy keeps its own address and lockouts. CmdPalm uses the
  last value of each header, the one your proxy adds, so the proxy should set
  all three itself. Devices on the network can't use these headers, and
  browsers can't add them to the requests CmdPalm answers, but another
  program on the Mac could claim a different address for itself. It still
  needs the code, the PIN or your approval, within the same limits. If your
  proxy makes CmdPalm reachable from the internet, turn off
  **Allow devices to ask to pair**.

There are no accounts, no analytics and no cloud relay. CmdPalm contacts
GitHub to check for updates, and nothing else. Voice typing is transcribed on
the Mac itself; if on-device recognition isn't available for a language,
voice typing is unavailable rather than sent to a server.

## What a paired device can do

A paired device can do anything you can do with a keyboard and mouse, except
approve access in CmdPalm itself: CmdPalm's approval prompts, and the settings
that turn on screen mirroring, shell commands, PIN pairing, pairing requests
or connections through a local proxy, ignore clicks and keys CmdPalm generates
for a device. Approve them with this Mac's own trackpad, mouse or keyboard.
If every paired device is yours, you can turn on **Let paired devices approve
requests** in **Settings → Devices**, which lets paired devices do all of
this; turning it on needs the Mac's own input. A device can still use other
apps on the Mac, so pair only devices you trust. Beyond that:

- **Shell commands** from deck buttons are off until you allow them in
  **Settings → Deck**, and turning them on asks for confirmation.
- **Links** from deck buttons can't open `javascript:` or `data:` URLs.
  Links that open local files, terminals, file servers, or remote screen-sharing
  sessions require shell-command permission. These include `file:`, `ssh:`,
  `sftp:`, `webdav:`, and `vnc:`.
- **The clipboard** is only sent to a phone when that phone asks for it, and
  never when it holds something marked as concealed, such as a password
  copied from a password manager. When text is sent as a paste, CmdPalm puts
  it on the clipboard briefly and then restores what was there, marked so
  clipboard managers skip both.
- macOS **Secure Input** (password fields, for example) blocks typed text.
  CmdPalm tells the phone when that happens instead of working around it.
- **Screen mirroring** is off by default and needs both Screen Recording
  permission and a separate grant for the device in Mac Settings → Devices.
  Existing pairings do not receive that grant automatically. Remembered
  device grants reset on re-pairing; temporary grants end with the connection.
  A phone can request access but cannot grant it. The Mac owner must approve
  the named device in the native panel with the Mac's own input, unless you let
  paired devices approve requests; approval can also enable the global
  screen-mirroring setting. Requests are bound to the authenticated
  connection, expire after one minute, and are rate limited across token
  reconnects.
  Disconnect, cancellation, revocation, pause, lock, and sleep invalidate them.
  One allowed device can view one selected display at a time. No video is
  written to disk or sent through an external server.

Screen video uses WebRTC's encrypted media transport on both HTTP and HTTPS.
HD text uses lossless PNG pictures over a DTLS-encrypted WebRTC data channel,
with the same grants, cancellation, and viewing lease. It sends up to four
updates per second at up to 4K. Full pictures and negotiated patches share
a 16 MiB payload limit, 16 KiB chunks, and bounded queues. Pictures never use an HTTP endpoint or the control socket.
This does not secure an HTTP page, token, or signaling exchange: an on-path
attacker could modify signaling or steal a pairing token. The existing HTTPS
connection is recommended. Direct local UDP connectivity is required; no
public STUN/TURN service or cloud relay is contacted.

Screen mirroring stops when the phone leaves Display without pinning the preview,
is backgrounded, or loses its connection, and when the Mac pauses, locks, sleeps,
revokes access, loses the selected display, or stops capture. The Mac also expires a viewing lease
after four seconds without a visible phone's renewal. While a device is
viewing, the Mac's displays do not idle to sleep; locking or sleeping the Mac
still ends the view. Stop and revocation
invalidate the stream generation before native capture cleanup, so late
callbacks cannot send frames into a replacement session.

**Pause** in the menu bar panel stops all input immediately, including text
still being typed, deck buttons that are still running and shell commands
they started. While paused, a device can't run actions, read or set the
clipboard, start voice input, or view the screen. Active dictation is cancelled, connected
phones release their microphones, and late results from cancelled dictation
are discarded. Turning off dictation also cancels every active stream.
Apps and Shortcuts that a button already
opened keep running, as if you had opened them yourself.

Device backup files contain the phone's settings and custom keyboard
definitions. Pairing tokens and device identity are excluded; restoring a
backup preserves the destination device's name and pairing choice. Screen
viewing grants stay on the Mac and are never included in device backups.

## Updates

Updates are delivered with [Sparkle](https://sparkle-project.org). Both the
update feed and every update archive are signed with an EdDSA key held only by
the release workflow, and the app refuses updates that fail either check.

CmdPalm is not notarized by Apple. Releases are built on GitHub Actions from
the tagged source, signed with the same self-signed certificate every time
and with the hardened runtime turned on, and `SHA256SUMS` is attached to
every release.

Every release file also has a signed
[build attestation](https://github.com/rahatsagor/CmdPalm/attestations). It
proves the file was built by this repository's release workflow, and from
which commit. To check a download, install the [GitHub CLI](https://cli.github.com)
and run:

```sh
gh attestation verify CmdPalm.dmg --repo rahatsagor/CmdPalm
```

An attestation shows where a file came from, not that the code is free of
bugs. Version 0.2.0 and earlier don't have one.

## Logs

Logs in `~/Library/Logs/CmdPalm` record connections, errors and timing. They
never contain typed text, dictation, clipboard contents or deck button
contents.
