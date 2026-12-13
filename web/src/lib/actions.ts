import { comboLabel, type LabelMap } from './keys'
import type { Action, AppOp, MediaKey, MouseButton, SystemAction } from './protocol'

export interface Meta {
  label: string
  symbol: string
  group: string
}

export const SYSTEM: Record<SystemAction, Meta> = {
  missionControl: { label: 'Mission Control', symbol: 'layout-grid', group: 'Windows & Spaces' },
  appExpose: { label: 'App Windows', symbol: 'app-window', group: 'Windows & Spaces' },
  showDesktop: { label: 'Show Desktop', symbol: 'monitor', group: 'Windows & Spaces' },
  launchpad: { label: 'Apps', symbol: 'grid-2x2', group: 'Windows & Spaces' },
  spaceLeft: { label: 'Space Left', symbol: 'arrow-left-to-line', group: 'Windows & Spaces' },
  spaceRight: { label: 'Space Right', symbol: 'arrow-right-to-line', group: 'Windows & Spaces' },
  appSwitcher: { label: 'Previous App', symbol: 'repeat', group: 'Windows & Spaces' },
  fullscreen: { label: 'Full Screen', symbol: 'maximize', group: 'Windows & Spaces' },
  minimize: { label: 'Minimize', symbol: 'minimize', group: 'Windows & Spaces' },
  closeWindow: { label: 'Close Window', symbol: 'x', group: 'Windows & Spaces' },
  hideApp: { label: 'Hide App', symbol: 'eye-off', group: 'Windows & Spaces' },
  quitApp: { label: 'Quit App', symbol: 'power', group: 'Windows & Spaces' },
  spotlight: { label: 'Spotlight', symbol: 'search', group: 'System' },
  findPointer: { label: 'Find My Pointer', symbol: 'locate', group: 'System' },
  lookUp: { label: 'Look Up', symbol: 'book-open', group: 'System' },
  emojiPicker: { label: 'Emoji & Symbols', symbol: 'smile', group: 'System' },
  screenshot: { label: 'Screenshot', symbol: 'camera', group: 'System' },
  screenshotArea: { label: 'Screenshot Area', symbol: 'scan', group: 'System' },
  screenshotTool: { label: 'Screenshot Tool', symbol: 'aperture', group: 'System' },
  forceQuit: { label: 'Force Quit', symbol: 'octagon-x', group: 'System' },
  lockScreen: { label: 'Lock Screen', symbol: 'lock', group: 'System' },
  sleepDisplay: { label: 'Display Off', symbol: 'monitor-off', group: 'System' },
  sleep: { label: 'Sleep', symbol: 'moon', group: 'System' },
  undo: { label: 'Undo', symbol: 'undo', group: 'Editing' },
  redo: { label: 'Redo', symbol: 'redo', group: 'Editing' },
  copy: { label: 'Copy', symbol: 'copy', group: 'Editing' },
  cut: { label: 'Cut', symbol: 'scissors', group: 'Editing' },
  paste: { label: 'Paste', symbol: 'clipboard', group: 'Editing' },
  selectAll: { label: 'Select All', symbol: 'text-select', group: 'Editing' },
  find: { label: 'Find', symbol: 'search', group: 'Editing' },
  newTab: { label: 'New Tab', symbol: 'plus', group: 'Browsing' },
  closeTab: { label: 'Close Tab', symbol: 'x', group: 'Browsing' },
  nextTab: { label: 'Next Tab', symbol: 'chevron-right', group: 'Browsing' },
  previousTab: { label: 'Previous Tab', symbol: 'chevron-left', group: 'Browsing' },
  back: { label: 'Back', symbol: 'arrow-left', group: 'Browsing' },
  forward: { label: 'Forward', symbol: 'arrow-right', group: 'Browsing' },
  reload: { label: 'Reload', symbol: 'rotate-cw', group: 'Browsing' },
  zoomIn: { label: 'Zoom In', symbol: 'zoom-in', group: 'Browsing' },
  zoomOut: { label: 'Zoom Out', symbol: 'zoom-out', group: 'Browsing' },
  actualSize: { label: 'Actual Size', symbol: 'scan-search', group: 'Browsing' },
}

export const MEDIA: Record<MediaKey, Meta> = {
  playPause: { label: 'Play / Pause', symbol: 'play-pause', group: 'Media' },
  next: { label: 'Next Track', symbol: 'skip-forward', group: 'Media' },
  previous: { label: 'Previous Track', symbol: 'skip-back', group: 'Media' },
  fastForward: { label: 'Fast Forward', symbol: 'fast-forward', group: 'Media' },
  rewind: { label: 'Rewind', symbol: 'rewind', group: 'Media' },
  volumeUp: { label: 'Volume Up', symbol: 'volume-2', group: 'Sound & Display' },
  volumeDown: { label: 'Volume Down', symbol: 'volume-1', group: 'Sound & Display' },
  mute: { label: 'Mute', symbol: 'volume-x', group: 'Sound & Display' },
  brightnessUp: { label: 'Brightness Up', symbol: 'sun', group: 'Sound & Display' },
  brightnessDown: { label: 'Brightness Down', symbol: 'sun-dim', group: 'Sound & Display' },
  illuminationUp: { label: 'Backlight Up', symbol: 'lightbulb', group: 'Sound & Display' },
  illuminationDown: { label: 'Backlight Down', symbol: 'lightbulb-off', group: 'Sound & Display' },
  illuminationToggle: { label: 'Backlight On/Off', symbol: 'lightbulb', group: 'Sound & Display' },
}

export const ACTION_KINDS: { kind: Action['kind']; label: string; symbol: string }[] = [
  { kind: 'keys', label: 'Keyboard shortcut', symbol: 'command' },
  { kind: 'system', label: 'Mac action', symbol: 'laptop' },
  { kind: 'media', label: 'Media & sound', symbol: 'music' },
  { kind: 'app', label: 'Open app', symbol: 'app-window' },
  { kind: 'text', label: 'Type text', symbol: 'type' },
  { kind: 'url', label: 'Open link', symbol: 'link' },
  { kind: 'shortcut', label: 'Run Shortcut', symbol: 'workflow' },
  { kind: 'mouse', label: 'Mouse click', symbol: 'mouse-pointer-click' },
  { kind: 'sequence', label: 'Sequence', symbol: 'list-ordered' },
  { kind: 'delay', label: 'Wait', symbol: 'timer' },
  { kind: 'shell', label: 'Shell command', symbol: 'square-terminal' },
]

export function defaultAction(kind: Action['kind']): Action {
  switch (kind) {
    case 'keys':
      return { kind: 'keys', code: 0x08, mods: 1, char: 'c' }
    case 'system':
      return { kind: 'system', name: 'missionControl' }
    case 'media':
      return { kind: 'media', key: 'playPause' }
    case 'app':
      return { kind: 'app', id: '', op: 'toggle' }
    case 'text':
      return { kind: 'text', text: '', enter: false }
    case 'url':
      return { kind: 'url', url: 'https://' }
    case 'shortcut':
      return { kind: 'shortcut', name: '' }
    case 'mouse':
      return { kind: 'mouse', button: 'left', clicks: 1 }
    case 'sequence':
      return { kind: 'sequence', steps: [] }
    case 'delay':
      return { kind: 'delay', ms: 250 }
    case 'shell':
      return { kind: 'shell', command: '' }
  }
}

/** Own-property lookup, so a deck can't name `constructor` or `valueOf`. */
const own = <T>(map: Record<string, T>, key: string): T | undefined => (Object.hasOwn(map, key) ? map[key] : undefined)

const APP_OPS: Record<AppOp, string> = { open: 'Open', toggle: 'Show or hide', hide: 'Hide', quit: 'Quit' }
const CLICKS: Record<MouseButton, string> = { left: 'click', right: 'right-click', middle: 'middle click', back: 'back click', forward: 'forward click' }

/** "Click", "Right-click", "Double-click", "Double right-click"… */
function mouseLabel(button: MouseButton, clicks: number): string {
  const name = own(CLICKS, button) ?? `${button} click`
  if (clicks <= 1) return name[0]!.toUpperCase() + name.slice(1)
  return `${clicks === 2 ? 'Double' : 'Triple'}${button === 'left' ? '-' : ' '}${name}`
}

export function describe(action: Action | null, labels: LabelMap, apps?: Map<string, string>, style: 'full' | 'short' = 'full'): string {
  if (!action) return 'Nothing'
  switch (action.kind) {
    case 'keys':
      return comboLabel(action.code, action.mods, labels)
    case 'system':
      return own(SYSTEM, action.name)?.label ?? action.name
    case 'media':
      return own(MEDIA, action.key)?.label ?? action.key
    case 'app': {
      const name = apps?.get(action.id) ?? (action.id.split('.').pop() || 'app')
      if (style === 'short' && action.op !== 'quit' && action.op !== 'hide') return name
      return `${own(APP_OPS, action.op ?? 'toggle') ?? 'Show or hide'} ${name}`
    }
    case 'text':
      return action.text ? `Type “${action.text.length > 18 ? `${action.text.slice(0, 18)}…` : action.text}”` : 'Type text'
    case 'url':
      return action.url.replace(/^https?:\/\//, '')
    case 'shortcut':
      if (style === 'short' && action.name) return action.name
      return action.name ? `Shortcut “${action.name}”` : 'Run Shortcut'
    case 'mouse':
      return mouseLabel(action.button, action.clicks ?? 1)
    case 'sequence':
      return `${action.steps.length} step${action.steps.length === 1 ? '' : 's'}`
    case 'delay':
      return `Wait ${action.ms} ms`
    case 'shell':
      return action.command ? `$ ${action.command}` : 'Shell command'
  }
}

export function actionSymbol(action: Action): string {
  switch (action.kind) {
    case 'system':
      return own(SYSTEM, action.name)?.symbol ?? 'laptop'
    case 'media':
      return own(MEDIA, action.key)?.symbol ?? 'music'
    default:
      return ACTION_KINDS.find((k) => k.kind === action.kind)?.symbol ?? 'zap'
  }
}

// Shared by Deck, gestures and device settings. Keep validation independent
// of the live connection so it also works when loading local preferences.
export const ACTION_LIMITS = { text: 4096, name: 512, steps: 64, depth: 3, delayMs: 10_000 }
const encoder = new TextEncoder()
const tooLong = (text: string, limit = ACTION_LIMITS.text) => encoder.encode(text).length > limit

/** Returns a problem with the action, or '' when it can be saved. */
export function actionProblem(action: Action, depth = 0): string {
  if (!action || typeof action !== 'object') return 'Choose an action.'
  switch (action.kind) {
    case 'keys':
      if (!Number.isInteger(action.code) || action.code < 0 || action.code > 0xff) return 'Pick a key.'
      if (action.char !== undefined && (typeof action.char !== 'string' || tooLong(action.char, 16))) return 'Choose a valid shortcut character.'
      return !Number.isInteger(action.mods) || action.mods < 0 || action.mods > 0xffff || (action.mods & ~0x1f) !== 0 ? 'Choose valid modifiers.' : ''
    case 'text':
      if (typeof action.text !== 'string' || !action.text) return 'Enter the text to type.'
      if (action.enter !== undefined && typeof action.enter !== 'boolean') return 'Choose whether to press Return.'
      return tooLong(action.text) ? 'The text is too long.' : ''
    case 'shell':
      if (typeof action.command !== 'string' || !action.command.trim()) return 'Enter a command.'
      return tooLong(action.command) ? 'The command is too long.' : ''
    case 'url':
      if (typeof action.url !== 'string') return 'Enter a full link.'
      if (tooLong(action.url)) return 'The link is too long.'
      return /^[a-z][\w+.-]*:\S+/i.test(action.url.trim()) ? '' : 'Enter a full link, like https://example.com.'
    case 'app':
      return typeof action.id === 'string' && action.id && !tooLong(action.id, ACTION_LIMITS.name) && (action.op === undefined || ['open', 'toggle', 'hide', 'quit'].includes(action.op)) ? '' : 'Choose an app.'
    case 'shortcut':
      if (typeof action.name !== 'string' || !action.name.trim()) return 'Enter the name of a shortcut from the Shortcuts app.'
      return tooLong(action.name, ACTION_LIMITS.name) ? 'The shortcut name is too long.' : ''
    case 'delay':
      return Number.isInteger(action.ms) && action.ms >= 0 && action.ms <= ACTION_LIMITS.delayMs ? '' : 'Waits are limited to 10 seconds.'
    case 'mouse':
      return ['left', 'right', 'middle', 'back', 'forward'].includes(action.button) && Number.isInteger(action.clicks ?? 1) && (action.clicks ?? 1) >= 1 && (action.clicks ?? 1) <= 3 ? '' : 'Use one to three clicks and a mouse button.'
    case 'sequence': {
      if (!Array.isArray(action.steps)) return 'Add at least one step.'
      if (depth >= ACTION_LIMITS.depth - 1 && action.steps.some((s) => s?.kind === 'sequence')) return 'Sequences can only be nested a few levels deep.'
      if (action.steps.length === 0) return 'Add at least one step.'
      if (action.steps.length > ACTION_LIMITS.steps) return `Sequences are limited to ${ACTION_LIMITS.steps} steps.`
      for (const [i, step] of action.steps.entries()) {
        const problem = actionProblem(step, depth + 1)
        if (problem) return `Step ${i + 1}: ${problem}`
      }
      return ''
    }
    case 'media':
      return typeof action.key === 'string' && Object.hasOwn(MEDIA, action.key) ? '' : 'Choose a media key.'
    case 'system':
      return typeof action.name === 'string' && Object.hasOwn(SYSTEM, action.name) ? '' : 'Choose a Mac action.'
    default:
      return 'Choose an action supported by this version of CmdPalm.'
  }
}
