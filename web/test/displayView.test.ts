import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { KeepAlive, h, nextTick, ref } from 'vue'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { FakeSocket, lastSocket, welcome } from './fakeSocket'

let connection: typeof import('../src/lib/connection')
let viewing: typeof import('../src/lib/screen')
let wrapper: VueWrapper | undefined
let overlay: VueWrapper | undefined

beforeEach(async () => {
  vi.useFakeTimers()
  vi.stubGlobal('WebSocket', FakeSocket)
  vi.stubGlobal('RTCPeerConnection', PreviewPeer)
  PreviewPeer.all = []
  vi.stubGlobal('fetch', () => Promise.reject(new Error('offline')))
  vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} })
  vi.spyOn(HTMLMediaElement.prototype, 'pause').mockImplementation(() => {})
  Object.defineProperty(document, 'fullscreenEnabled', { configurable: true, value: false })
  Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'visible' })
  FakeSocket.all = []
  localStorage.clear()
  localStorage.setItem('cmdpalm.token', 'saved')
  vi.resetModules()
  connection = await import('../src/lib/connection')
  viewing = await import('../src/lib/screen')
  connection.connect()
  lastSocket().open()
  lastSocket().receive({ ...welcome, features: { ...welcome.features, display: true, displayOriginal: true, displayTap: true } })
  document.body.innerHTML = '<main><button id="outside">Other control</button><div id="mount"></div></main><aside inert="">Already inert</aside>'
})

afterEach(() => {
  overlay?.unmount(); overlay = undefined
  wrapper?.unmount(); wrapper = undefined
  connection.disconnect(false)
  document.body.innerHTML = ''
  vi.restoreAllMocks()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

/** Negotiation without native video or screen capture. */
class PreviewPeer {
  static all: PreviewPeer[] = []
  iceGatheringState = 'complete'
  connectionState = 'new'
  localDescription: { sdp: string } | null = null
  closed = false
  constructor() { PreviewPeer.all.push(this) }
  addTransceiver() { return { setCodecPreferences() {} } }
  async createOffer() { return { type: 'offer', sdp: 'v=0\r\nm=video 9 UDP/TLS/RTP/SAVPF 108\r\n' } }
  async setLocalDescription(description: { sdp: string }) { this.localDescription = description }
  close() { this.closed = true }
}

async function mountViewer(cached = false) {
  const { default: DisplayView } = await import('../src/views/DisplayView.vue')
  const { settings } = await import('../src/lib/settings')
  settings.displayId = 'primary'
  const visible = ref(true)
  const Host = { setup: () => () => h(KeepAlive, null, { default: () => visible.value ? h(DisplayView) : h('div', 'Another page') }) }
  wrapper = mount(cached ? Host : DisplayView, { attachTo: document.querySelector('#mount')! })
  viewing.screen.displays = [{ id: 'primary', name: 'Test display', width: 1920, height: 1080, main: true }]
  await viewing.startViewing()
  viewing.screen.status = 'live'
  await nextTick()
  return { view: wrapper.findComponent(DisplayView), visible }
}

function button(view: VueWrapper, label: string) {
  return view.findAll('button').find(item => item.text() === label)!
}

describe('display preferences while viewing', () => {
  it('restarts quality from either settings surface and keeps layout changes on the same stream', async () => {
    const { view } = await mountViewer()
    const { settings } = await import('../src/lib/settings')
    const { default: SettingsSheet } = await import('../src/components/SettingsSheet.vue')
    overlay = mount(SettingsSheet, { attachTo: document.body })
    document.querySelector<HTMLButtonElement>('#settings-tab-display')!.click()
    await flushPromises()
    const dialog = document.querySelector('[role="dialog"][aria-label="Settings"]')!
    const sharp = Array.from(dialog.querySelectorAll<HTMLButtonElement>('button')).find(item => item.textContent?.trim().startsWith('Sharper text'))!
    sharp.click()
    await flushPromises()
    expect(PreviewPeer.all).toHaveLength(2)
    expect(PreviewPeer.all[0]!.closed).toBe(true)
    expect(lastSocket().sent.filter(message => message.t === 'displayStart').map(message => message.quality)).toEqual(['auto', 'sharp'])
    sharp.click()
    await flushPromises()
    expect(PreviewPeer.all).toHaveLength(2)

    viewing.screen.status = 'live'
    const layout = dialog.querySelector('[role="radiogroup"][aria-label="Controls with the display"]')!
    Array.from(layout.querySelectorAll<HTMLButtonElement>('button')).find(item => item.textContent?.trim() === 'Keyboard')!.click()
    await nextTick()
    const split = dialog.querySelector<HTMLInputElement>('input[aria-label="Preview space"]')!
    split.value = '0.6'
    split.dispatchEvent(new Event('input', { bubbles: true }))
    await flushPromises()
    expect(settings.displayControls).toBe('keyboard')
    expect(settings.displaySplit).toBe(0.6)
    expect(PreviewPeer.all).toHaveLength(2)
    expect(viewing.screen.status).toBe('live')
    overlay.unmount(); overlay = undefined

    await view.get('[aria-label="Display options"]').trigger('click')
    const options = document.querySelector('[role="dialog"][aria-label="Display options"]')!
    Array.from(options.querySelectorAll<HTMLButtonElement>('button')).find(item => item.textContent?.trim().startsWith('Save battery'))!.click()
    await flushPromises()
    expect(PreviewPeer.all).toHaveLength(3)
    expect(PreviewPeer.all[1]!.closed).toBe(true)
    expect(lastSocket().sent.filter(message => message.t === 'displayStart').map(message => message.quality)).toEqual(['auto', 'sharp', 'battery'])
    expect(document.querySelector('[role="dialog"][aria-label="Display options"]')).toBeNull()
  })
})

describe('floating display', () => {
  async function pinDisplay() {
    const { settings } = await import('../src/lib/settings')
    const { default: App } = await import('../src/App.vue')
    const { default: DisplayView } = await import('../src/views/DisplayView.vue')
    settings.tab = 'display'
    settings.displayId = 'primary'
    const socket = lastSocket()
    vi.spyOn(connection, 'connect').mockImplementation(() => {})
    const app = mount(App, { attachTo: document.querySelector('#mount')!, global: { stubs: { ConnectView: true } } })
    wrapper = app
    await flushPromises()
    const display = app.getComponent(DisplayView)
    viewing.screen.displays = [{ id: 'primary', name: 'Test display', width: 1920, height: 1080, main: true }]
    await viewing.startViewing()
    viewing.screen.status = 'live'
    await nextTick()
    const media = display.get('video').element
    await display.get('button[aria-label="Keep preview on other tabs"]').trigger('click')
    return { app, DisplayView, media, settings, socket }
  }

  it.each(['stop', 'background'] as const)('preserves the peer across tabs and closes it on %s', async (stop) => {
    const { app, DisplayView, media, settings, socket } = await pinDisplay()
    settings.tab = 'deck'
    await flushPromises()
    expect(app.get('[aria-label="Floating Mac display"]').get('video').element).toBe(media)
    expect(PreviewPeer.all).toHaveLength(1)
    expect(PreviewPeer.all[0]!.closed).toBe(false)

    await app.get('button[aria-label="Expand display preview"]').trigger('click')
    expect(settings.tab).toBe('display')
    expect(app.getComponent(DisplayView).get('video').element).toBe(media)
    settings.tab = 'trackpad'
    await nextTick()

    if (stop === 'stop') {
      await app.get('button[aria-label="Stop floating preview"]').trigger('click')
    } else {
      Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'hidden' })
      document.dispatchEvent(new Event('visibilitychange'))
      await flushPromises()
    }
    expect(app.findComponent(DisplayView).exists()).toBe(false)
    expect(PreviewPeer.all[0]!.closed).toBe(true)
    expect(socket.sent.filter((message) => message.t === 'displayStop')).toHaveLength(1)
  })

  it('moves to the next corner on a grip tap and returns from fullscreen to the same preview', async () => {
    const { app, DisplayView, media, settings, socket } = await pinDisplay()
    settings.tab = 'trackpad'
    settings.displayTapToClick = true
    await nextTick()
    const panel = app.getComponent(DisplayView).element as HTMLElement
    const grip = app.get('button[aria-label="Move floating preview"]')
    const start = panel.style.transform
    await grip.trigger('click')
    const moved = panel.style.transform
    expect(moved).not.toBe(start)
    expect(settings.tab).toBe('trackpad')

    const fullscreen = app.get('button[aria-label="Fullscreen display"]')
    ;(fullscreen.element as HTMLElement).focus()
    await fullscreen.trigger('click')
    const region = app.get('[aria-label="Fullscreen Mac display"]')
    expect(region.get('video').element).toBe(media)
    expect(panel.style.transform).toBe('')
    expect(app.get('.trackpad').element.closest('[inert]')).not.toBeNull()
    expect(region.find('button[aria-label="Zoom in preview"]').exists()).toBe(true)
    await region.get('[aria-label="Rotate display right"]').trigger('click')
    await button(app, 'Exit').trigger('click')
    await nextTick()
    expect(app.get('.trackpad').element.closest('[inert]')).toBeNull()
    expect(app.get('[aria-label="Floating Mac display"]').get('video').element).toBe(media)
    expect(media.style.transform).toBe('')
    expect(document.activeElement).toBe(fullscreen.element)
    expect(panel.style.transform).toBe(moved)
    expect(settings.tab).toBe('trackpad')
    expect(PreviewPeer.all).toHaveLength(1)
    expect(socket.sent.filter(m => m.t === 'displayStop' || m.t === 'displayTap')).toEqual([])
  })

  it('allows fullscreen clicks from a pinned card by default and remembers view only independently', async () => {
    const { app, settings, media, socket } = await pinDisplay()
    expect(settings.displayTapToClick).toBe(false)
    const picture = media.parentElement!
    Object.defineProperties(media, { videoWidth: { value: 400 }, videoHeight: { value: 200 } })
    vi.spyOn(picture, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 400, 200))
    vi.spyOn(picture, 'setPointerCapture').mockImplementation(() => {})
    media.dispatchEvent(new Event('loadedmetadata'))
    const pointer = (type: string) => picture.dispatchEvent(new PointerEvent(type, { button: 0, pointerType: 'touch', pointerId: 1, clientX: 100, clientY: 100 }))
    const tap = () => { pointer('pointerdown'); pointer('pointerup') }
    const fullscreen = () => app.get('button[aria-label="Fullscreen display"]').trigger('click')
    const touch = () => app.get('button[aria-label="Fullscreen touch"]')
    tap() // Ordinary preview is still opt-in.
    settings.tab = 'trackpad'
    await nextTick()
    tap() // A pinned card never clicks the Mac.
    await fullscreen()
    expect(touch().attributes('aria-pressed')).toBe('true')
    tap()
    pointer('pointerdown')
    await touch().trigger('click')
    pointer('pointerup')
    tap()
    await button(app, 'Exit').trigger('click')
    settings.displayTapToClick = true
    await fullscreen()
    expect(touch().attributes('aria-pressed')).toBe('false')
    tap()
    await touch().trigger('click')
    tap()
    connection.state.features.permission = false
    await nextTick()
    tap()
    await nextTick()
    expect(app.get('[aria-label="Fullscreen Mac display"]').text()).toContain('Accessibility')
    expect(socket.sent.filter(m => m.t === 'displayTap').map(m => [m.x, m.y])).toEqual([[0.25, 0.5], [0.25, 0.5]])
    expect(socket.sent.filter(m => m.t === 'displayStart')).toHaveLength(1)
  })

  it('explains why the preview disappeared if the stream ends on another tab', async () => {
    const { app, settings, socket } = await pinDisplay()
    settings.tab = 'keyboard'
    await nextTick()
    const id = socket.sent.find(message => message.t === 'displayStart')!.id
    socket.receive({ t: 'displayState', id, state: 'stopped', message: 'The display was disconnected.' })
    await nextTick()
    expect(app.find('[aria-label="Floating Mac display"]').exists()).toBe(false)
    expect(connection.state.notices).toContainEqual(expect.objectContaining({ message: 'The display was disconnected.' }))
    expect(settings.tab).toBe('keyboard')
  })

  it('drops a pending paste and resets live editing when fullscreen covers the typing panel', async () => {
    let complete!: (text: string) => void
    const readText = () => new Promise<string>(resolve => { complete = resolve })
    vi.stubGlobal('navigator', { ...navigator, clipboard: { readText } })
    const { app, settings, socket } = await pinDisplay()
    settings.tab = 'trackpad'
    await nextTick()
    await app.get('button[aria-label="Type on the Mac"]').trigger('click')
    const field = app.get('textarea')
    await field.setValue('first window')
    await app.get('[aria-label="Paste the phone clipboard on the Mac"]').trigger('click')
    await app.get('button[aria-label="Fullscreen display"]').trigger('click')
    await button(app, 'Exit').trigger('click')
    complete('late paste')
    await flushPromises()
    expect(socket.sent.some(m => m.t === 'text')).toBe(false)
    expect(field.element.value).toBe('')
    await field.setValue('new window')
    expect(socket.sent.filter(m => m.t === 'edit').at(-1)).toEqual({ t: 'edit', delete: 0, insert: 'new window' })
  })

  it('moves within the phone controls and distinguishes a drag from a tap', async () => {
    const { app, DisplayView, media, settings, socket } = await pinDisplay()
    settings.tab = 'trackpad'
    await nextTick()
    const panel = app.getComponent(DisplayView).element as HTMLElement
    const parent = panel.parentElement!
    Object.defineProperties(parent, {
      clientWidth: { value: 360 },
      clientHeight: { value: 520 },
    })
    Object.defineProperties(panel, {
      offsetParent: { value: parent },
      offsetWidth: { value: 160 },
      offsetHeight: { value: 90 },
    })
    const surface = app.get('button[aria-label="Expand display preview"]')
    vi.spyOn(surface.element as HTMLElement, 'setPointerCapture').mockImplementation(() => {})
    const pointer = (type: string, x: number, y: number) => {
      surface.element.dispatchEvent(new PointerEvent(type, {
        bubbles: true, button: 0, clientX: x, clientY: y, pointerId: 1, pointerType: 'touch',
      }))
    }

    expect(panel.style.transform).toBe('translate(-100%, -100%)')
    pointer('pointerdown', 260, 470)
    pointer('pointermove', 230, 420)
    await nextTick()
    expect(panel.style.transform).not.toBe('translate(-100%, -100%)')
    pointer('pointerup', -100, -100)
    await surface.trigger('click', { detail: 1 })
    expect(panel.style.transform).toBe('translate(0%, 0%)')
    expect(settings.tab).toBe('trackpad')

    await surface.trigger('keydown', { key: 'ArrowRight' })
    const position = panel.style.transform
    expect(position).not.toBe('translate(0%, 0%)')
    settings.tab = 'deck'
    await nextTick()
    expect(panel.style.transform).toBe(position)
    expect(app.getComponent(DisplayView).get('video').element).toBe(media)
    expect(PreviewPeer.all).toHaveLength(1)
    expect(socket.sent.filter((message) => message.t === 'displayTap')).toHaveLength(0)

    pointer('pointerdown', 70, 40)
    pointer('pointerup', 70, 40)
    await surface.trigger('click', { detail: 1 })
    expect(settings.tab).toBe('display')
  })

  it('keeps drag cancellation local to the grip and lets the next tap open the picture', async () => {
    const { app, settings } = await pinDisplay()
    settings.tab = 'apps'
    await flushPromises()
    const grip = app.get('button[aria-label="Move floating preview"]')
    const picture = app.get('button[aria-label="Expand display preview"]')
    const event = { pointerId: 5, button: 0, pointerType: 'touch' }
    await grip.trigger('pointerdown', event)
    await grip.trigger('pointercancel', event)
    await picture.trigger('pointerdown', event)
    await picture.trigger('pointerup', event)
    await picture.trigger('click', { detail: 1 })
    expect(settings.tab).toBe('display')
  })

  it('limits movement to the resized trackpad, then frees it on a tab without a pad', async () => {
    const { app, DisplayView, settings, media } = await pinDisplay()
    const panel = app.getComponent(DisplayView).element as HTMLElement
    const parent = panel.parentElement!
    Object.defineProperties(parent, { clientWidth: { value: 390 }, clientHeight: { value: 600 } })
    Object.defineProperties(panel, { offsetParent: { value: parent }, offsetWidth: { value: 180 }, offsetHeight: { value: 100 } })
    vi.spyOn(parent, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 48, 390, 600))
    let resizePad!: () => void
    vi.stubGlobal('ResizeObserver', class {
      constructor(private resize: () => void) {}
      observe(el: Element) { if (el.classList.contains('trackpad')) resizePad = this.resize }
      disconnect() {}
    })
    settings.tab = 'trackpad'
    await nextTick()
    const pad = app.get('.trackpad').element
    const bounds = vi.spyOn(pad, 'getBoundingClientRect').mockReturnValue(new DOMRect(8, 104, 374, 470))
    resizePad()
    const grip = app.get('[aria-label="Move floating preview"]')
    await grip.trigger('keydown', { key: 'ArrowUp' })
    expect(panel.style.transform).not.toBe('translate(-100%, 0%)')

    await app.get('button[aria-label="Type on the Mac"]').trigger('click')
    bounds.mockReturnValue(new DOMRect(8, 52, 374, 120))
    resizePad()
    await grip.trigger('keydown', { key: 'ArrowUp' })
    expect(panel.style.transform).toBe('translate(-100%, 0%)')

    // With no vertical room, every tap still moves to the opposite side.
    bounds.mockReturnValue(new DOMRect(8, 52, 374, 108))
    resizePad()
    await grip.trigger('click')
    expect(panel.style.transform).toBe('translate(0%, 0%)')
    await grip.trigger('click')
    expect(panel.style.transform).toBe('translate(-100%, 0%)')

    settings.tab = 'media'
    await flushPromises()
    await grip.trigger('keydown', { key: 'ArrowDown' })
    expect(panel.style.transform).not.toBe('translate(-100%, -100%)')
    expect(app.get('video').element).toBe(media)
  })
})

describe('tapping the display', () => {
  it.each(['video', 'canvas'])('turns the fullscreen %s without changing streams or clicking the wrong Mac pixel', async (kind) => {
    let resize!: ResizeObserverCallback
    vi.stubGlobal('ResizeObserver', class {
      constructor(cb: ResizeObserverCallback) { resize = cb }
      observe() {}
      disconnect() {}
    })
    const { view } = await mountViewer()
    viewing.screen.original = kind === 'canvas'
    await nextTick()
    await view.get('[aria-label="Fullscreen display"]').trigger('click')
    const picture = view.get(kind).element as HTMLCanvasElement | HTMLVideoElement
    const preview = picture.parentElement!
    const bounds = new DOMRect(10, 20, 240, 400)
    Object.defineProperties(preview, { clientWidth: { value: bounds.width }, clientHeight: { value: bounds.height } })
    vi.spyOn(preview, 'getBoundingClientRect').mockReturnValue(bounds)
    vi.spyOn(preview, 'setPointerCapture').mockImplementation(() => {})
    if (picture instanceof HTMLCanvasElement) { picture.width = 400; picture.height = 200 }
    else Object.defineProperties(picture, { videoWidth: { value: 400 }, videoHeight: { value: 200 } })
    resize([{ target: preview, contentRect: bounds, borderBoxSize: [], contentBoxSize: [], devicePixelContentBoxSize: [] }], {} as ResizeObserver)
    const pointer = (type: string, x: number, y: number) => preview.dispatchEvent(new PointerEvent(type, { button: 0, clientX: x, clientY: y, pointerId: 1 }))
    const tap = (x: number, y: number) => { pointer('pointerdown', x, y); pointer('pointerup', x, y) }
    const press = (name: string) => view.get(`[aria-label="${name}"]`).trigger('click')

    pointer('pointerdown', 130, 220)
    await press('Rotate display right')
    pointer('pointerup', 130, 220)
    expect(picture.style.width).toBe('400px')
    expect(picture.style.height).toBe('240px')
    tap(15, 120) // Black bar alongside the turned picture.
    tap(180, 120)
    await press('Zoom in preview')
    pointer('pointerdown', 130, 220)
    pointer('pointermove', 230, 120)
    pointer('pointerup', 230, 120)
    // At 1.4x the pan is limited to 20 px right and 80 px up in phone axes.
    tap(150, 140)
    await press('Fit display in preview')
    tap(180, 120)
    await press('Rotate display right')
    tap(190, 190)
    await press('Rotate display right')
    tap(180, 120)
    await press('Reset display rotation')
    tap(190, 190)
    await press('Rotate display left')
    tap(180, 120)
    await button(view, 'Exit').trigger('click')
    expect(view.find('[aria-label="Rotate display left"]').exists()).toBe(false)
    expect(picture.style.width).toBe('')
    await press('Fullscreen display')
    expect(view.get('[aria-label="Reset display rotation"]').attributes('disabled')).toBeDefined()
    expect(view.get(kind).element).toBe(picture)
    const sent = lastSocket().sent
    expect(sent.filter(m => m.t === 'displayStart')).toHaveLength(1)
    expect(sent.filter(m => m.t === 'displayTap').map(m => [m.x, m.y])).toEqual([
      [0.25, 0.25], [0.5, 0.5], [0.25, 0.25], [0.25, 0.75], [0.75, 0.75], [0.75, 0.25], [0.75, 0.75],
    ])
  })

  it('maps the visible picture and rejects margins, pans, pinches, interruptions and mid-tap rotation', async () => {
    const socket = lastSocket()
    const { settings } = await import('../src/lib/settings')
    settings.displayTapToClick = true
    const { view } = await mountViewer()
    const video = view.get('video')
    const preview = video.element.parentElement!
    Object.defineProperties(video.element, { videoWidth: { configurable: true, value: 200 }, videoHeight: { value: 100 } })
    vi.spyOn(preview, 'getBoundingClientRect').mockReturnValue(new DOMRect(10, 20, 200, 200))
    vi.spyOn(preview, 'setPointerCapture').mockImplementation(() => {})
    await video.trigger('loadedmetadata')
    const pointer = (type: string, x: number, y: number, pointerId = 1) => {
      preview.dispatchEvent(new PointerEvent(type, { button: 0, clientX: x, clientY: y, pointerId }))
    }

    pointer('pointerdown', 60, 95)
    pointer('pointerup', 60, 95)
    pointer('pointerdown', 60, 40)
    pointer('pointerup', 60, 40)
    pointer('pointerdown', 60, 95)
    pointer('pointermove', 90, 95)
    pointer('pointerup', 90, 95)
    pointer('pointerdown', 60, 95)
    pointer('pointerdown', 90, 95, 2)
    pointer('pointerup', 90, 95, 2)
    pointer('pointerup', 60, 95)
    viewing.screen.message = 'Video connection interrupted…'
    pointer('pointerdown', 60, 95)
    pointer('pointerup', 60, 95)
    viewing.screen.message = ''
    pointer('pointerdown', 60, 95)
    Object.defineProperty(video.element, 'videoWidth', { value: 100 })
    await video.trigger('resize')
    pointer('pointerup', 60, 95)
    pointer('pointerdown', 60, 95)
    pointer('pointerup', 60, 95)

    const id = socket.sent.find((message) => message.t === 'displayStart')!.id
    expect(socket.sent.filter((message) => message.t === 'displayTap')).toEqual([
      { t: 'displayTap', id, x: 0.25, y: 0.25 },
      { t: 'displayTap', id, x: 0.25, y: 0.375 },
    ])
  })
})

describe('direct fullscreen touch', () => {
  async function touchViewer() {
    connection.state.features.displayTouch = true
    const { view } = await mountViewer()
    const press = (name: string) => view.get(`[aria-label="${name}"]`).trigger('click')
    await press('Fullscreen display')
    const video = view.get('video')
    const picture = video.element.parentElement!
    Object.defineProperties(video.element, { videoWidth: { configurable: true, value: 400 }, videoHeight: { value: 200 } })
    Object.defineProperties(picture, { clientWidth: { value: 240 }, clientHeight: { value: 400 } })
    vi.spyOn(picture, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 240, 400))
    vi.spyOn(picture, 'setPointerCapture').mockImplementation(() => {})
    await video.trigger('loadedmetadata')
    await press('Rotate display right')
    const pointer = (type: string, x = 120, y = 100, id = 1, pointerType = 'touch', button = 0) => {
      const event = new PointerEvent(type, { button, pointerType, clientX: x, clientY: y, pointerId: id })
      Object.defineProperty(event, 'timeStamp', { value: performance.now() })
      picture.dispatchEvent(event)
    }
    const events = () => lastSocket().sent.filter(m => m.t === 'displayTouch' || m.t === 'displayTap' || m.t === 'displayTransform')
    return { view, press, video, pointer, events }
  }

  it('scrolls under the initial finger, batches moves, and sends the rotated lift even when congested', async () => {
    const { pointer, events } = await touchViewer()
    pointer('pointerdown')
    pointer('pointermove', 125, 104)
    expect(events()).toEqual([])
    pointer('pointermove', 130, 100)
    pointer('pointermove', 170, 100)
    vi.advanceTimersByTime(20)
    lastSocket().bufferedAmount = 100_000
    pointer('pointermove', 190, 100)
    vi.advanceTimersByTime(20)
    pointer('pointerup', 195, 100)
    pointer('lostpointercapture')
    expect(events().map(m => [m.op, m.x, m.y])).toEqual([
      ['scrollStart', 0.25, 0.5], ['move', 0.25, 0.25], ['end', 0.25, 0.125],
    ])
  })

  it('distinguishes hold and lift from hold and drag, and supports mouse buttons', async () => {
    const { pointer, events } = await touchViewer()
    pointer('pointerdown')
    vi.advanceTimersByTime(500)
    expect(events()).toEqual([])
    pointer('pointerup')
    pointer('pointerdown')
    vi.advanceTimersByTime(500)
    pointer('pointermove', 170, 100)
    pointer('pointerup', 230, 200)
    pointer('pointerdown', 120, 100, 2, 'mouse', 2)
    pointer('pointerup', 120, 100, 2, 'mouse', 2)
    pointer('pointerdown', 120, 100, 2, 'mouse')
    pointer('pointermove', 120, 150, 2, 'mouse')
    pointer('pointerup', 120, 200, 2, 'mouse')
    vi.advanceTimersByTime(100)
    expect(events().map(m => [m.op, m.x, m.y])).toEqual([
      ['rightClick', 0.25, 0.5], ['dragStart', 0.25, 0.5], ['end', 0.5, 0],
      ['rightClick', 0.25, 0.5], ['dragStart', 0.25, 0.5], ['end', 0.5, 0.5],
    ])
  })

  it('keeps two-finger zoom and pan local on older Macs and cancels a swipe taken over by a pinch', async () => {
    const { video, pointer, events } = await touchViewer()
    pointer('pointerdown')
    pointer('pointerdown', 120, 200, 2)
    pointer('pointermove', 120, 300, 2)
    await nextTick()
    expect(video.element.style.transform).toContain('scale(2)')
    pointer('pointerup', 120, 300, 2)
    pointer('pointerup')
    expect(events()).toEqual([])
    pointer('pointerdown')
    pointer('pointermove', 100, 100)
    pointer('pointerdown', 120, 200, 2)
    pointer('pointerup', 120, 200, 2)
    pointer('pointerup')
    vi.advanceTimersByTime(500)
    expect(events().map(m => m.op)).toEqual(['scrollStart', 'cancel'])
  })

  async function transformViewer() {
    connection.state.features.displayTransform = true
    const viewer = await touchViewer()
    const begin = () => {
      viewer.pointer('pointerdown', 80, 100)
      viewer.pointer('pointerdown', 160, 100, 2)
    }
    const end = (x = 80, y = 100) => {
      viewer.pointer('pointerup', x, y)
      viewer.pointer('pointerup', 160, 100, 2)
    }
    return { ...viewer, begin, end }
  }

  it('pinches in the Mac app at the rotated midpoint, skipping congested frames but finishing at the final scale', async () => {
    const { video, begin, pointer, end, events } = await transformViewer()
    begin()
    pointer('pointermove', 65, 100)
    pointer('pointermove', 60, 100)
    pointer('pointermove', 180, 100, 2)
    vi.advanceTimersByTime(20)
    lastSocket().bufferedAmount = 100_000
    pointer('pointermove', 40, 100)
    vi.advanceTimersByTime(20)
    end(20)
    vi.advanceTimersByTime(100)
    await nextTick()
    expect(video.element.style.transform).toContain('rotate(90deg) scale(1)')
    expect(events().map(m => [m.t, m.phase, m.x, m.y, m.scale, m.rotation])).toEqual([
      ['displayTransform', 'begin', 0.25, 0.5, 1.5, 0],
      ['displayTransform', 'end', 0.25, 0.5, 2, 0],
    ])
  })

  it('turns clockwise on the Mac, combines zoom and rotation and ignores the remaining finger', async () => {
    const { pointer, begin, events } = await transformViewer()
    begin()
    pointer('pointermove', 120, 60)
    pointer('pointermove', 120, 140, 2)
    vi.advanceTimersByTime(20)
    pointer('pointermove', 120, 30)
    pointer('pointermove', 120, 170, 2)
    vi.advanceTimersByTime(20)
    pointer('pointerup', 120, 170, 2)
    pointer('pointermove', 160, 250)
    pointer('pointerup', 160, 250)
    expect(events().map(m => [m.phase, m.scale, m.rotation])).toEqual([
      ['begin', 1, -90], ['change', 1.75, -90], ['end', 1.75, -90],
    ])
  })

  it('distinguishes scrolling with both fingers from a pinch and targets Smart Zoom only on two nearby taps', async () => {
    const { pointer, begin, end, events } = await transformViewer()
    begin()
    pointer('pointermove', 80, 140)
    pointer('pointermove', 160, 140, 2)
    vi.advanceTimersByTime(20)
    end(80, 140)
    begin()
    end()
    vi.advanceTimersByTime(450)
    begin()
    end()
    expect(events().map(m => [m.op, m.x, m.y])).toEqual([
      ['scrollStart', 0.25, 0.5], ['move', 0.35, 0.5], ['end', 0.35, 0.5],
    ])
    begin()
    end()
    expect(events().at(-1)).toMatchObject({ op: 'smartZoom', x: 0.25, y: 0.5 })
  })

  it('never starts Mac gestures from a black bar, and preserves local pinch in View only', async () => {
    const { pointer, begin, end, video, press, events } = await transformViewer()
    pointer('pointerdown', 10, 100)
    pointer('pointerdown', 160, 100, 2)
    pointer('pointermove', 210, 100, 2)
    end(10)
    await press('Fullscreen touch')
    begin()
    pointer('pointermove', 40, 100)
    pointer('pointermove', 200, 100, 2)
    end(40)
    await nextTick()
    expect(video.element.style.transform).toContain('scale(2)')
    expect(events()).toEqual([])
  })

  it.each(['pointercancel', 'lostpointercapture', 'third finger', 'blur', 'rotate', 'permission', 'capability', 'touch off', 'exit'])('cancels an active pinch on %s without replaying the last frame', async reason => {
    const { pointer, begin, end, events, press } = await transformViewer()
    begin()
    pointer('pointermove', 40, 100)
    vi.advanceTimersByTime(20)
    pointer('pointermove', 30, 100)
    if (reason === 'third finger') pointer('pointerdown', 180, 100, 3)
    else if (reason === 'blur') window.dispatchEvent(new Event('blur'))
    else if (reason === 'rotate') await press('Rotate display left')
    else if (reason === 'permission') connection.state.features.permission = false
    else if (reason === 'capability') connection.state.features.displayTransform = false
    else if (reason === 'touch off') await press('Fullscreen touch')
    else if (reason === 'exit') await button(wrapper!, 'Exit').trigger('click')
    else pointer(reason, 30, 100)
    end(30)
    vi.advanceTimersByTime(50)
    expect(events().map(m => m.phase || m.op)).toEqual(['begin', 'cancel'])
  })

  it('releases held hardware keys and keeps the keyboard and Pointer here local in view only', async () => {
    const { installHardwareKeyboard } = await import('../src/lib/hardware')
    installHardwareKeyboard()
    const { view, press } = await touchViewer()
    const region = view.get('[aria-label="Fullscreen Mac display"]')
    const focus = region.get('button[aria-label="Move the Mac pointer to this display"]')
    const key = { key: 'a', code: 'KeyA' }
    const socket = lastSocket()
    await region.trigger('keydown', key)
    await press('Fullscreen touch')
    expect(socket.sent.filter(m => m.t === 'key').map(m => m.down)).toEqual([true, false])
    expect(focus.attributes('disabled')).toBeDefined()
    const before = socket.sent.length
    await region.trigger('keyup', key)
    await region.trigger('keydown', key)
    await region.trigger('keyup', key)
    const caps = new KeyboardEvent('keyup', { key: 'CapsLock', code: 'CapsLock', bubbles: true })
    Object.defineProperty(caps, 'getModifierState', { value: () => true })
    region.element.dispatchEvent(caps)
    await focus.trigger('click')
    expect(socket.sent.slice(before)).toEqual([])

    await press('Fullscreen touch')
    await focus.trigger('click')
    await region.trigger('keydown', key)
    await region.trigger('keyup', key)
    expect(socket.sent.slice(before)).toMatchObject([{ t: 'displayFocus' }, { t: 'key', down: true }, { t: 'key', down: false }])
  })

  it('never clicks through a gesture hint or completes a tap with another finger on the toolbar', async () => {
    const { view, press, pointer, events } = await touchViewer()
    await press('Fullscreen touch')
    await press('Fullscreen touch')
    await view.get('[role="status"]').trigger('pointerdown', { pointerId: 1, clientX: 100, clientY: 35, button: 0 })
    pointer('pointerup', 100, 35)
    pointer('pointerdown')
    await view.get('[aria-label="Rotate display left"]').trigger('pointerdown', { pointerId: 2, button: 0 })
    pointer('pointerup')
    expect(events()).toEqual([])
  })

  it.each(['pointercancel', 'lostpointercapture', 'blur', 'rotate', 'resize', 'interrupted', 'permission', 'capability', 'touch off', 'exit'])('releases an active drag on %s and ignores late moves', async (reason) => {
    const { pointer, events, press, video, view } = await touchViewer()
    pointer('pointerdown')
    vi.advanceTimersByTime(500)
    pointer('pointermove', 170, 100)
    if (reason === 'blur') window.dispatchEvent(new Event('blur'))
    else if (reason === 'rotate') await press('Rotate display left')
    else if (reason === 'resize') {
      Object.defineProperty(video.element, 'videoWidth', { value: 800 })
      await video.trigger('resize')
    } else if (reason === 'interrupted') viewing.screen.message = 'Video connection interrupted'
    else if (reason === 'permission') connection.state.features.permission = false
    else if (reason === 'capability') connection.state.features.displayTouch = false
    else if (reason === 'touch off') await press('Fullscreen touch')
    else if (reason === 'exit') await button(view, 'Exit').trigger('click')
    else pointer(reason)
    pointer('pointermove', 140, 100)
    pointer('pointerup', 140, 100)
    vi.advanceTimersByTime(500)
    expect(events().map(m => m.op)).toEqual(['dragStart', 'cancel'])
  })
})

describe('fullscreen display accessibility', () => {
  it('isolates the viewport fallback and restores focus and existing inert state on exit', async () => {
    const { view } = await mountViewer()
    const opener = view.get('button[aria-label="Fullscreen display"]')
    ;(opener.element as HTMLElement).focus()
    await opener.trigger('keydown', { key: 'Enter', code: 'Enter' })
    const region = view.get('[aria-label="Fullscreen Mac display"]')
    expect(document.activeElement).toBe(region.element)
    expect(document.querySelector('#outside')!.hasAttribute('inert')).toBe(true)
    expect(button(view, 'Exit').element.closest('[inert]')).toBeNull()
    await button(view, 'Exit').trigger('click')
    expect(document.querySelector('#outside')!.hasAttribute('inert')).toBe(false)
    expect(document.querySelector('aside')!.hasAttribute('inert')).toBe(true)
    expect(document.activeElement).toBe(opener.element)
  })

  it('keeps focused viewer button keys local while other hardware input can reach the Mac', async () => {
    const { view } = await mountViewer()
    await view.get('button[aria-label="Fullscreen display"]').trigger('click')
    const received = vi.fn()
    window.addEventListener('keydown', received)
    try {
      const region = view.get('[aria-label="Fullscreen Mac display"]')
      const fsStop = region.findAll('button').find(item => item.text() === 'Stop')!
      const fsExit = region.findAll('button').find(item => item.text() === 'Exit')!
      ;(fsStop.element as HTMLElement).focus()
      await fsStop.trigger('keydown', { key: 'Tab', code: 'Tab' })
      ;(fsExit.element as HTMLElement).focus()
      await fsExit.trigger('keydown', { key: 'Tab', code: 'Tab', shiftKey: true })
      expect(received).not.toHaveBeenCalled()
      await fsExit.trigger('keydown', { key: 'Enter', code: 'Enter' })
      expect(received).not.toHaveBeenCalled()
      await view.get('[aria-label="Fullscreen Mac display"]').trigger('keydown', { key: 'a', code: 'KeyA' })
      expect(received).toHaveBeenCalledOnce()
      await view.get('[aria-label="Fullscreen Mac display"]').trigger('keydown', { key: 'Escape', code: 'Escape' })
      expect(document.querySelector('#outside')!.hasAttribute('inert')).toBe(false)
    } finally { window.removeEventListener('keydown', received) }
  })

  it('isolates replacement navigation created by responsive layout changes', async () => {
    const { view } = await mountViewer()
    await view.get('button[aria-label="Fullscreen display"]').trigger('click')
    const navigation = document.createElement('nav')
    navigation.innerHTML = '<button>Replacement tab bar</button>'
    document.body.append(navigation)
    await vi.advanceTimersByTimeAsync(0)
    expect(navigation.hasAttribute('inert')).toBe(true)
    // A detached cached control must not retain an attribute we added.
    navigation.remove()
    await vi.advanceTimersByTimeAsync(0)
    expect(navigation.hasAttribute('inert')).toBe(false)
    document.body.append(navigation)
    await vi.advanceTimersByTimeAsync(0)
    expect(navigation.hasAttribute('inert')).toBe(true)
    await button(view, 'Exit').trigger('click')
    expect(navigation.hasAttribute('inert')).toBe(false)
  })

  it('restores the rest of the app when its cached Display page deactivates', async () => {
    const { view, visible } = await mountViewer(true)
    await view.get('button[aria-label="Fullscreen display"]').trigger('click')
    expect(document.querySelector('#outside')!.hasAttribute('inert')).toBe(true)
    visible.value = false
    await nextTick()
    expect(viewing.screen.active).toBe(false)
    expect(document.querySelector('#outside')!.hasAttribute('inert')).toBe(false)
    visible.value = true
    await nextTick()
    expect(wrapper!.find('[aria-label="Fullscreen Mac display"]').exists()).toBe(false)
  })

  it('extends only a right-side scroll strip to the outer screen edge in wide display mode', async () => {
    let resize: ResizeObserverCallback | undefined
    vi.stubGlobal('ResizeObserver', class {
      constructor(cb: ResizeObserverCallback) { resize = cb }
      observe() {}
      disconnect() {}
    })
    const { view } = await mountViewer()
    const { settings } = await import('../src/lib/settings')
    settings.displayControls = 'trackpad'
    settings.scrollStrip = 'short'
    settings.scrollStripEdge = true
    resize?.([{ contentRect: { width: 800, height: 400 } } as ResizeObserverEntry], {} as ResizeObserver)

    settings.scrollStripSide = 'right'
    await nextTick()
    const trackpad = view.get('.trackpad')
    expect((trackpad.element as HTMLElement).style.marginRight).toBe('-0.5rem')

    settings.scrollStripSide = 'left'
    await nextTick()
    expect((trackpad.element as HTMLElement).style.marginLeft).toBe('')
    expect((trackpad.element as HTMLElement).style.marginRight).toBe('')
  })
})

it('starts a fresh live edit after clicking the Mac picture with the embedded keyboard open', async () => {
  const { settings } = await import('../src/lib/settings')
  settings.displayControls = 'keyboard'
  settings.keyboard = 'phone'
  settings.displayTapToClick = true
  settings.liveTyping = true
  const { view } = await mountViewer()
  const video = view.get('video')
  const preview = video.element.parentElement!
  Object.defineProperties(video.element, { videoWidth: { value: 200 }, videoHeight: { value: 100 } })
  vi.spyOn(preview, 'getBoundingClientRect').mockReturnValue(new DOMRect(10, 20, 200, 200))
  vi.spyOn(preview, 'setPointerCapture').mockImplementation(() => {})
  await video.trigger('loadedmetadata')
  const field = view.get('textarea')
  await field.setValue('hello')
  for (const type of ['pointerdown', 'pointerup']) {
    preview.dispatchEvent(new PointerEvent(type, { button: 0, clientX: 60, clientY: 95, pointerId: 1 }))
  }
  await nextTick()
  expect(lastSocket().sent.at(-1)).toMatchObject({ t: 'displayTap' })
  await field.setValue('next')
  expect(lastSocket().sent.at(-1)).toMatchObject({ t: 'edit', delete: 0, insert: 'next' })
})

it.each([false, true])('preserves an unsent Display draft across tabs with pinning set to %s', async (pinned) => {
  const { settings } = await import('../src/lib/settings')
  const { default: App } = await import('../src/App.vue')
  await import('../src/views/DisplayView.vue')
  settings.tab = 'display'
  settings.displayId = 'primary'
  settings.displayControls = 'keyboard'
  settings.keyboard = 'phone'
  settings.liveTyping = false
  vi.spyOn(connection, 'connect').mockImplementation(() => {})
  wrapper = mount(App, { attachTo: document.querySelector('#mount')!, global: { stubs: { ConnectView: true } } })
  await flushPromises()
  if (pinned) {
    viewing.screen.displays = [{ id: 'primary', name: 'Test display', width: 1920, height: 1080, main: true }]
    await viewing.startViewing()
    viewing.screen.status = 'live'
    await nextTick()
    await wrapper.get('button[aria-label="Keep preview on other tabs"]').trigger('click')
  }
  await wrapper.get('textarea').setValue('unsent')
  expect(wrapper.get('textarea').element.value).toBe('unsent')
  settings.tab = 'trackpad'
  await flushPromises()
  settings.liveTyping = true
  settings.tab = 'display'
  await flushPromises()
  expect(wrapper.get('textarea').element.value).toBe('unsent')
  expect(wrapper.text()).toContain('Live paused')
  expect(lastSocket().sent.filter(m => m.t === 'edit' || m.t === 'text')).toEqual([])

  // The draft is private to this shell, even if the next client also opens Display.
  connection.disconnect(true)
  await flushPromises()
  connection.state.status = 'connected'
  await flushPromises()
  expect(wrapper.get('textarea').element.value).toBe('')
})
