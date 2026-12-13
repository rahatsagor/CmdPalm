// High-level input helpers shared by the trackpad, keyboards and deck.

import { send, onMessage, pointer, labels, isOpen, notify } from './connection'
import { haptic } from './haptics'
import { forgetHardwareKeys } from './hardware'
import { Key, MODIFIER_CODES } from './keys'
import { Modifiers } from './modifiers'
import type { MediaKey, MouseButton, TextMode } from './protocol'
import { settings } from './settings'

export const modifiers = new Modifiers({
  keyDown: (code) => send({ t: 'key', code, down: true, repeat: false }),
  keyUp: (code) => send({ t: 'key', code, down: false }),
})

/** Keys currently held by a finger, so a lost touch can still be released. */
const heldKeys = new Map<number, number>()
/** Fingers holding each key code: the Mac has one key, released by the last. */
const keyCount = new Map<number, number>()
const buttonCount = new Map<MouseButton, number>()
const mediaCount = new Map<MediaKey, number>()

/** Stepping keys still repeating, so Release all can stop them. */
const repeating = new Set<() => void>()

function stopRepeating() {
  for (const stop of repeating) stop()
}

/** The Mac let go of everything this device held; press locks again. */
function macReleased(restore: boolean) {
  stopRepeating()
  heldKeys.clear()
  keyCount.clear()
  buttonCount.clear()
  mediaCount.clear()
  if (!restore) modifiers.dropTouches()
  if (restore) modifiers.restoreLocks()
}

onMessage((message) => {
  // The Mac releases everything a device held when it reconnects or pauses.
  if (message.t === 'welcome') macReleased(true)
  else if (message.t === 'paused') macReleased(!message.paused)
})

if (typeof document !== 'undefined') {
  // The connection sends a release when the page hides.
  document.addEventListener('visibilitychange', () => {
    const visible = document.visibilityState === 'visible'
    if (!visible) modifiers.dropTouches()
    macReleased(visible && isOpen())
  })

  // A control removed mid-press (a tab switch, a view swap) never sees its
  // finger lift; the lift still reaches the document.
  const lost = (event: PointerEvent) => {
    keyUp(event.pointerId)
    modifiers.cancel(event.pointerId)
  }
  document.addEventListener('pointerup', lost)
  document.addEventListener('pointercancel', lost)
  document.addEventListener('lostpointercapture', (event) => {
    if (event.target === document) lost(event)
  })
}

/** Press a key until `keyUp`; `extraMods` are held with it (a ⌘Z key). */
export function keyDown(pointerId: number, code: number, extraMods = 0) {
  if (MODIFIER_CODES[code] || heldKeys.has(pointerId)) return
  const mods = modifiers.use() | extraMods
  heldKeys.set(pointerId, code)
  const count = keyCount.get(code) ?? 0
  keyCount.set(code, count + 1)
  if (count === 0) send({ t: 'key', code, down: true, mods, repeat: settings.keyRepeat })
}

export function keyUp(pointerId: number) {
  const code = heldKeys.get(pointerId)
  if (code === undefined) return
  heldKeys.delete(pointerId)
  const count = (keyCount.get(code) ?? 1) - 1
  if (count > 0) {
    keyCount.set(code, count)
    return
  }
  keyCount.delete(code)
  send({ t: 'key', code, down: false })
}

export function tap(code: number, extraMods = 0): boolean {
  const mods = modifiers.use() | extraMods
  return send({ t: 'tap', code, mods })
}

/** Type a character as a key press so it can be part of a shortcut. */
export function tapChar(ch: string): boolean {
  const key = labels.value.forChar(ch)
  return !!key && tap(key.code, key.mods)
}

export function click(button: MouseButton = 'left') {
  const mods = modifiers.use()
  send({ t: 'button', button, op: 'click', mods })
}

export function buttonDown(button: MouseButton = 'left') {
  const mods = modifiers.use()
  const count = buttonCount.get(button) ?? 0
  buttonCount.set(button, count + 1)
  if (count === 0) send({ t: 'button', button, op: 'down', mods })
}

export function buttonUp(button: MouseButton = 'left') {
  const count = buttonCount.get(button)
  if (count === undefined) return
  if (count > 1) { buttonCount.set(button, count - 1); return }
  buttonCount.delete(button)
  send({ t: 'button', button, op: 'up' })
}

/** Scrolling and pointer motion pick up held modifiers (⇧-scroll, ⌘-drag). */
export function beginPointerGesture() {
  if (modifiers.state.touching) modifiers.use()
}

export function media(key: MediaKey, op: 'down' | 'up' | 'click' = 'click') {
  if (op === 'down') {
    const count = mediaCount.get(key) ?? 0
    mediaCount.set(key, count + 1)
    if (count > 0) return
  } else if (op === 'up') {
    const count = mediaCount.get(key)
    if (count === undefined) return
    if (count > 1) { mediaCount.set(key, count - 1); return }
    mediaCount.delete(key)
  }
  send({ t: 'media', key, op })
}

// macOS does not auto-repeat synthesized media keys, so stepping keys repeat
// here while held. Seeking keys stay down so apps can scrub.
const STEPPING = new Set<MediaKey>(['volumeUp', 'volumeDown', 'brightnessUp', 'brightnessDown', 'illuminationUp', 'illuminationDown'])
const SEEKING = new Set<MediaKey>(['rewind', 'fastForward'])

if (typeof document !== 'undefined') {
  // A finger lift that comes after the page is hidden never arrives.
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'hidden') stopRepeating()
  })
  addEventListener('pagehide', stopRepeating)
}

/** Press a media key; call the returned function when the finger lifts. */
export function pressMedia(key: MediaKey): () => void {
  if (SEEKING.has(key)) {
    media(key, 'down')
    let released = false
    return () => { if (!released) { released = true; media(key, 'up') } }
  }
  media(key, 'click')
  if (!STEPPING.has(key)) return () => {}
  const stop = () => {
    clearTimeout(timer)
    repeating.delete(stop)
  }
  let timer = setTimeout(function step() {
    media(key, 'click')
    timer = setTimeout(step, 110)
  }, 420)
  repeating.add(stop)
  return stop
}

const MAX_TEXT_BYTES = 64 * 1024
const MAX_EDIT_DELETE = 4_096
const textEncoder = new TextEncoder()

export function checkTextLimit(text: string): boolean {
  if (text.length <= MAX_TEXT_BYTES && textEncoder.encode(text).length <= MAX_TEXT_BYTES) return true
  notify('That text is too long to send at once.', 'warning', 'tooLong')
  return false
}

/** Paste clipboard text directly onto the Mac without shortcut conversion. */
export function pasteText(text: string): boolean {
  if (!text) return true
  if (!checkTextLimit(text)) return false
  modifiers.clearLatched()
  return send({ t: 'text', text, mode: 'paste' })
}

/** Returns whether the text went to the Mac. */
export function typeText(text: string, mode: TextMode = settings.textMode): boolean {
  if (!text) return true
  if (!checkTextLimit(text)) return false
  // With a one-shot modifier waiting, a single character becomes a shortcut.
  if (modifiers.pending() && [...text].length === 1 && tapChar(text)) return true
  modifiers.clearLatched()
  return send({ t: 'text', text, mode })
}

/** Returns whether the change went to the Mac. */
export function edit(deleteCount: number, insert: string): boolean {
  if (deleteCount === 0 && !insert) return true
  if (deleteCount > MAX_EDIT_DELETE || !checkTextLimit(insert)) return false
  return send({ t: 'edit', delete: deleteCount, insert })
}

export function releaseAll() {
  stopRepeating()
  heldKeys.clear()
  keyCount.clear()
  buttonCount.clear()
  mediaCount.clear()
  modifiers.reset(false)
  pointer.reset()
  forgetHardwareKeys()
  send({ t: 'release' })
  haptic('medium')
}

export { Key }
