import { mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { FakeSocket, lastSocket, welcome } from './fakeSocket'

let conn: typeof import('../src/lib/connection')

beforeEach(async () => {
  vi.useFakeTimers()
  vi.stubGlobal('WebSocket', FakeSocket)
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

async function mediaView() {
  conn.connect()
  const socket = lastSocket()
  socket.open()
  socket.receive(welcome)
  const { default: MediaView } = await import('../src/views/MediaView.vue')
  const view = mount(MediaView, { attachTo: document.body })
  await nextTick()
  return { socket, view }
}

const pointer = (el: Element, type: string, pointerId: number) =>
  el.dispatchEvent(new PointerEvent(type, { pointerId, pointerType: 'touch', isPrimary: pointerId === 1, bubbles: true }))
const mediaSent = (socket: FakeSocket) => socket.sent.filter((m) => m.t === 'media').map((m) => `${m.key} ${m.op}`)

describe('MediaView', () => {
  it('works from a keyboard or screen reader, without doubling a tap', async () => {
    const { socket, view } = await mediaView()
    const play = view.find('button[aria-label="Play or pause"]')
    await play.trigger('click')
    expect(mediaSent(socket)).toEqual(['playPause click'])

    pointer(play.element, 'pointerdown', 1)
    pointer(play.element, 'pointerup', 1)
    await play.trigger('click', { detail: 1 })
    expect(mediaSent(socket)).toEqual(['playPause click', 'playPause click'])

    await view.find('button[aria-label="Rewind"]').trigger('click')
    expect(mediaSent(socket).slice(2)).toEqual(['rewind down', 'rewind up'])
    view.unmount()
  })

  it('keeps a held key down when another finger lifts from it', async () => {
    const { socket, view } = await mediaView()
    const rewind = view.find('button[aria-label="Rewind"]').element
    pointer(rewind, 'pointerdown', 1)
    pointer(rewind, 'pointerdown', 2)
    pointer(rewind, 'pointerup', 2)
    expect(mediaSent(socket)).toEqual(['rewind down'])
    pointer(rewind, 'pointerup', 1)
    expect(mediaSent(socket)).toEqual(['rewind down', 'rewind up'])
    view.unmount()
  })

  it('ends seeking on capture loss and stops repeating volume when the slider appears', async () => {
    const { socket, view } = await mediaView()
    const rewind = view.get('button[aria-label="Rewind"]').element
    pointer(rewind, 'pointerdown', 1)
    pointer(rewind, 'lostpointercapture', 1)
    expect(mediaSent(socket)).toEqual(['rewind down', 'rewind up'])
    pointer(rewind, 'pointerup', 1)
    const louder = view.get('button[aria-label="Volume up"]').element
    pointer(louder, 'pointerdown', 2)
    socket.receive({ t: 'volume', value: 0.5, muted: false })
    await nextTick()
    expect(louder.isConnected).toBe(false)
    vi.advanceTimersByTime(900)
    expect(mediaSent(socket)).toEqual(['rewind down', 'rewind up', 'volumeUp click'])
    view.unmount()
  })

  it('stops repeating media keys when control is paused on the Mac', async () => {
    const { socket, view } = await mediaView()
    const brighter = view.find('button[aria-label="Display brightness up"]').element
    brighter.setPointerCapture = () => {}
    pointer(brighter, 'pointerdown', 1)
    vi.advanceTimersByTime(550)
    expect(mediaSent(socket).length).toBeGreaterThanOrEqual(2)

    socket.receive({ t: 'paused', paused: true })
    await nextTick()
    const atPause = mediaSent(socket).length
    await vi.advanceTimersByTimeAsync(500)
    expect(mediaSent(socket)).toHaveLength(atPause)
    expect(brighter.className).not.toContain('bg-surface-3')
    view.unmount()
  })

  it('keeps the final slider position over a delayed echo and never unmutes after Mute', async () => {
    const { socket, view } = await mediaView()
    socket.receive({ t: 'volume', value: 0.25, muted: false })
    await nextTick()
    const slider = view.get('input[aria-label="Volume"]')
    await slider.setValue('0.4')
    await slider.setValue('0.7')
    socket.receive({ t: 'volume', value: 0.4, muted: false })
    await vi.advanceTimersByTimeAsync(80)
    const updates = () => socket.sent.filter(m => m.t === 'volume')
    expect(updates().at(-1)).toMatchObject({ value: 0.7, muted: false })
    expect(slider.attributes('aria-valuetext')).toBe('70%')

    await slider.setValue('0.5')
    await slider.setValue('0.45')
    await view.get('button[aria-label="Mute"]').trigger('click')
    await vi.advanceTimersByTimeAsync(100)
    expect(updates().at(-1)).toMatchObject({ value: 0.45, muted: true })
    view.unmount()
  })

  it.each(['pause', 'volumeUnavailable'])('drops pending volume changes on %s', async (reason) => {
    const { socket, view } = await mediaView()
    socket.receive({ t: 'volume', value: 0.25, muted: false })
    await nextTick()
    const slider = view.get('input[aria-label="Volume"]')
    await slider.setValue('0.4')
    await slider.setValue('0.7')
    const updates = () => socket.sent.filter(m => m.t === 'volume')
    const sent = updates().length
    socket.receive(reason === 'pause' ? { t: 'paused', paused: true } : { t: 'volumeUnavailable' })
    await nextTick()
    socket.receive({ t: 'paused', paused: false })
    socket.receive({ t: 'volume', value: 0.3, muted: true })
    await vi.advanceTimersByTimeAsync(100)
    expect(updates()).toHaveLength(sent)
    expect(view.get<HTMLInputElement>('input[aria-label="Volume"]').element.value).toBe('0.3')
    view.unmount()
  })

  it('leaves Tab, Shift+Tab and button activation to the browser and forwards modified Tab', async () => {
    const { socket, view } = await mediaView()
    const { installHardwareKeyboard } = await import('../src/lib/hardware')
    const { Key } = await import('../src/lib/keys')
    installHardwareKeyboard()
    const previous = view.find('button[aria-label="Previous track"]').element as HTMLButtonElement
    const play = view.find('button[aria-label="Play or pause"]').element as HTMLButtonElement
    previous.focus()

    const forwardDown = new KeyboardEvent('keydown', { key: 'Tab', code: 'Tab', bubbles: true, cancelable: true })
    previous.dispatchEvent(forwardDown)
    previous.dispatchEvent(new KeyboardEvent('keyup', { key: 'Tab', code: 'Tab', bubbles: true, cancelable: true }))
    expect(forwardDown.defaultPrevented).toBe(false)
    play.focus()
    expect(socket.sent.filter((m) => m.t === 'key')).toEqual([])

    const enter = new KeyboardEvent('keydown', { key: 'Enter', code: 'Enter', bubbles: true, cancelable: true })
    play.dispatchEvent(enter)
    const space = new KeyboardEvent('keydown', { key: ' ', code: 'Space', bubbles: true, cancelable: true })
    play.dispatchEvent(space)
    expect(enter.defaultPrevented).toBe(false)
    expect(space.defaultPrevented).toBe(false)
    expect(socket.sent.filter((m) => m.t === 'key')).toEqual([])

    const backwardDown = new KeyboardEvent('keydown', { key: 'Tab', code: 'Tab', shiftKey: true, bubbles: true, cancelable: true })
    play.dispatchEvent(backwardDown)
    play.dispatchEvent(new KeyboardEvent('keyup', { key: 'Tab', code: 'Tab', shiftKey: true, bubbles: true, cancelable: true }))
    expect(backwardDown.defaultPrevented).toBe(false)
    previous.focus()
    expect(socket.sent.filter((m) => m.t === 'key')).toEqual([])

    const cmdTab = new KeyboardEvent('keydown', { key: 'Tab', code: 'Tab', metaKey: true, bubbles: true, cancelable: true })
    previous.dispatchEvent(cmdTab)
    previous.dispatchEvent(new KeyboardEvent('keyup', { key: 'Tab', code: 'Tab', metaKey: true, bubbles: true, cancelable: true }))
    expect(cmdTab.defaultPrevented).toBe(true)
    expect(document.activeElement).toBe(previous)
    expect(socket.sent.filter((m) => m.t === 'key')).toMatchObject([
      { code: Key.Tab, down: true },
      { code: Key.Tab, down: false },
    ])

    socket.sent.length = 0
    const letter = new KeyboardEvent('keydown', { key: 'a', code: 'KeyA', bubbles: true, cancelable: true })
    document.body.dispatchEvent(letter)
    expect(letter.defaultPrevented).toBe(true)
    expect(socket.sent.filter((m) => m.t === 'key')).toMatchObject([{ code: Key.A, down: true }])

    installHardwareKeyboard()
    expect(socket.sent.filter((m) => m.t === 'key')).toMatchObject([
      { code: Key.A, down: true },
      { code: Key.A, down: false },
    ])

    document.body.dispatchEvent(new KeyboardEvent('keyup', { key: 'a', code: 'KeyA', bubbles: true, cancelable: true }))
    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'b', code: 'KeyB', bubbles: true, cancelable: true }))
    expect(socket.sent.filter((m) => m.t === 'key')).toMatchObject([
      { code: Key.A, down: true },
      { code: Key.A, down: false },
      { code: Key.B, down: true },
    ])
    view.unmount()
  })
})
