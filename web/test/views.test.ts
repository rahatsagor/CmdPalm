import { mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { KeepAlive, defineComponent, h, nextTick, ref } from 'vue'
import { FakeSocket, lastSocket, welcome } from './fakeSocket'

let conn: typeof import('../src/lib/connection')

function connected() {
  conn.connect()
  lastSocket().open()
  lastSocket().receive(welcome)
  return lastSocket()
}

beforeEach(async () => {
  vi.useFakeTimers()
  vi.stubGlobal('WebSocket', FakeSocket)
  vi.stubGlobal('fetch', () => Promise.reject(new Error('offline')))
  FakeSocket.all = []
  localStorage.clear()
  localStorage.setItem('cmdpalm.token', 'saved')
  vi.resetModules()
  conn = await import('../src/lib/connection')
})

afterEach(() => {
  conn.disconnect(false)
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('OfflineView', () => {
  async function offline() {
    connected().drop()
    const { default: OfflineView } = await import('../src/views/OfflineView.vue')
    const view = mount(OfflineView, { props: { patience: 0 }, attachTo: document.body })
    const click = async (label: string) => {
      const button = Array.from(document.querySelectorAll('button')).find((b) => b.textContent.trim() === label)!
      button.click()
      await nextTick()
    }
    return { view, click }
  }

  it('keeps the pairing and automatic retries when switching Macs is cancelled', async () => {
    const { view, click } = await offline()
    await click('Pair with another Mac')
    expect(localStorage.getItem('cmdpalm.token')).toBe('saved')
    await click('Cancel')
    expect(document.querySelector('[role="dialog"]')).toBeNull()
    vi.advanceTimersByTime(2_000)
    expect(FakeSocket.all).toHaveLength(2)
    expect(localStorage.getItem('cmdpalm.token')).toBe('saved')
    view.unmount()
  })

  it('forgets the pairing and stops retries only after confirmation', async () => {
    const { view, click } = await offline()
    await click('Pair with another Mac')
    expect(conn.state.status).toBe('reconnecting')
    await click('Forget Mac')
    expect(localStorage.getItem('cmdpalm.token')).toBeNull()
    expect(conn.state.status).toBe('idle')
    vi.advanceTimersByTime(2_000)
    expect(FakeSocket.all).toHaveLength(1)
    view.unmount()
  })
})

describe('ConnectView', () => {
  it('offers to reconnect after disconnecting from Settings', async () => {
    connected()
    conn.disconnect(false)
    const { default: ConnectView } = await import('../src/views/ConnectView.vue')
    const view = mount(ConnectView)
    await nextTick()
    expect(view.text()).toContain('Disconnected from the Mac.')
    const reconnect = view.findAll('button').find((b) => b.text() === 'Reconnect')!
    await reconnect.trigger('click')
    expect(FakeSocket.all).toHaveLength(2)
    expect(conn.state.status).toBe('connecting')
    view.unmount()
  })

  it('cancels a request waiting for approval', async () => {
    localStorage.clear()
    const { default: ConnectView } = await import('../src/views/ConnectView.vue')
    const view = mount(ConnectView)
    conn.connect({ method: 'approve' })
    lastSocket().open()
    lastSocket().receive({ t: 'pending' })
    await nextTick()
    await view.findAll('button').find((b) => b.text() === 'Cancel')!.trigger('click')
    expect(conn.state.status).toBe('idle')
    expect(view.find('form').exists()).toBe(true)
    view.unmount()
  })
})

describe('custom keyboard group order', () => {
  it('forwards arrow keys from the main keyboard selector to the Mac without changing layouts', async () => {
    const socket = connected()
    const { installHardwareKeyboard } = await import('../src/lib/hardware')
    const { Key } = await import('../src/lib/keys')
    const { settings } = await import('../src/lib/settings')
    const { default: KeyboardView } = await import('../src/views/KeyboardView.vue')
    installHardwareKeyboard()
    settings.keyboard = 'mac'
    const view = mount(KeyboardView, { attachTo: document.body })
    try {
      const selector = view.get('[role="radiogroup"][aria-label="Keyboard layout"] [role="radio"]')
      await selector.trigger('keydown', { key: 'ArrowRight', code: 'ArrowRight' })
      await selector.trigger('keyup', { key: 'ArrowRight', code: 'ArrowRight' })
      expect(settings.keyboard).toBe('mac')
      expect(socket.sent.filter(message => message.t === 'key')).toMatchObject([
        { code: Key.Right, down: true },
        { code: Key.Right, down: false },
      ])
    } finally { view.unmount() }
  })

  it('persists reordered tabs locally and in the Mac backup while keeping the active keyboard', async () => {
    const { settings } = await import('../src/lib/settings')
    const { keyboards } = await import('../src/lib/customKeyboards')
    const sync = await import('../src/lib/settingsSync')
    sync.installSettingsSync()
    const socket = connected()
    settings.keyboard = 'custom'
    const selected = keyboards.active
    await nextTick()
    vi.advanceTimersByTime(2_000)
    socket.sent.length = 0
    const before = keyboards.boards.map((board) => board.id)
    const { default: KeyboardView } = await import('../src/views/KeyboardView.vue')
    const view = mount(KeyboardView, { attachTo: document.body })
    await view.findAll('button').find((button) => button.text() === 'Edit')!.trigger('click')
    await view.find(`[data-group-id="${selected}"]`).trigger('keydown', { key: 'ArrowRight', altKey: true })
    await nextTick()
    vi.advanceTimersByTime(2_000)
    const expected = [before[1], before[0], ...before.slice(2)]
    expect(keyboards.boards.map((board) => board.id)).toEqual(expected)
    expect(keyboards.active).toBe(selected)
    expect(JSON.parse(localStorage.getItem('cmdpalm.keyboards')!).boards.map((board: { id: string }) => board.id)).toEqual(expected)
    const saved = socket.sent.filter((message) => message.t === 'settingsSave') as { settings: { keyboards: { id: string }[] } }[]
    expect(saved).toHaveLength(1)
    expect(saved[0]!.settings.keyboards.map((board) => board.id)).toEqual(expected)
    view.unmount()
  })
})

describe('Composer live typing', () => {
  async function composer() {
    const { settings } = await import('../src/lib/settings')
    settings.liveTyping = true
    const { default: Composer } = await import('../src/components/Composer.vue')
    const view = mount(Composer)
    const field = view.find('textarea')
    const type = (value: string) => field.setValue(value)
    return { view, field, type }
  }

  const edits = (socket: FakeSocket) => socket.sent.filter((m) => m.t === 'edit')

  it('keeps the unsent suffix for review after reconnecting without replaying a live edit', async () => {
    const first = connected()
    const { view, field, type } = await composer()
    await type('ab')
    expect(edits(first)).toEqual([{ t: 'edit', delete: 0, insert: 'ab' }])

    first.drop()
    await type('abc')
    expect(conn.state.status).toBe('reconnecting')

    vi.advanceTimersByTime(1000)
    const second = lastSocket()
    second.open()
    second.receive(welcome)
    await nextTick()
    expect((field.element as HTMLTextAreaElement).value).toBe('c')
    expect(view.get('button[aria-pressed]').attributes('aria-pressed')).toBe('false')
    expect(second.sent.filter(m => m.t === 'edit' || m.t === 'text')).toEqual([])
    await view.get('button[aria-label="Type on the Mac"]').trigger('click')
    expect(second.sent.filter(m => m.t === 'text')).toMatchObject([{ text: 'c' }])
    expect((field.element as HTMLTextAreaElement).value).toBe('')

    await type('x')
    expect(edits(second)).toEqual([{ t: 'edit', delete: 0, insert: 'x' }])
    view.unmount()
  })

  it('does not backspace over another window when a cached typing panel returns', async () => {
    const socket = connected()
    const { default: Composer } = await import('../src/components/Composer.vue')
    const showing = ref(true)
    const view = mount(defineComponent({ render: () => h(KeepAlive, null, { default: () => showing.value ? h(Composer) : null }) }))
    await view.get('textarea').setValue('first window')
    showing.value = false
    await nextTick()
    showing.value = true
    await nextTick()
    expect(view.get('textarea').element.value).toBe('')
    await view.get('textarea').setValue('second window')
    expect(edits(socket).at(-1)).toEqual({ t: 'edit', delete: 0, insert: 'second window' })
    view.unmount()
  })

  it('waits for the phone keyboard to finish a word across a reconnect before offering the draft', async () => {
    const first = connected()
    const { view, field, type } = await composer()
    await type('first ')
    await field.trigger('compositionstart')
    first.drop()
    field.element.value = 'first sec'
    await field.trigger('input', { isComposing: true })
    const second = connected()
    await nextTick()
    field.element.value = 'first second'
    await field.trigger('compositionend')
    expect(edits(second)).toEqual([])
    expect(field.element.value).toBe('second')
    expect(view.text()).toContain('Live paused')
    await view.get('button[aria-label="Type on the Mac"]').trigger('click')
    expect(second.sent.filter(m => m.t === 'text')).toMatchObject([{ text: 'second' }])
    view.unmount()
  })

  it('sends a one-letter recovered draft as text, not as a pending shortcut', async () => {
    const first = connected()
    const { view, type } = await composer()
    await view.get('[aria-label="Command"]').trigger('keydown', { key: 'Enter' })
    first.drop()
    await type('q')
    const second = connected()
    await nextTick()
    await view.get('button[aria-label="Type on the Mac"]').trigger('click')
    expect(second.sent.filter(m => m.t === 'tap' || m.t === 'text')).toMatchObject([{ t: 'text', text: 'q' }])
    view.unmount()
  })

  it('lets the user discard an offline correction rather than editing text at a new caret', async () => {
    const socket = connected()
    const { view, field, type } = await composer()
    await type('original')
    socket.receive({ t: 'paused', paused: true })
    await type('corrected')
    await field.trigger('keydown', { key: 'Enter' })
    socket.receive({ t: 'paused', paused: false })
    await nextTick()
    expect(field.element.value).toBe('corrected')
    expect(edits(socket)).toEqual([{ t: 'edit', delete: 0, insert: 'original' }])
    expect(socket.sent.some(m => m.t === 'tap')).toBe(false)
    await view.get('[aria-label^="Clear the field"]').trigger('click')
    await type('new')
    expect(edits(socket).at(-1)).toEqual({ t: 'edit', delete: 0, insert: 'new' })
    view.unmount()
  })

  it('does not send an existing draft when another typing panel enables Live', async () => {
    const socket = connected()
    const { settings } = await import('../src/lib/settings')
    const { view, field, type } = await composer()
    settings.liveTyping = false
    await type('draft')
    settings.liveTyping = true
    await type('draft!')
    expect(edits(socket)).toEqual([])
    expect(field.element.value).toBe('draft!')
    expect(view.find('button[aria-label="Type on the Mac"]').exists()).toBe(true)
    view.unmount()
  })

  it('keeps the text when sending fails', async () => {
    const { settings } = await import('../src/lib/settings')
    const { view, field } = await composer()
    settings.liveTyping = false
    await nextTick()
    await field.setValue('hello')
    await view.find('button[aria-label="Type on the Mac"]').trigger('click')
    expect((field.element as HTMLTextAreaElement).value).toBe('hello')

    const socket = connected()
    await nextTick()
    await view.find('button[aria-label="Type on the Mac"]').trigger('click')
    expect(socket.sent.filter((m) => m.t === 'text')).toMatchObject([{ text: 'hello' }])
    expect((field.element as HTMLTextAreaElement).value).toBe('')
    view.unmount()
  })
})
