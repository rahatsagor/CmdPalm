import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'

class FakeSocket {
  static readonly CONNECTING = 0
  static readonly OPEN = 1
  static readonly CLOSING = 2
  static readonly CLOSED = 3
  static all: FakeSocket[] = []

  readyState = FakeSocket.CONNECTING
  binaryType = ''
  bufferedAmount = 0
  sent: Record<string, unknown>[] = []
  onopen: (() => void) | null = null
  onclose: (() => void) | null = null
  onmessage: ((event: { data: unknown }) => void) | null = null
  onerror: (() => void) | null = null

  constructor(readonly url: string) {
    FakeSocket.all.push(this)
  }
  send(data: unknown) {
    if (typeof data === 'string') this.sent.push(JSON.parse(data))
  }
  close() {
    this.readyState = FakeSocket.CLOSED
  }
  open() {
    this.readyState = FakeSocket.OPEN
    this.onopen?.()
  }
  receive(message: object) {
    this.onmessage?.({ data: JSON.stringify(message) })
  }
}

const welcome = {
  t: 'welcome',
  v: 1,
  host: { name: 'Mac', version: '1.0', os: 'macOS' },
  sessionKey: 'k',
  features: { voice: false, shell: false, secure: false, permission: true },
  deck: { version: 1, pages: [] },
  paused: false,
}

const NOW = 1_750_000_000_000

let conn: typeof import('../src/lib/connection')
let prefs: typeof import('../src/lib/settings')
let boards: typeof import('../src/lib/customKeyboards')
let sync: typeof import('../src/lib/settingsSync')

async function load() {
  vi.resetModules()
  conn = await import('../src/lib/connection')
  prefs = await import('../src/lib/settings')
  boards = await import('../src/lib/customKeyboards')
  sync = await import('../src/lib/settingsSync')
  sync.installSettingsSync()
}

function connect(extra: object = {}) {
  conn.connect()
  const socket = FakeSocket.all.at(-1)!
  socket.open()
  socket.receive({ ...welcome, ...extra })
  return socket
}

const saves = (socket: FakeSocket) => socket.sent.filter((m) => m.t === 'settingsSave')

/** Let the change watchers run, then wait out the save delay. */
async function settle(ms = sync.SAVE_DELAY_MS + 100) {
  await nextTick()
  vi.advanceTimersByTime(ms)
}

beforeEach(async () => {
  vi.useFakeTimers()
  vi.setSystemTime(NOW)
  vi.stubGlobal('WebSocket', FakeSocket)
  FakeSocket.all = []
  localStorage.clear()
  localStorage.setItem('cmdpalm.token', 'saved')
  await load()
})

afterEach(() => {
  conn.disconnect(false)
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('synced payload', () => {
  it('leaves out device-local settings and the active keyboard', () => {
    prefs.settings.deviceName = 'Kitchen iPad'
    prefs.settings.rememberDevice = false
    prefs.settings.tab = 'deck'
    prefs.settings.deckPage = 'p-1'
    prefs.settings.theme = 'light'
    const payload = JSON.parse(JSON.stringify(sync.buildPayload())) as { settings: Record<string, unknown>; keyboards: unknown[] }
    for (const key of sync.UNSYNCED) expect(payload.settings).not.toHaveProperty(key)
    expect(payload.settings.theme).toBe('light')
    expect(payload.settings.threeFinger).toBeTruthy()
    expect(payload).not.toHaveProperty('active')
    expect(payload.keyboards).toHaveLength(boards.keyboards.boards.length)
  })

  it('does not save when only device-local state changes', async () => {
    const socket = connect()
    prefs.settings.tab = 'media'
    prefs.settings.deviceName = 'Desk'
    boards.keyboards.active = boards.keyboards.boards.at(-1)!.id
    await settle()
    expect(saves(socket)).toHaveLength(0)
  })

  it('sends nothing when nothing was customized and the Mac has nothing', async () => {
    const socket = connect()
    await settle(10_000)
    expect(saves(socket)).toHaveLength(0)
  })
})

describe('reconciling with the Mac', () => {
  it('applies a newer copy from the Mac without echoing it back', async () => {
    const remoteBoard = { id: 'r', name: 'Remote', cols: 3, rows: 2, trackpad: false, keys: [] }
    const socket = connect({
      settings: {
        settings: { version: 1, settings: { theme: 'light', pointerSpeed: 2, deviceName: 'Other', tab: 'apps' }, keyboards: [remoteBoard] },
        updatedAt: NOW - 1000,
      },
    })
    expect(prefs.settings.theme).toBe('light')
    expect(prefs.settings.pointerSpeed).toBe(2)
    expect(prefs.settings.deviceName).toBe('')
    expect(prefs.settings.tab).toBe('trackpad')
    expect(boards.keyboards.boards.map((b) => b.name)).toEqual(['Remote'])
    expect(boards.keyboards.active).toBe('r')
    await settle(10_000)
    expect(saves(socket)).toHaveLength(0)
  })

  it('keeps newer local settings and pushes them over an older copy', async () => {
    prefs.settings.theme = 'dark'
    await settle()
    const socket = connect({ settings: { settings: { version: 1, settings: { theme: 'light' }, keyboards: [] }, updatedAt: NOW - 60_000 } })
    expect(prefs.settings.theme).toBe('dark')
    const sent = saves(socket)
    expect(sent).toHaveLength(1)
    expect(sent[0]!.updatedAt).toBe(NOW)
    expect((sent[0]!.settings as { settings: { theme: string } }).settings.theme).toBe('dark')
  })

  it('pushes a change made while offline once reconnected', async () => {
    prefs.settings.haptics = false
    await settle()
    expect(FakeSocket.all).toHaveLength(0)
    const socket = connect()
    expect(saves(socket)).toHaveLength(1)
  })

  it('skips the save for a device the Mac does not remember', async () => {
    localStorage.removeItem('cmdpalm.token')
    prefs.settings.haptics = false
    await settle()
    conn.connect({ method: 'pin', pin: '123456' })
    const socket = FakeSocket.all.at(-1)!
    socket.open()
    socket.receive(welcome)
    expect(saves(socket)).toHaveLength(0)
  })
})

describe('when the Mac could not open its copy', () => {
  const copy = (theme: string, updatedAt: number) => ({ settings: { version: 1, settings: { theme }, keyboards: [] }, updatedAt })
  const refuse = (socket: FakeSocket) => socket.receive({ t: 'notice', level: 'error', code: 'settings', message: 'Not now.' })

  /** A phone that last changed its settings a minute ago, connected again. */
  async function reconnected() {
    prefs.settings.theme = 'light'
    await settle()
    vi.setSystemTime(NOW + 60_000)
    return connect()
  }

  it('takes the newer copy once it arrives and stops sending the older one', async () => {
    const socket = await reconnected()
    expect(saves(socket)).toHaveLength(1)
    refuse(socket)
    await settle()
    expect(saves(socket)).toHaveLength(2)
    refuse(socket)
    socket.receive({ t: 'settingsRestored', ...copy('dark', NOW + 30_000) })
    expect(prefs.settings.theme).toBe('dark')
    // Longer than any retry, on a Mac that keeps answering.
    for (let second = 0; second < 90; second++) {
      vi.advanceTimersByTime(1000)
      socket.receive({ t: 'pong', id: 0 })
    }
    expect(saves(socket)).toHaveLength(2)

    prefs.settings.pointerSpeed = 2
    await settle()
    const saved = saves(socket).at(-1) as { updatedAt: number; settings: { settings: { theme: string; pointerSpeed: number } } }
    expect(saved.updatedAt).toBeGreaterThan(NOW + 30_000)
    expect(saved.settings.settings).toMatchObject({ theme: 'dark', pointerSpeed: 2 })
  })

  it('keeps an edit that is newer than the copy and sends it back', async () => {
    const socket = await reconnected()
    refuse(socket)
    prefs.settings.theme = 'dark'
    await nextTick()
    // Still waiting out the save delay when the Mac's copy arrives.
    socket.receive({ t: 'settingsRestored', ...copy('system', NOW + 30_000) })
    expect(prefs.settings.theme).toBe('dark')
    expect(saves(socket).at(-1)).toMatchObject({ settings: { settings: { theme: 'dark' } }, updatedAt: NOW + 60_000 })
  })

  it('sends a saved newer edit back at once instead of waiting to retry', async () => {
    const socket = await reconnected()
    prefs.settings.theme = 'dark'
    await settle()
    refuse(socket)
    const before = saves(socket).length
    socket.receive({ t: 'settingsRestored', ...copy('system', NOW + 30_000) })
    expect(prefs.settings.theme).toBe('dark')
    expect(saves(socket)).toHaveLength(before + 1)
    expect(saves(socket).at(-1)).toMatchObject({ settings: { settings: { theme: 'dark' } } })
  })

  it('takes the copy on a phone that never changed anything', async () => {
    const socket = connect()
    socket.receive({ t: 'settingsRestored', ...copy('light', 5) })
    expect(prefs.settings.theme).toBe('light')
    await settle()
    expect(saves(socket)).toHaveLength(0)
  })

  it('ignores a repeated or malformed copy', async () => {
    const socket = await reconnected()
    for (const bad of [{}, { settings: [], updatedAt: NOW * 2 }, { settings: { version: 1 }, updatedAt: 'soon' }]) {
      socket.receive({ t: 'settingsRestored', ...bad })
    }
    expect(prefs.settings.theme).toBe('light')
    for (let i = 0; i < 2; i++) socket.receive({ t: 'settingsRestored', ...copy('dark', NOW + 30_000) })
    expect(prefs.settings.theme).toBe('dark')
    await settle()
    expect(saves(socket)).toHaveLength(1)
  })
})

describe('saving changes', () => {
  it('coalesces rapid changes into one save', async () => {
    const socket = connect()
    for (let i = 1; i <= 5; i++) {
      prefs.settings.pointerSpeed = 1 + i / 10
      await nextTick()
      vi.advanceTimersByTime(300)
    }
    expect(saves(socket)).toHaveLength(0)
    vi.advanceTimersByTime(sync.SAVE_DELAY_MS)
    const sent = saves(socket)
    expect(sent).toHaveLength(1)
    expect((sent[0]!.settings as { settings: { pointerSpeed: number } }).settings.pointerSpeed).toBe(1.5)
  })

  it('saves custom keyboard edits', async () => {
    const socket = connect()
    boards.keyboards.boards[0]!.name = 'Slides'
    await settle()
    expect(saves(socket)).toHaveLength(1)
  })
})

describe('untrusted settings', () => {
  it('cleans invalid values from the Mac', () => {
    connect({
      settings: {
        settings: {
          version: 1,
          settings: {
            pointerSpeed: 99,
            theme: 'sepia',
            haptics: 'yes',
            threeFinger: { up: { kind: 'text' }, down: { kind: 'bogus' }, left: null, tap: 'x', right: { kind: 'system', name: 'lockScreen' } },
            fourFinger: [1, 2],
          },
          keyboards: [{ cols: 99 }, 'junk'],
        },
        updatedAt: NOW - 10,
      },
    })
    const defaults = prefs.defaultSettings()
    expect(prefs.settings.pointerSpeed).toBe(4)
    expect(prefs.settings.theme).toBe('system')
    expect(prefs.settings.haptics).toBe(true)
    expect(prefs.settings.threeFinger.up).toEqual(defaults.threeFinger.up)
    expect(prefs.settings.threeFinger.down).toEqual(defaults.threeFinger.down)
    expect(prefs.settings.threeFinger.left).toBeNull()
    expect(prefs.settings.threeFinger.tap).toEqual(defaults.threeFinger.tap)
    expect(prefs.settings.threeFinger.right).toEqual({ kind: 'system', name: 'lockScreen' })
    expect(prefs.settings.fourFinger).toEqual(defaults.fourFinger)
    expect(boards.keyboards.boards.length).toBeGreaterThan(0)
    expect(boards.keyboards.boards.some((b) => b.id === boards.keyboards.active)).toBe(true)
  })

  it('ignores a malformed saved copy', () => {
    prefs.settings.theme = 'dark'
    connect({ settings: { settings: 'nope', updatedAt: 'later' } })
    expect(prefs.settings.theme).toBe('dark')
  })
})

describe('copying from another device', () => {
  const source = { id: 'd2', name: 'Studio iPad', model: 'iPad', updatedAt: NOW - 3_600_000 }
  async function preview(socket: FakeSocket, settings: object = { theme: 'light' }, keyboards: object[] = []) {
    const done = sync.requestCopy(source)
    const request = socket.sent.at(-1)!
    socket.receive({ t: 'settings', id: request.id, settings: { version: 1, settings, keyboards }, updatedAt: source.updatedAt })
    return (await done)!
  }

  it('lists devices and previews a copy without changing this device', async () => {
    const socket = connect()
    sync.listDevices()
    expect(socket.sent.at(-1)).toEqual({ t: 'settingsList' })
    socket.receive({
      t: 'settingsList',
      devices: [source, { id: 3 }],
    })
    expect(sync.copier.devices).toHaveLength(1)

    const before = JSON.stringify(sync.buildPayload())
    const result = await preview(socket)
    expect(socket.sent.at(-1)).toMatchObject({ t: 'settingsCopy', from: 'd2', id: expect.any(Number) })
    expect(result.settings).toEqual({ theme: 'light' })
    expect(result.keyboards).toEqual([])
    expect(JSON.stringify(sync.buildPayload())).toBe(before)
    expect(saves(socket)).toHaveLength(0)
  })

  it('copies the ordered Quick Actions separately from the rest of the trackpad settings', async () => {
    const socket = connect()
    const quickActions = [
      { label: 'Finder', action: { kind: 'app', id: 'com.apple.finder', op: 'open' } },
      { label: '', action: { kind: 'system', name: 'findPointer' } },
    ]
    const result = await preview(socket, { showQuickActions: true, quickActions, pointerSpeed: 4 })
    expect(prefs.settings.showQuickActions).toBe(false)
    expect(sync.copyFrom(result, { categories: ['quickActions'], keyboards: [] })).toBe(true)
    expect(prefs.settings.quickActions).toEqual(quickActions)
    expect(prefs.settings.pointerSpeed).toBe(prefs.defaultSettings().pointerSpeed)
    expect(saves(socket)[0]).toMatchObject({ settings: { settings: { quickActions, showQuickActions: true } } })
  })

  it('copies the fullscreen touch preference without changing how the smaller preview behaves', async () => {
    const socket = connect()
    prefs.settings.displayTapToClick = true
    const result = await preview(socket, { fullscreenTouch: false })
    expect(sync.copyFrom(result, { categories: ['display'], keyboards: [] })).toBe(true)
    expect(prefs.settings.fullscreenTouch).toBe(false)
    expect(prefs.settings.displayTapToClick).toBe(true)
    expect(saves(socket).at(-1)).toMatchObject({ settings: { settings: { fullscreenTouch: false } } })
  })

  it('copies only checked settings, keeps newer missing preferences and saves as this device’s own', async () => {
    const socket = connect()
    prefs.settings.keepAwake = false
    prefs.settings.pointerSpeed = 3
    prefs.settings.deviceName = 'My Phone'
    prefs.settings.tab = 'keyboard'
    const result = await preview(socket, { theme: 'light', pointerSpeed: 1, deviceName: 'Remote', tab: 'deck' })
    expect(sync.copyFrom(result, { categories: ['appearance'], keyboards: [] })).toBe(true)
    expect(prefs.settings.theme).toBe('light')
    expect(prefs.settings.keepAwake).toBe(false)
    expect(prefs.settings.pointerSpeed).toBe(3)
    expect(prefs.settings.deviceName).toBe('My Phone')
    expect(prefs.settings.tab).toBe('keyboard')
    const sent = saves(socket)
    expect(sent).toHaveLength(1)
    expect(Number(sent[0]!.updatedAt)).toBeGreaterThanOrEqual(NOW)
  })

  it('adds or updates only selected keyboards without deleting, moving or selecting other ones', async () => {
    const socket = connect()
    const [first, second] = boards.keyboards.boards
    boards.keyboards.active = second!.id
    const originalIds = boards.keyboards.boards.map((board) => board.id)
    const added = { ...boards.blankBoard(), id: 'new', name: 'New keyboard' }
    const skipped = { ...boards.blankBoard(), id: 'skip', name: 'Not selected' }
    const result = await preview(socket, { theme: 'light' }, [{ ...first!, name: 'Updated' }, added, skipped])
    expect(sync.copyFrom(result, { categories: [], keyboards: [first!.id, added.id] })).toBe(true)
    expect(boards.keyboards.boards.map((board) => board.id)).toEqual([...originalIds, added.id])
    expect(boards.keyboards.boards[0]!.name).toBe('Updated')
    expect(boards.keyboards.active).toBe(second!.id)
    expect(prefs.settings.theme).toBe('system')
    expect(sync.copyFrom(result, { categories: [], keyboards: [added.id] })).toBe(true)
    expect(boards.keyboards.boards.filter((board) => board.id === added.id)).toHaveLength(1)
  })

  it('does nothing for an empty selection, and does not invent presets from an empty source', async () => {
    const socket = connect()
    const result = await preview(socket, {}, [{ bad: 'board' }])
    const before = JSON.stringify(sync.buildPayload())
    expect(result.keyboards).toEqual([])
    expect(sync.copyFrom(result, { categories: [], keyboards: [] })).toBe(false)
    expect(JSON.stringify(sync.buildPayload())).toBe(before)
    expect(saves(socket)).toHaveLength(0)
  })

  it('rejects an over-capacity selection before changing any settings or keyboards', async () => {
    const socket = connect()
    boards.keyboards.boards = Array.from({ length: boards.LIMITS.boards }, () => boards.blankBoard())
    const result = await preview(socket, { theme: 'light' }, [{ ...boards.blankBoard(), id: 'extra' }])
    const before = JSON.stringify(sync.buildPayload())
    expect(sync.copyFrom(result, { categories: ['appearance'], keyboards: ['extra'] })).toBe(false)
    expect(JSON.stringify(sync.buildPayload())).toBe(before)
    expect(saves(socket)).toHaveLength(0)
    // Updating an existing keyboard still works at capacity.
    const current = boards.keyboards.boards[0]!
    const update = await preview(socket, {}, [{ ...current, name: 'Updated' }])
    expect(sync.copyFrom(update, { categories: [], keyboards: [current.id] })).toBe(true)
    expect(boards.keyboards.boards).toHaveLength(boards.LIMITS.boards)
  })

  it('rejects a selection too large for backup without partially applying preferences', async () => {
    const socket = connect()
    const result = await preview(socket, { theme: 'light' })
    // The preview normally contains validated data; simulate a size limit
    // exceeded by a newer payload before applying anything locally.
    result.settings.threeFinger = { ...prefs.settings.threeFinger, tap: { kind: 'text', text: 'x'.repeat(sync.MAX_BYTES) } }
    const before = JSON.stringify(sync.buildPayload())
    expect(sync.copyFrom(result, { categories: ['appearance', 'gestures'], keyboards: [] })).toBe(false)
    expect(JSON.stringify(sync.buildPayload())).toBe(before)
  })

  it('ignores delayed responses for a timed-out or cancelled request', async () => {
    const socket = connect()
    const old = sync.requestCopy(source)
    const oldId = socket.sent.at(-1)!.id
    vi.advanceTimersByTime(8_100)
    expect(await old).toBeNull()
    // Reconnect after the unanswered heartbeat in the fake connection.
    const next = connect()
    const current = sync.requestCopy({ ...source, id: 'other' })
    const currentId = next.sent.at(-1)!.id
    next.receive({ t: 'settings', id: oldId, settings: { version: 1, settings: { theme: 'light' } }, updatedAt: 1 })
    expect(sync.copier.copying).toBe('other')
    next.receive({ t: 'settings', id: currentId, settings: { version: 1, settings: { theme: 'dark' } }, updatedAt: 1 })
    expect((await current)?.settings.theme).toBe('dark')
    const cancelled = sync.requestCopy(source)
    sync.cancelCopy()
    expect(await cancelled).toBeNull()
    expect(prefs.settings.theme).toBe('system')
  })

  it('gives up when the device is gone', async () => {
    const socket = connect()
    const done = sync.requestCopy({ id: 'gone', name: 'Old phone', model: 'iPhone', updatedAt: 1 })
    socket.receive({ t: 'notice', level: 'warning', code: 'settings', message: 'Those settings are no longer on this Mac.' })
    expect(await done).toBeNull()
    expect(sync.copier.copying).toBe('')
  })

  it('assigns every synced preference to exactly one copy section', () => {
    const keys = sync.COPY_CATEGORIES.flatMap((category) => [...category.keys])
    expect(new Set(keys).size).toBe(keys.length)
    expect([...keys].sort()).toEqual(Object.keys(sync.buildPayload().settings).sort())
    const byId = Object.fromEntries(sync.COPY_CATEGORIES.map((category) => [category.id, [...category.keys]]))
    expect(byId.trackpad).toContain('showTouches')
    expect(byId.appearance).not.toContain('showTouches')
    expect(keys).not.toContain('showAdvanced')
    expect(sync.buildPayload().settings).not.toHaveProperty('showAdvanced')
  })

  it('ignores removed legacy showAdvanced preferences when syncing or copying settings', async () => {
    const socket = connect()
    const preview = sync.requestCopy({ id: 'old', name: 'Old iPad', model: 'iPad', updatedAt: NOW - 1000 })
    const request = socket.sent.at(-1)!
    socket.receive({
      t: 'settings',
      id: request.id,
      settings: { version: 1, settings: { theme: 'light', showTouches: false, showAdvanced: true }, keyboards: [] },
      updatedAt: NOW - 1000,
    })
    const loaded = (await preview)!
    expect(loaded.settings).toEqual({ theme: 'light', showTouches: false })
    expect(loaded.settings).not.toHaveProperty('showAdvanced')
    expect(sync.copyFrom(loaded, { categories: ['appearance', 'trackpad'], keyboards: [] })).toBe(true)
    expect(prefs.settings.theme).toBe('light')
    expect(prefs.settings.showTouches).toBe(false)
    expect(prefs.settings).not.toHaveProperty('showAdvanced')
  })
})

describe('relative times', () => {
  it('reads naturally', () => {
    expect(sync.ago(NOW - 5_000, NOW)).toBe('just now')
    expect(sync.ago(NOW - 5 * 60_000, NOW)).toBe('5 minutes ago')
    expect(sync.ago(NOW - 86_400_000, NOW)).toBe('yesterday')
  })
})


it.each(['settings', 'busy'] as const)('retries a settings backup after a %s failure', async (code) => {
  const socket = connect()
  prefs.settings.theme = 'dark'
  await settle()
  expect(saves(socket)).toHaveLength(1)
  const first = saves(socket)[0]
  socket.receive({ t: 'notice', code, level: code === 'settings' ? 'error' : 'warning', message: 'The backup was not saved.' })
  await settle()
  expect(saves(socket)).toHaveLength(2)
  expect(saves(socket)[1]).toEqual(first)
})

async function loadLegacySettings(changes: Partial<typeof prefs.settings> = {}) {
  // Hash recorded by 538732d with the dark theme and otherwise default settings.
  localStorage.setItem('cmdpalm.settings', JSON.stringify({ theme: 'dark', ...changes }))
  localStorage.setItem('cmdpalm.settingsSync', JSON.stringify({ updatedAt: NOW - 5000, hash: 1483635571 }))
  await load()
}

it('accepts newer Mac settings after upgrading an unchanged 1.1.0 client', async () => {
  await loadLegacySettings()
  expect(prefs.settings.theme).toBe('dark')
  const socket = connect({
    settings: { settings: { version: 1, settings: { theme: 'light' }, keyboards: [] }, updatedAt: NOW - 2000 },
  })
  await settle()
  expect(saves(socket)).toHaveLength(0)
  expect(prefs.settings.theme).toBe('light')
})

it.each(['displayTapToClick', 'simpleTyping', 'deckFollowApp'] as const)('keeps an unsynced change to %s during upgrade', async (key) => {
  await loadLegacySettings({ [key]: true })
  const socket = connect({
    settings: { settings: { version: 1, settings: { theme: 'light' }, keyboards: [] }, updatedAt: NOW - 2000 },
  })
  expect(saves(socket)).toMatchObject([{ updatedAt: NOW, settings: { settings: { [key]: true } } }])
})
