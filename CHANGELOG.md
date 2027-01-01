# Changelog

All notable changes to CmdPalm are recorded here. The release workflow turns
each section into the GitHub release notes and the in-app update notes, so
write entries for people using the app.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Fixed

- When your phone can’t reach the Mac, tapping **Pair with another Mac** now asks before removing the saved pairing. Tap **Cancel** to keep trying to reconnect.
- If CmdPalm’s list of paired devices is damaged, reopening the app no longer deletes the settings your phones keep on the Mac, such as custom keyboards and gestures. Pair a phone again and its settings come back.
- The CmdPalm menu now tells you when it couldn’t read the list of paired devices. **Remove All** in Settings → Devices clears what’s left, even with no devices paired.
- Removing a device now disconnects it before anything is saved. If the change can’t be saved, for example because the disk is full, CmdPalm warns you in its menu and in Settings → Devices, and keeps trying. Before, the device could quietly regain access the next time CmdPalm opened. The same goes for turning off a device’s screen mirroring, and for pairing a device again, which turns it off too.
- CmdPalm also warns you if it can’t delete the settings it kept for a removed device. It erases what’s in them where it can, and keeps trying to delete them, even after you reopen it. If the device pairs again, it starts without its old settings.
- CmdPalm now finishes removing a device before it quits. Before, quitting right after could undo it.
- If CmdPalm can’t open its data folder when it starts, it now loads your paired devices as soon as it can, without reopening.
- Phone settings that CmdPalm can’t open for a while, for example because of folder permissions, are no longer replaced by older ones from the phone. CmdPalm warns you, keeps trying, and updates the phone once it can open them.
- Removing a device now also deletes any damaged copy of its settings that CmdPalm had set aside. Copies left behind when CmdPalm was interrupted while saving are deleted the next time it opens.

## [1.2.1] - 2026-12-24

### Fixed

- The Mac menu now fits the pairing code without leaving large blank spaces above and below it.
- Connecting your phone no longer leaves a blank panel below the header. Your device, **Pair Another**, **Settings** and **Quit CmdPalm** stay visible as the menu resizes.

## [1.2.0] - 2026-12-24

You can now control your Mac by touching the live picture on your phone. Pin the picture while you type, dictate straight from Trackpad, and let Deck bring up the shortcuts for the app you’re using.

### Control your Mac from the picture

- **Tap to click** is on by default in fullscreen. Double-tap to open an item, swipe to scroll, hold and lift to right-click, or hold and move to drag. For the smaller preview, enable **Tap display to click** in Display options.
- With **Touch on**, pinch or rotate with two fingers to zoom or turn content in supported Mac apps. Double-tap with two fingers for Smart Zoom. Gestures target the point between your fingers.
- Tap **Touch on** to switch to **View only**. Pinch and pan the picture on your phone, keep hardware keyboard input local and disable **Pointer here**. CmdPalm remembers this choice separately from preview clicks.
- Rotate the fullscreen picture left or right while holding the phone upright. Tap the angle to reset it. Fullscreen drags in Chrome no longer select the viewer instructions.
- **Pin a live preview** to keep watching while using other tabs. Drag the picture or grip, tap the grip to change corners, or tap the picture to return to Display. Go fullscreen and exit back to the same tab, or stop viewing directly from the card.
- The floating preview fits above the typing panel and keeps Send accessible. Its controls line up in one row when space is tight. Smaller landscape screens can fit the trackpad beside the picture, and you can scroll the access instructions in a short preview.

### Trackpad, typing and dictation

- **Find My Pointer** highlights the Mac cursor without moving it. Try it on Trackpad or assign it to a Deck button or gesture.
- Enable **Quick Actions** in Trackpad settings to add, name and reorder up to five shortcuts above the pad. Each device gets its own row without changing the shared Deck.
- On an encrypted connection, tap the Trackpad microphone to **dictate directly** into the active Mac window. You can stop even while the microphone is opening. Stop clears the listening preview while still accepting the final words.
- **Simple typing layout** in Keyboard settings makes more room for the trackpad. Extra key rows tuck away on short screens, and Trackpad and Keyboard keep two lines of text visible above the phone keyboard.
- Live typing starts a fresh edit after you switch tabs, click with the trackpad or tap the Mac picture. Corrections won’t delete text at the new cursor position. Unsent edits stay available for review after reconnecting.
- Display keeps unsent drafts across tab changes, including when the picture is pinned. Returning to the keyboard lets you review the text before sending it.
- Leaving a typing panel, changing the cursor with a click, pausing or disconnecting discards late paste and dictation results. Opening fullscreen also stops the microphone and releases held controls underneath.

### Deck, apps and multiple displays

- Link Deck pages to Mac apps and enable **Follow active app** in Deck settings. Pin a page to keep it in view. New starter pages cover Keynote and VS Code, including support for current and older Keynote app IDs.
- Following pauses in the background and when control is paused. It also recovers if another device removes the page you were editing.
- Dense pages adjust spacing and columns to keep buttons at least 44 pixels wide on small phones. Other devices keep their layout. Labels have more room, and the file-text icon now appears correctly.
- Dragging Deck pages and custom keyboard tabs on a touchscreen works reliably. Large Deck edits save faster, and the Mac’s page and button counts update as soon as a save succeeds.
- **Move windows between displays** by holding an open app in Apps. CmdPalm skips the current display when known, lets you refresh after connecting a monitor and explains when a window can’t move. This uses Accessibility and works without screen mirroring.

### Phone layout and media

- New Home Screen shortcuts use a short version of the Mac’s name so you can tell your Macs apart.
- Landscape navigation keeps Settings and **Release all** within reach, with two columns of tabs on short screens. The selected tab is clearer in portrait, and releasing keys no longer covers the next control with a banner.
- Settings keeps the selected controls in view above the keyboard and gives the Mac name and response time more room. Updating from 1.1.0 preserves newer settings on the Mac when phone preferences haven’t changed.
- Media places playback and volume beside the other controls in landscape. Brightness and backlight buttons are easier to reach on short portrait screens. The volume slider shows a percentage and keeps your last adjustment through slow replies.
- Pending volume changes no longer undo Mute or carry over when volume control becomes unavailable. Held volume buttons stop repeating when the slider appears.

### Faster connections and more reliable input

- Trackpad opens sooner. The phone loads editors only when needed, requests Mac icons as they come into view and refreshes app lists when you return. The Mac compresses phone files and reuses cached copies more reliably.
- Touch indicators update once per frame without delaying input. Live typing processes the changed part of a draft, and reopening Settings no longer leaves extra network listeners running.
- Live video and HD text start connecting sooner. Refreshing the display list no longer releases held keys or causes extra vibrations. Stopped captures discard pending frame requests.
- Buffered video cannot re-enable clicks during an interruption, and a late connection check cannot restart an expired viewing session.
- When the Mac restarts sharing, the phone immediately begins reconnecting and resets its response time reading. During slowdowns, Trackpad combines recent motion and drops stale movement to avoid jumps when the connection recovers.
- Interrupted touches release mouse buttons, keys and media controls without leaving modifiers active.

### Mac app and access settings

- By default, enabling **Allow pairing with a PIN**, **Allow devices to ask to pair** or **Accept connections through a proxy on this Mac** requires the Mac’s own mouse, trackpad or keyboard. Paired devices can enable these options if you’ve turned on **Let paired devices approve requests**.
- Long lists of devices and pairing requests scroll inside the menu bar panel, keeping Pause, Settings and Quit in reach.
- The download is smaller. CmdPalm now uses one cryptography library, removes debug information and build-machine folder names from the shipped app, and lists repeated license texts only once. This release also updates dependencies and reduces copying of the Mac’s configuration.

## [1.1.0] - 2026-11-27

A phone can no longer approve its own access, and you can let paired devices
approve requests when the Mac's own keyboard and mouse aren't at hand. This
update also adds a quick menu to the menu bar icon, explains deck problems in
plain words, and fixes screen mirroring, voice typing and trackpad gestures.

### Security

- A paired device can no longer approve its own access. Pairing and
  screen-mirroring prompts, and the settings that turn on screen mirroring or
  shell commands, ignore clicks and keys CmdPalm sends for a phone. Approve
  them with the Mac's own trackpad, mouse or keyboard.
- If every paired device is yours, turn on **Let paired devices approve
  requests** in Settings → Devices so a phone can approve requests when the
  Mac's own keyboard and mouse aren't at hand. Turning it on needs the Mac's
  own input.
- Behind an allowed reverse proxy that adds its own X-Forwarded headers,
  CmdPalm uses the proxy's values instead of ones a device sent, so a device
  can't claim another address to get around pairing limits.

### Mac app

- A phone waiting for you to approve it now says the Mac stopped sharing
  when CmdPalm stops, instead of reporting a lost connection.
- Starting screen mirroring right after refreshing the display list no
  longer fails with a message to refresh the list.
- Voice typing says when the Mac can't transcribe your phone's language on
  the device, and how to add it to Dictation or use the microphone on your
  phone's keyboard instead.
- Screen mirroring shows a clear message instead of a technical error when
  it stops because of a problem on the Mac.
- HTTPS keeps the existing certificate authority if its settings file is
  lost, and issues a matching server certificate after an interrupted update,
  so devices don't have to trust a new certificate.
- Resetting the deck in Settings shows an error if it can't be saved,
  instead of appearing to succeed.
- Saving or importing a deck that is too large to send between the phone and
  the Mac now says how much to trim. Before, a phone save over the limit
  dropped the connection without an answer. Larger decks saved earlier still
  open and can be exported, and you can trim them on the phone: remove pages
  or buttons until the deck fits, and it saves then.
- Deck exports always import again, including decks with many nested
  sequences that grew past the import limit when indented.
- Right-click or Control-click the menu bar icon for a quick menu to pause or
  resume devices, open Settings, check for updates or quit.
- Opening a menu bar app from the phone no longer waits ten seconds and
  then reports that it couldn't finish.
- Starting screen mirroring while another device refreshes its display list
  no longer fails with “The Mac is still preparing its display list.”
- Deck links that no app on the Mac can open now report an error instead of
  appearing to work.
- Importing a deck file that's too large says so, instead of saying the file
  isn't a deck.
- Problems with an imported or saved deck are explained in plain words and
  name the page and button to fix, instead of showing technical errors. A
  deck from a newer version of CmdPalm says to update CmdPalm.

### Phone client

- Deck buttons with an unexpected icon, action or click name show the default
  icon and label instead of breaking the Deck.
- Voice typing filters microphone audio before converting it for the Mac,
  so high-pitched sounds no longer fold into distortion the recognizer hears.
- App icons are kept after a reconnect instead of downloading again each time
  the phone reconnects to the Mac.
- Caps Lock on a hardware keyboard now stays in step with the Mac in browsers
  that only report it turning on or off, such as Safari and Chrome on a Mac.
  Before, every second press was lost.
- Scrolling, pinching and rotating on the trackpad stop cleanly when the
  browser cancels one finger, instead of scrolling on with the other finger or
  jumping.

## [1.0.0] - 2026-11-20

See your Mac's screen on your phone while you use the trackpad or keyboard.
This update also reorganizes phone settings and improves recovery when
reconnecting or setting up HTTPS.

### Screen mirroring

- Open **Display** on your phone to view one Mac display. Use the preview on its
  own, alongside a trackpad or keyboard, or fullscreen. Pinch to zoom, drag to
  pan, and bring the Mac pointer onto the selected display.
- Choose adaptive live video or **HD text · lossless** for small text and code.
  HD text preserves source pixels within a 4K pixel budget and sends changed
  regions up to four times per second. Live video refines fine detail when the
  desktop settles and requests a shorter playback delay on supported browsers.
- Screen mirroring is off by default. Enable it in **General** and grant macOS
  Screen Recording permission. Allow individual devices in **Devices**, or
  approve a phone's access request on the Mac. The welcome guide explains setup.
- Display works over HTTP and HTTPS with encrypted media and needs a direct
  UDP connection. The Mac display stays awake while you view it. Pausing,
  locking, sleeping, revoking access, or leaving Display stops the view.

### Mac app

- Keep saved pairings when the Mac cannot read the trusted-device list.
  Remembered pairings leave an unreadable or newer-format list intact.
- Recover HTTPS if the saved certificate authority and key no longer match.
  Devices need to trust the replacement certificate. **Save Certificate**
  explains when a certificate is still being prepared.
- Preserve media keys held by another device when one phone disconnects.
  Volume reporting also supports devices with per-channel controls.
- Reject empty or duplicate page and button IDs in Deck saves and imports.
  Links to file servers or remote screen-sharing tools require shell-command
  permission, including SFTP, WebDAV and VNC.
- CmdPalm wakes less often in the background while idle in the menu bar.
  App and dependency license notices are available from **About**.

### Phone client

- Settings group Trackpad, Gestures, Keyboard, Display and Deck preferences into
  tabs. The connection card shows whether the connection is encrypted. Keyboard
  settings explain how to set up dictation for the current connection.
- Configure three- and four-finger gestures separately. **Copy settings from
  another device** includes **Show touches** with Trackpad settings and supports
  Display preferences. Device backups include Display preferences too.
- **Run Shortcut**, **Mouse click**, **Sequence** and **Wait** are available
  directly in action editors. Stored custom keyboards handle shortened IDs and
  invalid media keys more reliably.
- Larger touch targets and clearer labels make Settings easier to use with
  touch or a screen reader. **Tab** and **Shift+Tab** on a physical keyboard
  move between phone controls. The on-screen **Tab** sends Tab to the Mac.
- The trackpad shows tips for your enabled gestures, its short and long scroll
  strips use matching chevrons, and an empty app search offers **Clear search**.
- Reset and Forget explain the effect before you confirm. If the Mac reports a
  recoverable pairing problem, **Reconnect** keeps your saved pairing.
- Shared mouse buttons and media seek keys stay held until the last finger lifts.

## [0.8.1] - 2026-11-13

More reliable typing, dictation and Deck editing, safer shell command
shutdown, and better recovery from dropped connections.

### Mac app

- Stopping the server or quitting CmdPalm now stops running shell commands and
  any background jobs they started, just like pausing control.
- Stalled browser downloads and handshake writes now time out instead of
  holding connection slots open when a device drops off Wi-Fi.
- Deck sequences wait for Shortcuts to finish and report failed Shortcuts.
- Starting dictation on one device no longer blocks audio from another.
- Caps Lock is correct on the first connection and stays steady while text is
  temporarily typed with Caps Lock suppressed.
- Saving device settings keeps network requests responsive, and changing
  devices or importing and resetting the Deck keeps the Mac interface responsive.
- HTTP parsing rejects ambiguous request lines and headers, and secure proxies
  work with default ports in the Origin header. Buffered WebSocket frames are
  preserved during an upgrade.

### Phone client

- Offline and reconnecting sessions precache views and sheets, isolate cached
  builds, preserve the previous shell across interrupted updates, and offer
  retry after a failed tab load. Overlapping updates keep the newest complete
  cached interface available.
- Pausing control on the Mac now stops held media repeat, scroll-strip hold,
  held buttons and keys, and clears trackpad drag lock on the phone.
- If another device deletes a Deck page while you are editing one of its
  buttons, the editor keeps your draft and lets you save it onto the current
  page instead of discarding it.
- Live typing in the typing panel now starts fresh after using its arrow,
  Delete, Return or clipboard buttons, recovers cleanly from interrupted text
  composition, and keeps your draft when pasted text exceeds the 64 KB limit.
- Settings backups retry failed writes, keyboard touches follow a sideways
  rotation, and remote button edits no longer interrupt a Deck page swipe.
- Dictation flushes its last audio packet before stopping, and Deck app actions
  include a separate Hide choice.

## [0.8.0] - 2026-11-09

Undo Deck edits, back up your device’s setup, and keep unsaved changes ready
to retry. Dictation stops cleanly when control is paused, and sequences wait
for apps to become active before typing.

### Deck

- Undo and redo accepted edits from the Deck’s Edit toolbar, including deleted
  buttons and pages. Changes from another device clear the local history.
- Editors keep your draft until the Mac confirms saving. A failed save,
  dropped connection or conflicting change leaves it ready to review and retry.
- Saves check for newer changes on the Mac before replacing the shared Deck.
- A button held while another device reorders its page still runs the button
  you pressed. A remote change also safely cancels an unfinished drag.
- Sequences that open an app wait for it to become active before sending
  their next keystrokes. An app that cannot activate stops the sequence.

### Device backups

- Export and restore this device’s settings and custom keyboards from
  **Settings → Back up or restore this device** on the phone. Review the
  backup before replacing your setup. Pairing tokens are never exported,
  and restoring preserves this device’s name, pairing and remember choice.
- Damaged, unsupported and oversized backup files are rejected before
  changing anything. Shared Deck backups remain in Mac Settings → Deck.

### Voice

- Pausing control or disabling dictation on the Mac cancels recognition
  and releases the phone’s microphone. Resuming does not restart recording.
- Late replies from a previous dictation no longer stop a new one or mix
  its text into the new session.

## [0.7.0] - 2026-11-07

Put custom keyboards and Deck pages in the order you want, and copy just
the parts of another device's setup you need without replacing your own.

### Phone client

- Reorder custom keyboards and Deck pages by tapping Edit and dragging their
  tabs. Move left and Move right in each group's editor work too, along with
  Alt + Left or Right on a connected keyboard. The selected group stays open.
- Copy just the settings you need from another paired device: trackpad,
  gestures, keyboard settings, Deck button size, or appearance and feedback.
  Choose individual custom keyboards to add or update without removing the
  others in your setup. Nothing changes until you tap Copy selected.
- The copy picker explains that Deck pages and buttons are already shared
  across devices paired with the same Mac.

### Maintenance

- Updated the phone client's icons, styling, lint and test dependencies.

## [0.6.0] - 2026-11-02

Caps Lock now lights up on the phone's Mac keyboard, and text typed as key
presses comes out as written while it is on. Alongside, a round of fixes
keeps saved settings, the deck and HTTPS safe from damaged files and long
uptimes, makes more of the phone work with a keyboard and screen readers,
and tightens what deck buttons can do while shell commands are off.

### Mac app

- If the list of paired devices can't be read when CmdPalm opens, the
  settings each device kept on the Mac are no longer deleted with it.
- A saved deck CmdPalm can't use, for example one from a newer version, is
  set aside instead of being overwritten by the next change.
- HTTPS keeps working on a Mac that stays on for months. CmdPalm renews its
  certificate while it runs, tries again a minute after a failure instead of
  waiting for a restart, and replaces certificate files that don't match.
- Phone settings the Mac couldn't save, for example because the disk is
  full, now show an error on the phone instead of being lost at the next
  restart.
- Renaming a device in Settings also shows the new name for a device that is
  connected right now.
- After an app launches or a drive is connected, the app list and its icons
  share one look through your app folders instead of each starting its own.
- Turning shell commands off also stops the ones still running.
- A device paired while the disk was full is saved once there is room
  again, instead of being forgotten when CmdPalm next opens.
- Open at Login asks you to move CmdPalm to the Applications folder when it
  was opened from the disk image, instead of adding a login item that opens
  nothing after a restart.

### Deck, apps and media

- A deck change made while the Mac is busy is undone on the phone with a
  message, instead of showing a change the Mac never saved.
- Dragging a button to a new place is saved even when you tap Done or switch
  tabs before lifting your finger.
- Lock Screen, Sleep and Display Sleep buttons that were waiting for typing
  to finish no longer run if you pause CmdPalm meanwhile.
- Shortcuts whose names start with a hyphen run instead of failing.
- Renaming a custom keyboard and then tapping Duplicate keeps the new name.
- Duplicate in the button editor keeps the changes you just made, for the
  button and its copy.
- A button the Mac can't read, for example from a phone page left open
  across an update, says so instead of seeming to work.

### Keyboard and voice

- The Caps Lock key on the Mac keyboard lights up while Caps Lock is on,
  whether it was turned on from the phone or on the Mac itself, so capitals
  never come as a surprise. Custom keys that send Caps Lock light up too.
- Text typed as key presses comes out as written while Caps Lock is on,
  instead of all in capitals.
- A key another device is holding down, such as Delete, still works when
  you tap it or dictation corrects a word.
- In shortcut fields, Esc on a hardware keyboard picks the Escape key instead
  of closing the editor, Tab moves on to the next control, and the Shift a
  character like "?" needs no longer sticks to the next key you type.
- A key held down on an iPad keyboard keeps working after the connection
  drops and comes back.
- Dictation stops with a message when a call, Siri or another app takes the
  microphone, instead of looking active while nothing is heard. Stopping and
  starting it quickly no longer leaves audio open in the background.
- Long text copied from the Mac is cut to the size the phone can send back,
  so it can be pasted on the Mac again in any language.

### Trackpad

- Scrolling momentum stops when the phone disconnects or lets go of
  everything, instead of gliding on for up to four seconds.
- Games and apps that read raw mouse movement keep getting it while the
  pointer is pushed against the edge of the screen.
- When two devices scroll or zoom at once, one can no longer end the
  other's gesture early.

### Phone and tablet

- Keys on the Mac keyboard and custom keyboards no longer look pressed after
  you lock the phone or switch apps mid-press.
- The volume slider follows the Mac again after you switch tabs mid-drag.
- The click buttons, the keys above the phone keyboard and the modifier keys
  work with a keyboard and with VoiceOver and TalkBack. A hardware keyboard
  no longer also sends Return or Space to the Mac when it presses a button
  on the phone.
- The screen stays on while you wait for the Mac to approve a new device,
  and CmdPalm asks again to keep it on if the system lets go while it's open.
- Forgetting a Mac also clears its app list.

### Privacy and security

- The Mac refuses requests with a repeated Host or Content-Length header,
  which a proxy in front of it could read differently.
- Links that open a terminal or connect to a file server, such as `ssh:`
  and `smb:`, need shell commands turned on, like links to files.

## [0.5.2] - 2026-10-31

A round of fixes that keep input in order and every device responsive.
Pasted text arrives before the keys you press after it, other phones keep
working while a long text is typed, the phone follows the Mac's keyboard
layout right away, and deck and media buttons work with a keyboard and
screen readers.

### Mac app

- Switching the Mac's keyboard layout, say from U.S. to German, updates
  the keys on the phone right away, even while you use another app. Before,
  the phone could keep the old layout until CmdPalm was next opened.
- The QR code and PIN in Settings keep renewing even when they were
  refreshed in the last second before they expired.
- Importing a deck checks the file's size before reading it, so picking a
  very large file by mistake no longer stalls the app.
- Quitting CmdPalm and opening it again straight away leaves it running.
  The new copy could hand over to the one that was quitting, and then both
  were gone.
- Saving the deck or pairing a device no longer holds up the other
  connected devices while the change is written to disk.

### Deck, apps and media

- Pausing CmdPalm also stops what a shell command left running in the
  background, such as `cmd &` or `nohup`.

### Keyboard and voice

- Text that is pasted always arrives before the keys you press after it.
  Pressing Return right after a paste could send a message before the text
  was in it.
- While a long text is typed as key presses, other phones and tablets keep
  working. Their keys, clicks and releases go through at once instead of
  waiting for the typing to finish.
- Tapping the microphone off and straight back on no longer cancels the new
  dictation without a word.

### Phone and tablet

- When the Mac is asleep or out of reach, the app shows its "can't reach
  your Mac" screen sooner, instead of waiting on files it already has.
- Holding rewind or fast forward keeps going when another finger taps the
  same button.
- Holding an app in **Apps** and switching tabs no longer opens that app's
  menu over the other tab.
- Deck buttons and media buttons work with a keyboard and with VoiceOver
  and TalkBack.
- On iPhone, haptics keep working after a button disappears while your
  finger is on it, for example when you switch tabs mid-press.

### Privacy and security

- Wrong PINs from another device on the network no longer block pairing by
  approval on the Mac.
- Behind a reverse proxy that adds to the `X-Forwarded-Host` and
  `X-Forwarded-Proto` headers, CmdPalm uses the values the proxy added, not
  ones the phone sent.
- A device you remove on the Mac can't sneak back in by reconnecting at the
  moment it is removed.

## [0.5.1] - 2026-10-30

CmdPalm has a new Mac icon made for Liquid Glass, and a round of fixes.
Deck buttons always act on the button you touch and run their steps in
order, dictation keeps your last phrase, and several phones on the same
Wi-Fi can connect at once. Thank you for the bug reports that led to many
of them.

### Mac app

- The Mac app icon uses Liquid Glass on macOS 26 and later, with dark,
  clear and tinted appearances. Its shape and spacing line up with other
  icons in the Dock and Finder, including on macOS 15. The icon on the
  phone's home screen and in the browser matches it.
- The "CmdPalm is available" note in the menu goes away once you've seen
  the update, even if you skip it or choose to be reminded later.
- Changing a server setting no longer shows CmdPalm as off for a moment
  while the server restarts.
- Quitting CmdPalm right after it pastes text puts back what was on your
  clipboard.

### Deck, apps and media

- Tapping or holding a deck button always acts on that button. After you
  switched tabs, the deck could show one page while acting on another, so a
  tap could run, and a hold could edit, the button in the same spot on the
  other page. Editing a button you added could open **Play / Pause** or an
  empty editor instead. The deck also comes back on the page you left it on.
- Saving, deleting or duplicating a deck button acts on that button even if
  another device changes the same page while its editor is open. The page
  editor closes if another device deletes the page, instead of changing a
  different one.
- When the phone isn't connected, a deck button's editor stays open with
  your changes, so you can save them once it reconnects, and **Add page**
  no longer opens a page that was never saved.
- The row of deck page names scrolls to keep the selected page in view.
- A deck button's steps run in order. Opening an app or link, or running a
  shortcut or shell command, now waits for the keys and text before it, so
  text no longer lands in the app that just opened and a shortcut reads
  what ⌘C copied.
- Links pasted with a space before or after them open, instead of being
  refused as a kind of link that isn't allowed.

### Keyboard and voice

- On Android and in desktop browsers, tapping a key while editing a custom
  keyboard opens **Edit key** for that key, instead of a **New key** sheet
  that couldn't delete it.
- Dictation keeps your last phrase when you tap the microphone off and on
  again quickly, and a short dictation right after another is no longer cut
  off before its text arrives.

### Phone and tablet

- Several phones and tablets on the same Wi-Fi can connect at once over
  IPv6. They shared one connection limit, so loading the app on one could
  leave another unable to connect.

## [0.5.0] - 2026-10-28

The trackpad feels more like a Mac's. Pinch to zoom smoothly and turn two
fingers to rotate, with smart zoom and three-finger drag if you want them.
Haptics work on iPhone again, the full Mac keyboard can fill a phone held
upright, and CmdPalm tells you plainly when it can't reach your Mac. Thank
you to everyone who tried CmdPalm and shared ideas; several of them are in
this release.

### Trackpad

- **Smooth zoom.** Pinching zooms the way a Mac trackpad does, in apps that
  support it, such as Safari, Photos, Preview and Maps. To keep pressing
  ⌘+ and ⌘− instead, choose it under **Pinching** in the advanced settings.
- **Rotate.** Turn two fingers to rotate photos, maps and PDFs.
- Zooming and rotating start as soon as your fingers move, even when you
  pinch or turn around one finger that stays still, while two-finger
  scrolling stays a scroll.
- **Smart zoom**, if you turn it on: double-tap with two fingers to zoom in
  on a web page or PDF, and again to zoom back out. It's off at first,
  because right-clicks then wait a moment to see whether a second tap
  follows.
- **Three-finger drag**, in the advanced settings, drags windows and
  selects text with three fingers, like the Mac's accessibility option.
  Three-finger swipes turn off while it's on.
- Pinch your thumb and three fingers together to show your apps, or spread
  them to show the desktop. Pinching and spreading with three or four
  fingers can do any action under **Gestures**.
- **Scroll strip at the screen edge** puts the scroll strip right against
  the edge of the screen. Slide a finger along the side of the phone, or
  the edge of its case, to scroll without looking.
- **Scroll strip width** makes the strip wider and easier to hit.
- The setting that hides the Click and Right-click buttons is now called
  **Show click buttons**, so it's easier to find.

### Keyboard

- **Sideways keyboard** shows the full Mac keyboard across the whole screen
  of a phone held upright, turned on its side and without the trackpad.
  Turn the phone to type with landscape-sized keys, even with rotation
  locked. Switch it on in the phone's settings or with the button next to
  **Mac** on the Keyboard tab.

### Deck, apps and media

- A deck button whose shell command fails now says why, such as "command
  not found", instead of seeming to do nothing. A button waits up to a
  second and a half for its command, so the steps after it run once it's
  done.
- Shell commands typed on an iPhone keep plain quotes and dashes. iOS
  turned `"` into `“` and `--` into `—` as you typed, which broke longer
  commands while short ones like `say test` still worked.
- A new **Look Up** Mac action looks up the word under the pointer, for a
  gesture or a deck button.

### Phone and tablet

- **Haptics work on iPhone again.** iOS 26.5 stopped playing the haptics
  CmdPalm asked for and now plays one only when you tap something made to
  give one. The trackpad, keys, click buttons and deck buttons are now
  built that way, so you feel taps, clicks and key presses. Swipes and long
  presses still can't be felt on iPhone.
- **Key press haptics**, in the phone's settings, turns the tap you feel on
  each key press on or off without turning off other haptics.
- **A clear screen when the Mac is away.** When the Mac is asleep, off or on
  another network, CmdPalm says it can't reach it, lists what to check and
  offers **Try again**, instead of a spinner or a blank page. It reconnects
  by itself as soon as the Mac is back, and the same screen covers the app
  if the connection is gone for a while.
- With the encrypted connection, the home screen app keeps a copy of itself
  and a small offline page, so it opens even the first time the Mac can't
  be reached.

### Fixes

- An app you quit from the **Apps** tab leaves the **Open** list right
  away, even when the Mac takes a moment to finish quitting it.
- Editors that slide up from the bottom, such as the ones for naming a deck
  page or a button, stay above the phone's keyboard, so you can see what
  you type. The field you're typing in scrolls into view, and the phone no
  longer offers to fill in a contact while you name things.
## [0.4.0] - 2026-10-24

A smoother pointer and a keyboard that knows its left from its right. The
pointer glides evenly at high speeds, the right ⌘, ⌥ and ⇧ keys reach the
Mac as themselves for hyper keys and other tools that tell them apart, and
the deck fills wide screens with a button size you choose.

### Trackpad

- The pointer glides on through a Wi-Fi packet that arrives a little late,
  instead of stopping and then catching up. This is most noticeable with a
  high pointer speed.
- Pointer acceleration eases in and out instead of switching on at a fixed
  finger speed, and fast pointer speeds smooth out uneven touch timing, so
  the pointer no longer surges and hitches as you speed up and slow down.

### Keyboard

- The right ⌘, ⌥ and ⇧ keys on the Mac keyboard now press the right-side
  keys on the Mac when you tap, double-tap or hold them, so apps that tell
  the sides apart work from the phone. For example, a Raycast hyper key set
  to right ⌘. Each side lights up on its own.
- Custom keyboards can have right-side ⌃, ⌥, ⇧ and ⌘ keys.

### Deck, apps and media

- The deck uses the space on wide screens. A page's columns are what a phone
  held upright shows; a phone turned sideways or a tablet fits more buttons
  of the same size instead of a few huge ones.
- **Settings → Deck → Button size** makes deck buttons smaller, to fit more
  on a page, or larger, on this device only.
- Deck button labels and icons scale with the button. Labels on narrow
  buttons no longer break in the middle of a word, and the smallest buttons
  show just their icon.

### Phone and tablet

- Vibration on Android phones is strong enough to feel: the shortest taps
  were too brief for many phone motors. A deck button or gesture that fails
  now buzzes twice.
- Haptics on iPhone and iPad (iOS 18 and later) are set up the way the
  earlier WebPad's were.

### Fixes

- An app you quit from the **Apps** tab no longer stays in the **Open**
  list until you refresh it.
- When you set up a keyboard shortcut, the key it uses, such as the C in
  ⌘C, shows as chosen in the key field instead of looking like a hint.
## [0.3.2] - 2026-10-20

A steadier CmdPalm. Pause stops a deck button at once, a held key or drag
survives a weak moment on Wi-Fi, and the phone no longer loses changes or
gets stuck while it reconnects. Other devices on the network also have
fewer ways to get in the way.

### Fixes

- **Pause** and disconnecting now stop a deck button's remaining shortcuts
  and clicks at once, instead of after the whole sequence has played.
- A held key, drag or modifier is no longer let go when one of the phone's
  check-ins arrives late. If the phone really drops off the network, a held
  key still stops repeating within 3 seconds.
- Changing a setting while CmdPalm restarts its server, such as turning off
  shell commands, is no longer undone when the restart finishes.
- After you rename the Mac, or it gets a new name when it joins a network,
  the QR code and the encrypted connection use the new name without
  restarting CmdPalm.
- Starting voice typing again right after stopping it could type old text
  or leave speech recognition running on the Mac.
- Momentum scrolling no longer jumps after the Mac was busy typing, and a
  scroll from a second device properly ends the first one.
- **Open Settings** for Accessibility works when the permission was turned
  off while CmdPalm was running.
- Saving the certificate in **Settings → Phone Setup** says so if it fails.
- Problems found while loading saved files at launch now appear in the logs.

### Phone and tablet

- Deck changes made while the phone is reconnecting are no longer shown and
  then quietly lost. The phone says the change wasn't saved.
- Voice typing can no longer start while the phone is reconnecting and then
  stay stuck listening.
- The Apps tab no longer keeps loading when you open it while the phone
  reconnects, and it refreshes after a reconnect.
- With **Tap, then drag** on, a tap followed quickly by a two-finger
  gesture no longer loses the click.
- After locking the phone mid-press, modifiers, click buttons and media keys
  no longer stay held on screen or block the next press.
- A setting changed just before you close CmdPalm is saved.

### Privacy and security

- A device that asks for approval and leaves before you answer now has to
  wait after a few tries, like one you decline, so it can't flood the Mac
  with prompts.
- The Mac refuses requests that carry a body, so a second request can't be
  hidden inside one that passes through a proxy on the Mac.

### Other ways to connect

- A reverse proxy that connects to CmdPalm over IPv6 (`::1`) gets the higher
  connection limit meant for proxies.
- `X-Forwarded-For` entries that include a port are understood.

## [0.3.1] - 2026-10-17

Pick the scroll strip you like: the new short handle, the long strip from
earlier versions, or none at all.

### Trackpad

- **Scroll strip** under **Settings → Scrolling & zoom** now offers Short,
  Long and Hide. Long brings back the full-height strip, which scrolls only
  while your finger moves. Short is the handle from 0.3.0 that keeps
  scrolling while you hold it at either end.
- Which side the strip is on is now its own setting, **Scroll strip side**,
  in the advanced settings. A strip you had hidden or moved to the left
  stays that way.

## [0.3.0] - 2026-10-17

Scroll long pages with one thumb, and a crash on macOS 27 is fixed. The
scroll strip gets a shorter handle that keeps scrolling while you hold it,
the keyboard's return key no longer turns into an emoji, and every download
can now be checked against the source it was built from.

### Trackpad

- The scroll strip is now a short handle with arrows, so it no longer looks
  like a menu button. Drag it to scroll, or drag it to the top or bottom of
  the trackpad and hold it there to keep scrolling, faster the further you
  go. Turn this off with **Hold to keep scrolling** in the advanced settings.

### Fixes

- CmdPalm could crash on macOS 27 when an app that reads the screen through
  accessibility, such as Screenpipe, looked at the pairing PIN in the welcome
  guide, the menu or Settings.
- The return key on the phone's keyboard showed an emoji on iPhone and iPad.
  It now shows the ⏎ symbol, like the other keys. Home and End in shortcut
  labels use ⇱ and ⇲ for the same reason.
- The F8 key now tells screen readers it plays and pauses.

### Privacy and security

- Every release file now has a signed build attestation, which proves it was
  built by this repository's release workflow and from which commit.
  [SECURITY.md](https://github.com/rahatsagor/CmdPalm/blob/main/SECURITY.md#updates)
  shows how to check a download.

## [0.2.0] - 2026-10-14

A more dependable update. Typing, pasting and voice typing behave better,
pairing copes with slow networks, and the QR code can now use any address
for people who connect through a VPN or their own setup.

### Fixes

- Pasting while the Mac was still typing earlier text could paste your
  previous clipboard instead.
- A held ⌘ or other modifier no longer turns typed text or dictation
  corrections into shortcuts, such as ⌘⌫ moving a file to the Trash.
- Starting and stopping voice typing quickly, or disconnecting while it
  started, could leave speech recognition running on the Mac. Stopping
  CmdPalm now stops it too.
- Pairing with the QR code on a slow network tries again instead of quietly
  falling back to the PIN screen, and says what to do if it can't connect.
- The phone no longer waits forever for approval after the Mac goes to sleep
  or drops off the network.
- Occasional wrong PINs are forgotten after an hour, so they no longer add
  up to ever longer lockouts.
- A device removed on the Mac can no longer bring its settings back by
  saving them just as it is removed. Devices that aren't remembered can't
  see other devices' settings.
- When the Mac isn't connected to a network, the menu says so instead of
  showing a QR code that can't work.
- Changing the port after CmdPalm couldn't start now starts it, and quick
  restarts no longer leave the server on an old setting.
- A damaged settings file is no longer renamed again on every launch.
- One IPv6 device can no longer hold every approval request slot.

### Other ways to connect

For people who connect their devices in their own way. Nothing changes if
you don't use these.

- **Custom** in **Settings → Phone Setup** puts any address in the QR code:
  one of the Mac's other addresses, such as a VPN's, a name from your own
  DNS, or the `https://` address of a reverse proxy.
- Names without dots, and names under `.home.arpa` and `.internal`, work as
  well as `.local`.
- **Accept connections through a proxy on this Mac**, under **Settings →
  Advanced**, lets a reverse proxy on the Mac pass along which device is
  connecting and whether the connection is encrypted. It is off by default.

## [0.1.1] - 2026-10-10

A safer, smoother update to the first release. Voice typing now stays
entirely on your Mac, other devices on your network have fewer ways to get in
the way, and pairing and reconnecting on the phone are more reliable.

### Privacy and security

- Voice typing always runs on your Mac. If your Mac can't recognise a
  language on-device, CmdPalm tells you instead of sending audio to Apple's
  servers.
- The PIN only works while CmdPalm shows it on the Mac, and for three
  minutes after, so nobody can try to guess it while you aren't pairing.
  Wrong PINs from IPv6 addresses are counted per network, so a device can't
  get around the lockout by switching addresses.
- A device whose approval requests keep being declined has to wait before
  asking again. Requests can't hide invisible characters in their names,
  and pressing Return no longer approves a device.
- Pause also stops shell commands that a deck button started.
- Passwords copied from a password manager are never sent to a phone, and
  clipboard managers no longer record the clipboard CmdPalm restores after a
  paste.
- Another device on the network can no longer use up the connections your
  phone needs.
- The phone shows **Not encrypted** while it is connected over HTTP, and
  explains how to turn on the encrypted connection.
- The Mac app is signed with the hardened runtime.

### Phone and tablet

- Scanning the QR code works the first time, even on a phone that was
  paired before and then removed on the Mac.
- When the Mac app updates, an open CmdPalm page reloads itself instead of
  showing empty tabs.
- **Reconnect** is offered after you tap Disconnect.
- Keys pressed while the phone is reconnecting can't get stuck, and live
  typing no longer deletes text on the Mac after the connection drops.
- The home screen app opens its "can't reach your Mac" screen within a few
  seconds when you're away from the Mac's network.
- A **Cancel** button while the Mac is asked to approve, and clearer
  messages when pairing doesn't work.
- Voice typing starts more reliably on iPhone and iPad.
- Settings that can't work in your browser, such as haptics on iOS 17 or
  Keep Screen On without the encrypted connection, are hidden or say why.
- The deck editor counts text the way the Mac does, so long text in other
  languages isn't rejected after you save.
- Clearer labels for app and mouse buttons, a styled volume slider in
  Firefox, and better VoiceOver and keyboard support in sheets.

### Mac app

- Opening CmdPalm while it's already running shows its settings.
- Deck buttons that control other apps through AppleScript now get a proper
  permission prompt.
- Devices are removed with **Remove** everywhere, and VoiceOver no longer
  reads the secret pairing code from the QR code.
- If the server can't start, the menu bar says so instead of staying on
  "Starting…".

## [0.1.0] - 2026-10-09

The first release.

### Trackpad

- Move, tap to click, two-finger tap to right-click, touch and hold to drag,
  tap-then-drag and optional drag lock.
- Two-finger scrolling with native scroll phases and momentum, so apps scroll
  the way they do with a real trackpad. Pinch to zoom.
- Three- and four-finger swipes and taps, each assignable to any action.
- Click buttons and a scroll strip for one-handed use.
- Smooth pointer motion: the Mac paces movement between network packets, so
  the cursor glides instead of stepping, even on busy Wi-Fi.
- A wider trackpad in landscape, with the controls moved to the sides.

### Keyboard

- A full Mac keyboard that shows the labels of the Mac's current input source,
  including option-layer characters and dead keys.
- Sticky, lockable modifiers and shortcuts that always arrive as one combo,
  even on a slow network.
- Multi-touch keys: hold several at once for any combination, and touches
  between keys still land on the nearest one.
- Custom keyboards with only the keys you need: keys, shortcuts, modifiers,
  media keys and mouse buttons on a grid you arrange, with an optional
  trackpad. Starts with presentation, game and editing layouts.
- Key repeat that follows the Mac's repeat speed.
- Live typing with autocorrect and dictation from the phone keyboard, or send
  text as Unicode, keystrokes, or a paste.

### Deck, apps and media

- A deck of buttons for keys, text, apps, websites, system actions, Shortcuts,
  mouse clicks and multi-step sequences. Shell commands are available once you
  allow them on the Mac.
- Launch, switch, hide and quit Mac apps with their real icons, including
  apps in folders you add, such as one on an external drive.
- Media and volume controls.

### Voice

- Talk into the phone and the Mac types it, using on-device speech recognition
  where the Mac supports it.

### Mac app

- Menu bar app with pairing by QR code, PIN or approval on the Mac. The QR
  code can hold the Mac's name or its IP address, for phones that can't open
  `.local` names.
- Remembered devices with rename and remove, and a pause switch that also
  stops text still being typed and buttons still running.
- Encrypted connections with a certificate generated on your Mac.
- Automatic updates with release notes.
- Notices the Accessibility permission as soon as you grant it, without a
  relaunch.

### Phone and tablet

- Works in Safari, Chrome, Firefox and Samsung Internet, with instructions
  for adding CmdPalm to the home screen in each, plus a full-screen button
  where the browser supports it. On Android, CmdPalm installs as an app over
  the encrypted connection.
- Your settings, custom keyboards and gestures are kept on the Mac for each
  device, so they survive a cleared browser, and you can copy them from
  another device.

[Unreleased]: https://github.com/rahatsagor/CmdPalm/compare/v1.2.1...HEAD
[0.7.0]: https://github.com/rahatsagor/CmdPalm/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/rahatsagor/CmdPalm/compare/v0.5.2...v0.6.0
[0.5.2]: https://github.com/rahatsagor/CmdPalm/compare/v0.5.1...v0.5.2
[0.5.1]: https://github.com/rahatsagor/CmdPalm/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/rahatsagor/CmdPalm/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/rahatsagor/CmdPalm/compare/v0.3.2...v0.4.0
[0.3.2]: https://github.com/rahatsagor/CmdPalm/compare/v0.3.1...v0.3.2
[0.3.1]: https://github.com/rahatsagor/CmdPalm/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/rahatsagor/CmdPalm/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/rahatsagor/CmdPalm/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/rahatsagor/CmdPalm/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/rahatsagor/CmdPalm/releases/tag/v0.1.0
[0.8.0]: https://github.com/rahatsagor/CmdPalm/compare/v0.7.0...v0.8.0
[0.8.1]: https://github.com/rahatsagor/CmdPalm/compare/v0.8.0...v0.8.1
[1.0.0]: https://github.com/rahatsagor/CmdPalm/compare/v0.8.1...v1.0.0
[1.1.0]: https://github.com/rahatsagor/CmdPalm/compare/v1.0.0...v1.1.0
[1.2.0]: https://github.com/rahatsagor/CmdPalm/compare/v1.1.0...v1.2.0
[1.2.1]: https://github.com/rahatsagor/CmdPalm/compare/v1.2.0...v1.2.1
