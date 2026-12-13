import { reactive, watch } from 'vue'
import { actionProblem } from './actions'
import type { Action, TextMode } from './protocol'

export type GestureSlot = 'left' | 'right' | 'up' | 'down' | 'tap' | 'pinchIn' | 'pinchOut'
export type GestureMap = Record<GestureSlot, Action | null>

export interface QuickAction {
  label: string
  action: Action
}

export const QUICK_LIMITS = { count: 5, label: 24 }
export const QUICK_KINDS: Action['kind'][] = ['system', 'keys', 'media', 'app', 'shortcut', 'mouse']

function isQuickAction(value: unknown): value is QuickAction {
  if (!value || typeof value !== 'object') return false
  const { label, action } = value as QuickAction
  return typeof label === 'string' && label.length <= QUICK_LIMITS.label
    && !!action && QUICK_KINDS.includes(action.kind) && !actionProblem(action)
}

export interface Settings {
  version: 1
  pointerSpeed: number
  pointerAcceleration: number
  tapToClick: boolean
  twoFingerTapRightClick: boolean
  longPress: 'drag' | 'rightClick' | 'off'
  tapAndDrag: boolean
  dragLock: boolean
  clickButtons: boolean
  showQuickActions: boolean
  quickActions: QuickAction[]
  scrollSpeed: number
  naturalScroll: boolean
  momentum: boolean
  scrollStrip: 'short' | 'long' | 'off'
  scrollStripSide: 'right' | 'left'
  scrollStripWidth: 'normal' | 'wide' | 'wider'
  /** The strip runs along the screen edge instead of inside the trackpad. */
  scrollStripEdge: boolean
  scrollHold: boolean
  pinchToZoom: boolean
  /** Pinching zooms smoothly like a Mac trackpad, or presses ⌘+ and ⌘−. */
  pinchStyle: 'smooth' | 'keys'
  rotateGesture: boolean
  smartZoom: boolean
  threeFingerDrag: boolean
  threeFinger: GestureMap
  fourFinger: GestureMap
  keyboard: 'auto' | 'mac' | 'custom' | 'phone'
  functionRow: 'media' | 'function'
  /** On a phone held upright, the Mac keyboard fills the screen turned on its side. */
  sidewaysKeyboard: boolean
  /** Which way the phone is turned to read it. */
  sidewaysTurn: 'left' | 'right'
  displayControls: 'view' | 'trackpad' | 'keyboard'
  displayQuality: 'auto' | 'battery' | 'sharp' | 'original'
  displaySplit: number
  displayId: string
  displayTapToClick: boolean
  fullscreenTouch: boolean
  keyRepeat: boolean
  textMode: TextMode
  liveTyping: boolean
  simpleTyping: boolean
  /** Deck button size on this device, relative to a phone held upright. */
  deckButtonSize: number
  deckFollowApp: boolean
  haptics: boolean
  /** A tap felt on each key press. */
  keyHaptics: boolean
  theme: 'system' | 'dark' | 'light'
  keepAwake: boolean
  showTouches: boolean
  rememberDevice: boolean
  deviceName: string
  tab: Tab
  deckPage: string
  deckPinned: boolean
}

export type Tab = 'trackpad' | 'keyboard' | 'display' | 'deck' | 'apps' | 'media'

const sys = (name: Extract<Action, { kind: 'system' }>['name']): Action => ({ kind: 'system', name })

export function defaultSettings(): Settings {
  return {
    version: 1,
    pointerSpeed: 1.2,
    pointerAcceleration: 0.6,
    tapToClick: true,
    twoFingerTapRightClick: true,
    longPress: 'drag',
    tapAndDrag: true,
    dragLock: false,
    clickButtons: true,
    showQuickActions: false,
    quickActions: [
      { label: '', action: sys('copy') },
      { label: '', action: sys('paste') },
      { label: '', action: sys('undo') },
      { label: '', action: sys('spotlight') },
    ],
    scrollSpeed: 1,
    naturalScroll: true,
    momentum: true,
    scrollStrip: 'short',
    scrollStripSide: 'right',
    scrollStripWidth: 'normal',
    scrollStripEdge: false,
    scrollHold: true,
    pinchToZoom: true,
    pinchStyle: 'smooth',
    rotateGesture: true,
    smartZoom: false,
    threeFingerDrag: false,
    threeFinger: {
      up: sys('missionControl'),
      down: sys('appExpose'),
      // Swiping left reveals the space to the right, as on a Mac trackpad.
      left: sys('spaceRight'),
      right: sys('spaceLeft'),
      tap: { kind: 'mouse', button: 'middle' },
      pinchIn: null,
      pinchOut: null,
    },
    fourFinger: {
      up: sys('launchpad'),
      down: sys('showDesktop'),
      left: sys('nextTab'),
      right: sys('previousTab'),
      tap: null,
      // As on a Mac trackpad: thumb and three fingers.
      pinchIn: sys('launchpad'),
      pinchOut: sys('showDesktop'),
    },
    keyboard: 'auto',
    functionRow: 'media',
    sidewaysKeyboard: false,
    sidewaysTurn: 'left',
    displayControls: 'trackpad',
    displayQuality: 'auto',
    displaySplit: 0.48,
    displayId: '',
    displayTapToClick: false,
    fullscreenTouch: true,
    keyRepeat: true,
    textMode: 'unicode',
    liveTyping: true,
    simpleTyping: false,
    deckButtonSize: 1,
    deckFollowApp: false,
    haptics: true,
    keyHaptics: true,
    theme: 'system',
    keepAwake: true,
    showTouches: true,
    rememberDevice: true,
    deviceName: '',
    tab: 'trackpad',
    deckPage: '',
    deckPinned: false,
  }
}

const KEY = 'cmdpalm.settings'

/** Smaller would make buttons on a phone narrower than a comfortable tap. */
export const DECK_SIZE = { min: 0.7, max: 1.6 } as const

const clamp = (value: unknown, lo: number, hi: number, fallback: number) =>
  typeof value === 'number' && Number.isFinite(value) ? Math.min(hi, Math.max(lo, value)) : fallback

// A value saved by a newer or older version may no longer be offered.
const CHOICES: Partial<Record<keyof Settings, readonly string[]>> = {
  longPress: ['drag', 'rightClick', 'off'],
  scrollStrip: ['short', 'long', 'off'],
  scrollStripSide: ['right', 'left'],
  scrollStripWidth: ['normal', 'wide', 'wider'],
  pinchStyle: ['smooth', 'keys'],
  keyboard: ['auto', 'mac', 'custom', 'phone'],
  functionRow: ['media', 'function'],
  sidewaysTurn: ['left', 'right'],
  displayControls: ['view', 'trackpad', 'keyboard'],
  displayQuality: ['auto', 'battery', 'sharp', 'original'],
  textMode: ['unicode', 'keystrokes', 'paste'],
  theme: ['system', 'dark', 'light'],
  tab: ['trackpad', 'keyboard', 'display', 'deck', 'apps', 'media'],
}

/** Merge stored values over defaults, dropping anything malformed. */
export function migrate(raw: unknown): Settings {
  const defaults = defaultSettings()
  if (!raw || typeof raw !== 'object') return defaults
  const stored = raw as Partial<Record<keyof Settings, unknown>>
  const out: Settings = { ...defaults }
  for (const key of Object.keys(defaults) as (keyof Settings)[]) {
    const value = stored[key]
    const fallback = defaults[key]
    if (value === undefined || typeof value !== typeof fallback) continue
    if (CHOICES[key] && !CHOICES[key].includes(value as string)) continue
    if (key === 'quickActions') {
      if (Array.isArray(value)) {
        const buttons = value.slice(0, QUICK_LIMITS.count).filter(isQuickAction)
        if (buttons.length) out.quickActions = buttons.map(({ label, action }) => ({ label, action }))
      }
      continue
    }
    if (fallback !== null && typeof fallback === 'object') {
      // Gesture maps: keep known slots only.
      if (value === null) continue
      const map = { ...(fallback as GestureMap) }
      for (const slot of Object.keys(map) as GestureSlot[]) {
        const action = (value as Record<string, unknown>)[slot]
        if (action === null || (action && typeof action === 'object' && 'kind' in action)) map[slot] = action as Action | null
      }
      ;(out as unknown as Record<string, unknown>)[key] = map
    } else {
      ;(out as unknown as Record<string, unknown>)[key] = value
    }
  }
  out.pointerSpeed = clamp(out.pointerSpeed, 0.2, 4, defaults.pointerSpeed)
  out.pointerAcceleration = clamp(out.pointerAcceleration, 0, 1, defaults.pointerAcceleration)
  out.scrollSpeed = clamp(out.scrollSpeed, 0.2, 4, defaults.scrollSpeed)
  out.deckButtonSize = clamp(out.deckButtonSize, DECK_SIZE.min, DECK_SIZE.max, defaults.deckButtonSize)
  out.displaySplit = clamp(out.displaySplit, 0.3, 0.7, defaults.displaySplit)
  // Up to 0.3.0, one setting held both the side and whether the strip showed.
  const legacy = (raw as { scrollRail?: unknown }).scrollRail
  if (stored.scrollStrip === undefined && legacy === 'off') out.scrollStrip = 'off'
  if (stored.scrollStripSide === undefined && legacy === 'left') out.scrollStripSide = 'left'
  return out
}

function load(): Settings {
  try {
    return migrate(JSON.parse(localStorage.getItem(KEY) ?? 'null'))
  } catch {
    return defaultSettings()
  }
}

export const settings = reactive<Settings>(load())

let saveTimer: ReturnType<typeof setTimeout> | undefined
function store() {
  clearTimeout(saveTimer)
  saveTimer = undefined
  try {
    localStorage.setItem(KEY, JSON.stringify(settings))
  } catch {
    // Private browsing or full storage: settings last for this session.
  }
}
watch(
  settings,
  () => {
    clearTimeout(saveTimer)
    saveTimer = setTimeout(store, 150)
  },
  { deep: true },
)
if (typeof document !== 'undefined') {
  // A hidden page can be closed before the delay runs out.
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'hidden' && saveTimer !== undefined) store()
  })
}

export function resetSettings(section?: (keyof Settings)[]) {
  const defaults = defaultSettings()
  const keys = section ?? (Object.keys(defaults) as (keyof Settings)[])
  for (const key of keys) {
    if (key === 'deviceName' || key === 'tab' || key === 'deckPage') continue
    ;(settings as unknown as Record<string, unknown>)[key] = structuredClone(defaults[key])
  }
}
