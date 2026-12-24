<div align="center">

<img src="web/public/icon.svg" width="112" height="112" alt="CmdPalm app icon" />

# CmdPalm

### Your Mac, in your palm.

See and control your Mac from your iPhone, iPad or Android phone.
Screen mirroring, trackpad, keyboard, shortcut deck and voice typing, together in your browser.<br />
**No app to install on the phone. No CmdPalm account. Free and open source.**

<br />

<a href="https://github.com/rahatsagor/CmdPalm/releases/latest/download/CmdPalm.dmg"><img src="https://img.shields.io/badge/Download_for_Mac-f9813d?style=for-the-badge&logo=apple&logoColor=white" alt="Download for Mac" height="36" /></a>
&nbsp;
<a href="https://cmdpalm.app"><img src="https://img.shields.io/badge/Website-1f1f1f?style=for-the-badge&logo=safari&logoColor=white" alt="Website" height="36" /></a>
&nbsp;
<a href="https://cmdpalm.app/docs/"><img src="https://img.shields.io/badge/Docs-1f1f1f?style=for-the-badge&logo=readthedocs&logoColor=white" alt="Docs" height="36" /></a>

<br />

[![Latest release](https://img.shields.io/github/v/release/rahatsagor/CmdPalm?style=flat-square&label=release&color=f9813d)](https://github.com/rahatsagor/CmdPalm/releases/latest)
[![macOS 15+](https://img.shields.io/badge/macOS-15%2B-1f1f1f?style=flat-square&logo=apple)](#requirements)
[![Apple silicon](https://img.shields.io/badge/Apple%20silicon-native-1f1f1f?style=flat-square)](#requirements)
[![AGPL-3.0 License](https://img.shields.io/badge/license-AGPL--3.0-1f1f1f?style=flat-square)](LICENSE)

[Using Windows? Meet WinPalm](#using-windows-meet-winpalm)

<br />

<a href="https://cmdpalm.app"><img src="docs/media/hero.webp?v=ec5c0b8" width="800" alt="Tap the Mac screen, pin its preview, find the pointer, switch Deck pages, dictate a message and pause control from the Mac menu" /></a>

</div>

<br />

<table>
<tr>
<td width="33%" align="center" valign="top">

**1. Install on your Mac**<br />
<sub>It lives in the menu bar.</sub>

</td>
<td width="33%" align="center" valign="top">

**2. Scan the QR code**<br />
<sub>Open your phone's camera and scan the QR code.</sub>

</td>
<td width="33%" align="center" valign="top">

**3. You're in control**<br />
<sub>Add it to your home screen and it opens like an app.</sub>

</td>
</tr>
</table>

## Using Windows? Meet WinPalm.

<table>
<tr>
<td width="180" align="center" valign="middle">
<a href="https://github.com/rahatsagor/WinPalm"><img src="docs/media/winpalm.svg" width="140" height="140" alt="WinPalm app icon" /></a>
</td>
<td valign="middle">

<sub>ALSO FROM RS APPLICATION</sub>

### Your PC, in your palm.

**[WinPalm](https://github.com/rahatsagor/WinPalm)** brings the same phone-to-computer idea to Windows, with native Windows input and integrations. Turn your phone into a Windows trackpad, keyboard and shortcut deck.

**[WinPalm on GitHub →](https://github.com/rahatsagor/WinPalm)** · [Website](https://winpalm.rsapplication.com) · [Windows documentation](https://winpalm.rsapplication.com/docs/)

</td>
</tr>
</table>

## See your Mac. Stay where you are.

<a href="https://cmdpalm.app/guides/mac-screen-on-phone/"><img src="docs/media/display.webp?v=ec5c0b8" width="800" alt="A tap on the landscape display opens What’s New on the Mac, then the live preview floats over Trackpad" /></a>

**Screen mirroring** puts a selected Mac display on your phone, with a trackpad
or keyboard beneath the live preview. Choose **View** to hide those controls.
In fullscreen, touch controls the Mac by default. Switch to **View only**
to zoom and pan locally. Automatic,
Save battery and Sharper text tune the stream; **HD text · lossless** preserves
picture detail up to 4K and updates changed areas up to four times per second.

Screen mirroring requires CmdPalm 1.0.0 or later and is **off by default**.
Enable **Allow screen mirroring** in the Mac’s
General settings, grant macOS **Screen Recording** permission, and allow screen
access for the device under **Devices**. Pairing for control does not grant viewing.
A phone can ask, but you approve on the Mac with its own trackpad, mouse or
keyboard, unless you let paired devices approve requests under **Devices**.
One allowed device can view one selected display at a time. Media is encrypted
over WebRTC; HTTPS also protects the browser page, controls and pairing. Pin
the preview to keep it visible on other CmdPalm tabs. Drag the picture or tap
the grip to switch corners. Tap the picture to return to Display, or tap the
fullscreen button for a closer look. **Exit** takes you back to your other tab.

<p align="center">
  <img src="docs/media/fullscreen.png?v=ec5c0b8" width="680" alt="Landscape Display with Touch on, Pointer here, rotation, zoom and Exit controls" />
</p>

In fullscreen, use the left or right rotation button to fit a wide Mac screen
along the length of an upright phone, even with orientation lock on. Tap the
angle to return upright. **Fit** resets zoom without undoing the turn.

With **Touch on** in fullscreen, tap to click, double-tap to open an item
or swipe to scroll under your finger. Hold for about half a second, then
lift to right-click or move to drag. With a mouse or pen, drag directly.
Pinch or spread two fingers to zoom, turn them to rotate, or double-tap
with two fingers for Smart Zoom. Sliding both fingers together scrolls.
These gestures target the point between your fingers, even on a turned
picture. They use Mac pointer and trackpad events, not a native touchscreen.
They require Accessibility permission and support in the Mac app.

Tap **Touch on** to switch to **View only** and pinch or pan just the
picture on your phone. The toolbar zoom and rotation buttons always adjust
only the picture. In View only, **Pointer here** is disabled and an attached
keyboard stays local. Tap **View only** to control the Mac again.
CmdPalm remembers that choice separately from **Tap display to click**,
which enables clicks on the smaller Display preview.
Going fullscreen cancels dictation, so tap Stop first to keep the final words.
Closing the preview stops sharing. Backgrounding the phone app or pausing, locking or sleeping
the Mac ends viewing. Audio continues to play on the Mac.

[Screen mirroring setup →](https://cmdpalm.app/docs/screen-mirroring/)

## Everything you need from the couch

<table>
<tr>
<td width="50%" valign="top">

<img src="docs/media/trackpad.webp?v=ec5c0b8" width="100%" alt="Trackpad with Quick Actions and Find My Pointer highlighting the Mac pointer" />

#### Trackpad
Tap to click, drag, two-finger scrolling with real momentum, a one-thumb
scroll strip that keeps going while you hold it, smooth pinch zoom and
two-finger rotation like a Mac trackpad, and three- and four-finger gestures
you can assign. The pointer glides smoothly even on busy Wi-Fi.

Tap the crosshair on **Trackpad** to **Find My Pointer**. A ring briefly
follows the pointer on the Mac without moving or clicking it, even when
screen mirroring is off. You can also assign it to a gesture or Deck button.

Turn on **Settings → Trackpad → Quick Actions** for up to five shortcuts
above the pad. Tap a shortcut in Settings to change its action or label and
use the arrows to reorder it. The row is specific to this device and hides
while typing or when space is tight.

</td>
<td width="50%" valign="top">

<img src="docs/media/keyboard.webp?v=ec5c0b8" width="100%" alt="Typing on a full Mac keyboard on the phone" />

#### Keyboard
Shows your Mac's own layout, with sticky modifiers, function and media keys,
and follows the Mac when you switch input sources. Shortcuts arrive intact
even on shaky Wi-Fi, and you can hold several keys at once for any
combination. Sideways keyboard fills an upright phone with the full Mac
keyboard.
In **Type**, use **Live** to type as you go or turn it off to review a draft.
Enable **Settings → Keyboard → Simple typing layout** for more trackpad space.
Changing tabs, clicking on Trackpad or tapping the Mac picture starts a fresh
edit, so corrections stay at the new cursor position. Display keeps unsent
drafts across tabs, even with the preview pinned.
If the connection drops, unsent edits stay in the open panel for review.
Send or clear the draft to resume Live.

</td>
</tr>
<tr>
<td valign="top">

<img src="docs/media/custom.webp?v=ec5c0b8" width="100%" alt="A custom game keyboard with WASD keys" />

#### Custom keyboards
Only the keys you need, laid out how you like: arrows for slides, WASD for
games, or your editing shortcuts. Each key stays pressed for as long as you
touch it.
Tap Edit and drag the keyboard tabs to put your groups in the order you want.

</td>
<td valign="top">

<img src="docs/media/deck.webp?v=ec5c0b8" width="100%" alt="Deck follows Keynote and VS Code, then the VS Code page is pinned" />

#### Deck
A button grid like a Stream Deck: shortcuts, text snippets, apps, websites,
system actions, Shortcuts automations, mouse clicks and multi-step
sequences that run in order, shared by all your devices. Shell commands work
too, once you allow them.
Tap Edit and drag the page tabs to reorder them across your devices.
Link a page to a Mac app and turn on **Follow active app** in Deck settings
to switch to its first linked page when the app comes forward. Pin the current
page to hold it in view. Edit also offers starter pages for Keynote and VS Code.
Undo and redo in the Edit toolbar recover accepted edits, including deleted
buttons and pages. Changes from another device clear this device’s Undo history.
App buttons offer **Show / hide**, **Open**, **Hide** and **Quit**.
Sequences wait for a Shortcuts automation to finish successfully before
running the next step; a failed Shortcut stops the sequence.

</td>
</tr>
<tr>
<td valign="top">

<img src="docs/media/apps-media.webp?v=ec5c0b8" width="100%" alt="Launching a Mac app from its icon on the phone" />

#### Apps and media
Launch, switch, hide and quit apps with their real icons, including apps on
an external drive. Touch and hold an open app to move its front window to
another display using **Move window to display**. This requires Accessibility
and an extended desktop. Screen mirroring can stay off. Play, pause and
skip, or adjust volume, display brightness and keyboard backlight. The volume
slider shows a percentage and cancels pending adjustments when you mute.

</td>
<td valign="top">

<img src="docs/media/voice.webp?v=ec5c0b8" width="100%" alt="Dictation from Trackpad fills in a draft in Messages on the Mac" />

#### Voice
Tap the microphone on **Trackpad** to dictate into the active Mac text field.
Tap Stop to finish the draft. Speech is recognised
on the Mac itself and never sent to a server.

</td>
</tr>
</table>

Pair multiple phones and tablets with one Mac. Each device keeps its own
preferences, gestures and custom keyboards. All paired devices share the
shortcut Deck. [Manage device settings and backups →](https://cmdpalm.app/docs/settings-and-devices/)

<div align="center">

<a href="https://cmdpalm.app/#film"><img src="docs/media/film.jpg?v=ec5c0b8" width="640" alt="Watch the 99-second CmdPalm film featuring fullscreen touch and pinned previews" /></a>

<sub><a href="https://cmdpalm.app/#film">▶ Watch the 99-second film on cmdpalm.app</a></sub>

</div>

## Made for real life

<table>
<tr>
<td width="33%" valign="top">

**Presenting**<br />
<sub>A custom keyboard with giant ← and → keys, and B for a black screen.
Walk the stage.</sub>

</td>
<td width="33%" valign="top">

**Movie night**<br />
<sub>Play, pause, skip, volume and brightness without leaving the couch.</sub>

</td>
<td width="33%" valign="top">

**Cooking**<br />
<sub>Prop the phone on the counter and scroll the recipe with messy hands.</sub>

</td>
</tr>
<tr>
<td valign="top">

**Gaming**<br />
<sub>A WASD layout where every key stays pressed for as long as you hold it.</sub>

</td>
<td valign="top">

**Streaming**<br />
<sub>Go live, mute the mic and switch scenes from a page on your Deck.</sub>

</td>
<td valign="top">

**See and reply**<br />
<sub>Read a message in Display, then type or dictate a reply without walking back to the Mac.</sub>

</td>
</tr>
</table>

## Away from home, too

CmdPalm works on your local network and can also be reached from another
network through a private VPN such as **Tailscale**. Connect the Mac and phone
to your tailnet, then choose the Mac’s Tailscale address in
**Settings → Phone Setup → Address in the QR code → Custom**. Open that link
and pair your phone. Keep the Mac awake and CmdPalm running.

The screen stream also needs a working direct UDP path. Controls may connect
while Display cannot; video is not guaranteed on every VPN or relayed route.
CmdPalm does not provide a hosted screen relay. Follow the
[remote-access guide](https://cmdpalm.app/docs/remote-access/) for setup and
connection requirements.

## Private by design

<table>
<tr>
<td width="50%" valign="top">

**Your own connection**<br />
Connect over your local network or a private VPN you configure. There is
no CmdPalm account, analytics or hosted control/screen-streaming service.
Optional third-party networking services have their own policies.

</td>
<td width="50%" valign="top">

**Only devices you pair**<br />
Pairing needs the QR code, the PIN shown on your Mac, or your approval on
the Mac. You can remove a device at any time.

</td>
</tr>
<tr>
<td valign="top">

**One switch to stop everything**<br />
Pause in the menu bar stops all input instantly, including text that is
still being typed and shell commands left running in the background.
It also stops screen mirroring.

</td>
<td valign="top">

**Encrypted when you want it**<br />
CmdPalm can create its own certificate for HTTPS, protecting the browser
page, controls and pairing. Screen media is encrypted over WebRTC.
Nothing you type ever appears in its logs.

</td>
</tr>
</table>

Read [SECURITY.md](SECURITY.md) for the full details.

## Requirements

- A Mac with Apple silicon, running macOS 15 Sequoia or later.
- An iPhone or iPad with iOS 17 or later, or an Android phone, on the same
  local network as the Mac, or connected through your private VPN. CmdPalm
  works in Safari, Chrome, Firefox and Samsung
  Internet.

## Install

**With Homebrew**

```sh
brew install --cask rahatsagor/tap/cmdpalm
```

**Or download it**

1. Download [CmdPalm.dmg](https://github.com/rahatsagor/CmdPalm/releases/latest/download/CmdPalm.dmg)
   and drag CmdPalm into Applications.
2. Open CmdPalm from Applications. If macOS blocks it, click **Done** or
   **OK**, then go to **System Settings → Privacy & Security** and click
   **Open Anyway** under Security. Confirm the next prompt and authenticate
   if asked. The button appears only after you try opening the app.
3. Look for CmdPalm in the menu bar and continue with setup.

CmdPalm isn’t notarized by Apple yet. The
[illustrated installation guide](https://cmdpalm.app/download/) walks through
first-launch approval and includes a Terminal alternative. Only approve a
copy you intentionally downloaded from the official releases.


## Get started in a minute

See [what changed in 1.2.0 and 1.2.1](https://cmdpalm.app/docs/whats-new/).
The [CmdPalm docs](https://cmdpalm.app/docs/) explain every screen, setting
and button in detail, from [getting started](https://cmdpalm.app/docs/getting-started/)
to the [encrypted connection](https://cmdpalm.app/docs/encrypted-connection/)
and [troubleshooting](https://cmdpalm.app/docs/troubleshooting/).

1. **Allow Accessibility.** macOS requires it for any app that moves the
   pointer or types. CmdPalm asks on first launch and opens the right page in
   System Settings.
2. **Scan the QR code** in the menu bar with your phone's camera. You can
   also open the address shown under the code and enter the six-digit PIN
   while the CmdPalm menu is open. CmdPalm remembers the phone, so it
   reconnects on its own next time.
3. **Add it to your home screen** for a full-screen app:
   - **iPhone and iPad:** Share → Add to Home Screen.
   - **Android:** Chrome installs web apps only over an encrypted connection.
     Set it up from **Settings → Phone Setup → Encrypted Connection** on the
     Mac, then install CmdPalm from Chrome's menu. Without it, Chrome can add
     a shortcut that opens in a browser tab.

New Home Screen shortcuts use a short version of the Mac’s name.

<p align="center">
  <img src="docs/media/connected.png?v=ec5c0b8" width="320" alt="Compact CmdPalm 1.2.1 menu showing the connected iPhone, pause switch, Pair Another, Settings and Quit" />
</p>

Open CmdPalm in the Mac menu bar to see who’s connected. Use the switch
at the top to pause control. To add a second phone, choose **Pair Another**.
Choose **Hide QR Code** to return to the device list.

By default, use the Mac’s own mouse, trackpad or keyboard to enable PIN
pairing, pairing requests or proxy access. **Settings → Devices → Let paired
devices approve requests** also lets paired controllers enable those options.
Read the [access settings](https://cmdpalm.app/docs/settings-and-devices/#approve-changes-on-the-mac)
before allowing remote approval.

> [!TIP]
> If scanning the QR code on an Android phone doesn't open CmdPalm, set
> **QR link uses** to **IP Address** under the QR code. Some Android phones
> can't open `.local` names.

### Voice typing

Browsers allow the microphone only over an encrypted connection. Open
**Settings → Phone Setup → Encrypted Connection** on the Mac, install the
certificate on your phone as shown, then pair with the **Encrypted link**.
Trackpad, keyboard, Deck and screen mirroring also work over HTTP. You can
also use the microphone on your phone’s own keyboard over either connection.

Tap the microphone on **Trackpad** to dictate directly into the active Mac
window, or use it in the typing panel with **Live** off to review the text
before sending. Tap the stop button to finish, even while the microphone is
opening.

Your Mac recognises the speech itself, so voice typing needs on-device
recognition for your phone's language. If CmdPalm says it isn't available,
turn on Dictation in **System Settings → Keyboard** and add that language so
macOS downloads it, or use the microphone on your phone's keyboard.

## Gestures

| On the trackpad | Does |
| --- | --- |
| Tap | Click |
| Two-finger tap | Right-click |
| Touch and hold, then move | Drag |
| Tap, then touch again and move | Drag |
| Two-finger move | Scroll |
| Drag the scroll strip on the edge | Scroll; hold the short strip at the top or bottom to keep going |
| Pinch | Zoom smoothly, as on a Mac trackpad (or ⌘+ and ⌘−) |
| Turn two fingers | Rotate photos, maps and PDFs |
| Two-finger double-tap | Smart zoom (turn it on in settings) |
| Three-finger swipe up / down | Mission Control / App Exposé |
| Three-finger swipe left / right | Switch spaces |
| Three-finger tap | Middle click |
| Three-finger move | Drag (turn it on in settings; three-finger swipes then turn off) |
| Four-finger swipe up / down | Apps (Launchpad on macOS 15) / Show Desktop |
| Thumb and three fingers pinch / spread | Apps / Show Desktop |

The scroll strip can be short, long or hidden under **Settings → Trackpad →
Scrolling** on the phone. Use **Scroll strip options** to change its width
and side, or put it at the screen edge so a finger sliding along the side of
the phone scrolls. Open **Settings → Gestures** to change gesture actions,
with separate tabs for three and four fingers. Pointer acceleration is under
**Trackpad → Pointer & dragging**.

**Modifiers** work three ways: tap for the next key only, double-tap to lock,
or hold while you press another key or click. The hand button in the top bar
lets go of every held key and button at once.

On a physical keyboard connected to your phone or iPad, **Tab** and **Shift+Tab**
move focus through the phone UI. To send Tab to the Mac, open the on-screen
**Keyboard → Mac** layout and tap **Tab**. Use its **Shift** key to send Shift+Tab.

## Troubleshooting

<details>
<summary><strong>The Mac menu is too tall or goes blank when my phone connects</strong></summary>
<br />

Update to **1.2.1** or later. The pairing panel fits its contents and the
device row, Settings and Quit stay visible when a phone connects. Long lists
of devices and requests scroll inside the menu. If you cannot reach Settings,
[download the latest version](https://cmdpalm.app/download/).

</details>

<details>
<summary><strong>The phone can't reach the Mac</strong></summary>
<br />

For ordinary LAN use, both devices need to be on the same network. For VPN connections, check your private network and the [remote-access guide](https://cmdpalm.app/docs/remote-access/). Guest networks and some office or hotel
Wi-Fi block devices from talking to each other. If scanning the QR code
doesn't open CmdPalm, set **QR link uses** to **IP Address** under the QR code.
Check that the macOS firewall allows incoming connections for CmdPalm.

</details>

<details>
<summary><strong>Controls work, but Display won’t connect</strong></summary>
<br />

On the Mac, open **Settings → General** and check **Allow screen mirroring**
and macOS **Screen Recording** permission. Then open **Settings → Devices**
and make sure the phone has screen access. If the view stalls over a VPN,
try connecting both devices to the same Wi-Fi network. Display needs a
direct UDP connection.

[Screen mirroring setup and troubleshooting](https://cmdpalm.app/docs/screen-mirroring/)

</details>

<details>
<summary><strong>The pointer stopped moving after an update</strong></summary>
<br />

macOS ties the Accessibility permission to the app's signature. If CmdPalm is
listed and switched on but nothing happens, select it in **System Settings →
Privacy & Security → Accessibility**, remove it with the – button, then add it
again.

</details>

<details>
<summary><strong>Keys type the wrong characters</strong></summary>
<br />

CmdPalm follows the Mac's current input source. For apps that ignore typed
text, such as games, virtual machines and remote desktops, set **Send text
as** to **Key presses** under **Settings → Keyboard → Text compatibility** and turn **Live**
off in the typing panel. Live typing always sends characters.

</details>

<details>
<summary><strong>Using a VPN, your own DNS name or a reverse proxy</strong></summary>
<br />

Most people never need this. If you connect your devices some other way,
CmdPalm can go along with it:

- **A VPN or mesh network** (WireGuard, Tailscale, ZeroTier and the like):
  in **Settings → Phone Setup**, set **Address in the QR code** to
  **Custom** and pick the Mac's VPN address from the menu next to the field.
- **A name from your own DNS**, such as `studio.home.arpa`: type it in
  **Custom**. CmdPalm accepts connections that use that name.
- **A reverse proxy on the Mac** (Caddy, nginx, or a VPN's HTTPS sharing):
  point the web/control connection at `http://localhost:8790`, type its `https://` address in
  **Custom**, and turn on **Accept connections through a proxy on this Mac**
  under **Settings → Advanced**. The phone then gets an encrypted connection
  from the proxy's certificate.

A web reverse proxy does not carry Display’s separate UDP media stream.
See the [remote-access guide](https://cmdpalm.app/docs/remote-access/) for
screen-stream requirements.

Each address is a separate site to the phone's browser, so pair once for
each address you use.

</details>

<details>
<summary><strong>Something else</strong></summary>
<br />

The [troubleshooting docs](https://cmdpalm.app/docs/troubleshooting/) cover
more problems. Logs are in `~/Library/Logs/CmdPalm`, and they never contain
what you type.
Please include them when you
[open an issue](https://github.com/rahatsagor/CmdPalm/issues/new/choose).

</details>

## Build from source

You need Xcode, Rust, [Bun](https://bun.sh) and
[XcodeGen](https://github.com/yonaskolb/XcodeGen).

```sh
brew install xcodegen
scripts/build-app.sh          # build/Release/CmdPalm.app
```

[CONTRIBUTING.md](CONTRIBUTING.md) covers the project layout and development
workflow. Bug reports and ideas are welcome as
[issues](https://github.com/rahatsagor/CmdPalm/issues); the project does not
accept pull requests.

## License

© 2026 CmdPalm. Free and open source under the
[GNU Affero General Public License v3.0](LICENSE). You may use, study, share
and modify CmdPalm, but anything you distribute or offer to others that is
based on it must be released under the same license, with its full source
code.

<div align="center">
<br />
<a href="https://cmdpalm.app"><img src="web/public/icon.svg" width="40" height="40" alt="" /></a>
<br />
<a href="https://cmdpalm.app"><strong>cmdpalm.app</strong></a>
</div>
