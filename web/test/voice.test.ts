import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { FakeSocket, lastSocket, welcome } from './fakeSocket'

let conn: typeof import('../src/lib/connection')
let voiceLib: typeof import('../src/lib/voice')
let microphone: ((stream: MediaStream) => void)[] = []

class FakeAudioContext {
  destination = {}
  audioWorklet = { addModule: () => Promise.resolve() }
  resume = () => Promise.resolve()
  close = () => Promise.resolve()
  createMediaStreamSource = () => ({ connect: () => {} })
  createGain = () => ({ gain: { value: 1 }, connect: (next: unknown) => next })
}
class FakeWorkletNode {
  port: { onmessage: unknown; postMessage?: (message?: unknown) => void } = { onmessage: null }
  connect = (next: unknown) => next
  disconnect = () => {}
}

function connected() {
  conn.connect()
  lastSocket().open()
  lastSocket().receive({ ...welcome, features: { ...welcome.features, voice: true } })
  return lastSocket()
}

const fakeStream = () => ({ getTracks: () => [] }) as unknown as MediaStream
const sentTypes = (socket: FakeSocket) => socket.sent.map((m) => m.t).filter((t) => String(t).startsWith('voice'))
const settle = () => vi.waitFor(() => Promise.resolve())

beforeEach(async () => {
  vi.stubGlobal('WebSocket', FakeSocket)
  vi.stubGlobal('AudioContext', FakeAudioContext)
  vi.stubGlobal('AudioWorkletNode', FakeWorkletNode)
  vi.stubGlobal('isSecureContext', true)
  microphone = []
  Object.defineProperty(navigator, 'mediaDevices', {
    configurable: true,
    value: { getUserMedia: () => new Promise<MediaStream>((resolve) => microphone.push(resolve)) },
  })
  FakeSocket.all = []
  localStorage.clear()
  localStorage.setItem('cmdpalm.token', 'saved')
  vi.resetModules()
  conn = await import('../src/lib/connection')
  voiceLib = await import('../src/lib/voice')
})

afterEach(() => {
  conn.disconnect(false)
  vi.unstubAllGlobals()
})

describe('voice typing', () => {
  it('dictates directly from the Trackpad and drops late phrases after leaving it', async () => {
    vi.stubGlobal('location', new URL('https://studio.local'))
    const socket = connected()
    const { default: TrackpadView } = await import('../src/views/TrackpadView.vue')
    const { settings } = await import('../src/lib/settings')
    settings.clickButtons = false
    const view = mount(TrackpadView)
    await view.get('button[aria-label="Dictate"]').trigger('click')
    microphone.shift()!(fakeStream())
    await flushPromises()
    expect(view.get('[role="status"]').text()).toBe('Listening…')
    const id = socket.sent.find((message) => message.t === 'voiceStart')!.id
    socket.receive({ t: 'voice', id, state: 'listening', text: 'first phrase', final: true })
    socket.receive({ t: 'voice', id, state: 'listening', text: 'second phrase', final: true })
    view.unmount()
    socket.receive({ t: 'voice', id, state: 'stopped', text: 'late phrase', final: true })
    expect(socket.sent.filter((message) => message.t === 'text')).toMatchObject([
      { text: 'first phrase' }, { text: ' second phrase' },
    ])
    expect(socket.sent).toContainEqual({ t: 'voiceStop', id, cancel: true })
  })

  it('releases the Trackpad microphone when fullscreen covers its Stop button', async () => {
    vi.stubGlobal('location', new URL('https://studio.local'))
    const socket = connected()
    const { default: TrackpadView } = await import('../src/views/TrackpadView.vue')
    const { default: DisplayView } = await import('../src/views/DisplayView.vue')
    const { screen } = await import('../src/lib/screen')
    const pad = mount(TrackpadView)
    const card = mount(DisplayView, { props: { floating: true } })
    const stop = vi.fn()
    try {
      screen.status = 'live'
      await pad.get('button[aria-label="Dictate"]').trigger('click')
      microphone.shift()!({ getTracks: () => [{ stop, addEventListener: vi.fn() }] } as unknown as MediaStream)
      await flushPromises()
      const id = socket.sent.find(m => m.t === 'voiceStart')!.id
      await card.get('button[aria-label="Fullscreen display"]').trigger('click')
      expect(stop).toHaveBeenCalledOnce()
      expect(socket.sent).toContainEqual({ t: 'voiceStop', id, cancel: true })
      socket.receive({ t: 'voice', id, state: 'stopped', text: 'late phrase', final: true })
      expect(socket.sent.some(m => m.t === 'text')).toBe(false)
    } finally {
      card.unmount()
      pad.unmount()
    }
  })

  it('ignores an old dictation stop after the next microphone is fully running', async () => {
    const socket = connected()
    const previous: string[] = []
    const current: string[] = []
    const first = voiceLib.startVoice((text) => previous.push(text))
    microphone.shift()!(fakeStream())
    await first
    const firstId = socket.sent.find((m) => m.t === 'voiceStart')!.id
    await voiceLib.stopVoice()
    const second = voiceLib.startVoice((text) => current.push(text))
    microphone.shift()!(fakeStream())
    await second
    const secondId = socket.sent.filter((m) => m.t === 'voiceStart').at(-1)!.id
    expect(secondId).not.toBe(firstId)
    socket.receive({ t: 'voice', id: firstId, state: 'stopped', text: 'old phrase', final: false })
    expect(voiceLib.voice.active).toBe(true)
    expect(previous).toEqual(['old phrase'])
    expect(current).toEqual([])
    socket.receive({ t: 'voice', id: secondId, state: 'listening', text: 'new phrase', final: true })
    expect(current).toEqual(['new phrase'])
  })

  it.each(['pause', 'disable'] as const)('releases the microphone on %s and ignores late recognition', async (reason) => {
    const socket = connected()
    const heard: string[] = []
    const stop = vi.fn()
    const start = voiceLib.startVoice((text) => heard.push(text))
    microphone.shift()!({ getTracks: () => [{ stop, addEventListener: vi.fn() }] } as unknown as MediaStream)
    await start
    const id = socket.sent.find((m) => m.t === 'voiceStart')!.id
    if (reason === 'pause') socket.receive({ t: 'paused', paused: true })
    else socket.receive({ t: 'features', features: { ...welcome.features, voice: false } })
    expect(voiceLib.voice.active).toBe(false)
    expect(stop).toHaveBeenCalledOnce()
    expect(socket.sent.at(-1)).toMatchObject({ t: 'voiceStop', cancel: true, id })
    socket.receive({ t: 'voice', id, state: 'listening', text: 'discard me', final: true })
    expect(heard).toEqual([])
  })

  it('cancels microphone permission requests when the Mac pauses', async () => {
    const socket = connected()
    const stop = vi.fn()
    const start = voiceLib.startVoice(() => {})
    socket.receive({ t: 'paused', paused: true })
    microphone.shift()!({ getTracks: () => [{ stop }] } as unknown as MediaStream)
    await start
    expect(stop).toHaveBeenCalledOnce()
    expect(voiceLib.voice.active).toBe(false)
    expect(sentTypes(socket)).toEqual([])
  })

  it.each(['resume', 'worklet'])('can stop the microphone during %s without cancelling a later recording', async (stage) => {
    const socket = connected()
    const { default: Composer } = await import('../src/components/Composer.vue')
    const view = mount(Composer)
    let finishSetup!: () => void
    const stalled = new Promise<void>(resolve => { finishSetup = resolve })
    const close = vi.fn(async () => {})
    vi.stubGlobal('AudioContext', class extends FakeAudioContext {
      override resume = () => stage === 'resume' ? stalled : Promise.resolve()
      override audioWorklet = { addModule: () => stalled }
      override close = close
    })
    const stop = vi.fn()
    await view.get('button[aria-label="Dictate"]').trigger('click')
    microphone.shift()!({ getTracks: () => [{ stop }] } as unknown as MediaStream)
    await flushPromises()
    expect(view.get('[role="status"]').text()).toContain('Opening microphone')
    await view.get('button[aria-label="Stop dictation"]').trigger('click')
    expect(stop).toHaveBeenCalledOnce()
    expect(close).toHaveBeenCalledOnce()
    expect(sentTypes(socket)).toEqual([])

    vi.stubGlobal('AudioContext', FakeAudioContext)
    await flushPromises()
    await view.get('button[aria-label="Dictate"]').trigger('click')
    microphone.shift()!(fakeStream())
    await flushPromises()
    finishSetup()
    await flushPromises()
    expect(voiceLib.voice.active).toBe(true)
    expect(stop).toHaveBeenCalledOnce()
    expect(sentTypes(socket)).toEqual(['voiceStart'])
    view.unmount()
  })

  it('clears the partial preview on Stop but still types the final transcript', async () => {
    const socket = connected()
    const heard: string[] = []
    const started = voiceLib.startVoice(text => heard.push(text))
    microphone.shift()!(fakeStream())
    await started
    const id = socket.sent.find(message => message.t === 'voiceStart')!.id
    socket.receive({ t: 'voice', state: 'listening', text: 'before', final: false, id })
    expect(voiceLib.voice.partial).toBe('before')
    await voiceLib.stopVoice()
    expect(voiceLib.voice.partial).toBe('')
    socket.receive({ t: 'voice', state: 'stopped', text: 'before and after', final: true, id })
    expect(heard).toEqual(['before and after'])
  })

  it.each(['leave', 'hide', 'pause'])('does not type a late result from the typing panel after %s', async (reason) => {
    const socket = connected()
    const { default: Composer } = await import('../src/components/Composer.vue')
    const view = mount(Composer)
    await view.get('button[aria-label="Dictate"]').trigger('click')
    microphone.shift()!(fakeStream())
    await flushPromises()
    const id = socket.sent.find(message => message.t === 'voiceStart')!.id
    if (reason === 'leave') view.unmount()
    else if (reason === 'pause') socket.receive({ t: 'paused', paused: true })
    else {
      Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'hidden' })
      document.dispatchEvent(new Event('visibilitychange'))
      Reflect.deleteProperty(document, 'visibilityState')
    }
    await flushPromises()
    socket.receive({ t: 'voice', id, state: 'stopped', text: 'late phrase', final: true })
    expect(socket.sent.filter(m => m.t === 'edit' || m.t === 'text')).toEqual([])
    expect(socket.sent.filter(m => m.t === 'voiceStop')).toEqual([{ t: 'voiceStop', id, cancel: true }])
    if (reason !== 'leave') view.unmount()
  })

  it("keeps a new dictation when the Mac's stop for the previous one arrives late", async () => {
    const socket = connected()
    const heard: string[] = []
    const first = voiceLib.startVoice((t) => heard.push(t))
    microphone.shift()!(fakeStream())
    await first
    expect(voiceLib.voice.active).toBe(true)
    await voiceLib.stopVoice()

    const second = voiceLib.startVoice((t) => heard.push(t))
    socket.receive({ t: 'voice', state: 'stopped', text: 'last phrase', final: false })
    expect(heard).toEqual(['last phrase'])
    microphone.shift()!(fakeStream())
    await second
    await settle()
    expect(voiceLib.voice.active).toBe(true)
    expect(sentTypes(socket)).toEqual(['voiceStart', 'voiceStop', 'voiceStart'])

    socket.receive({ t: 'voice', state: 'stopped', final: false })
    expect(voiceLib.voice.active).toBe(false)
  })

  it('stops when the Mac reports an error for the current dictation', async () => {
    const socket = connected()
    const start = voiceLib.startVoice(() => {})
    microphone.shift()!(fakeStream())
    await start
    socket.receive({ t: 'voice', state: 'unavailable', message: 'The Mac is still busy.', final: false })
    expect(voiceLib.voice.active).toBe(false)
    expect(voiceLib.voice.error).toBe('The Mac is still busy.')
  })
})


it('flushes the final partial worklet packet before disconnecting', () => {
  const postMessage = vi.fn()
  class ProcessorBase {
    port = { postMessage, onmessage: null as ((event: { data: { t: string } }) => void) | null }
  }
  type Processor = ProcessorBase & { process(inputs: Float32Array[][]): boolean }
  let make!: () => Processor
  const source = readFileSync(resolve(import.meta.dirname, '../public/voice-worklet.js'), 'utf8')
  new Function('AudioWorkletProcessor', 'registerProcessor', 'sampleRate', source)(
    ProcessorBase,
    (_name: string, type: new (options: { processorOptions: { rate: number } }) => Processor) => { make = () => new type({ processorOptions: { rate: 16000 } }) },
    48000,
  )
  const processor = make()
  processor.process([[new Float32Array(128).fill(0.5)]])
  expect(postMessage).not.toHaveBeenCalled()
  processor.port.onmessage!({ data: { t: 'flush' } })
  expect(postMessage.mock.calls[0]![0].pcm).toHaveLength(43)
  expect(postMessage.mock.calls[0]![0].flushed).toBe(true)
})

it('sends worklet tail audio before voiceStop and does not flush cancelled audio', async () => {
  class FlushingNode extends FakeWorkletNode {
    override port = {
      onmessage: null as ((event: { data: { pcm: Int16Array; flushed: boolean } }) => void) | null,
      postMessage: () => queueMicrotask(() => this.port.onmessage?.({ data: { pcm: new Int16Array([9]), flushed: true } })),
    }
  }
  vi.stubGlobal('AudioWorkletNode', FlushingNode)
  const socket = connected()
  const events: string[] = []
  const send = socket.send.bind(socket)
  socket.send = (data: unknown) => {
    if (data instanceof ArrayBuffer) events.push('audio')
    else if (typeof data === 'string' && JSON.parse(data).t === 'voiceStop') events.push('stop')
    send(data)
  }
  let started = voiceLib.startVoice(() => {})
  microphone.shift()!(fakeStream())
  await started
  await voiceLib.stopVoice()
  expect(events).toEqual(['audio', 'stop'])
  events.length = 0
  started = voiceLib.startVoice(() => {})
  microphone.shift()!(fakeStream())
  await started
  await voiceLib.stopVoice(true)
  expect(events).toEqual(['stop'])
})

it('cancels a new dictation waiting for the previous audio flush on a quick pause and resume', async () => {
  class HeldFlushNode extends FakeWorkletNode {
    override port = { onmessage: null, postMessage: vi.fn() }
  }
  vi.stubGlobal('AudioWorkletNode', HeldFlushNode)
  const socket = connected()
  const stop = vi.fn()
  const started = voiceLib.startVoice(() => {})
  microphone.shift()!({ getTracks: () => [{ stop, addEventListener: vi.fn() }] } as unknown as MediaStream)
  await started
  const finishing = voiceLib.stopVoice()
  const pending = voiceLib.startVoice(() => {})
  socket.receive({ t: 'paused', paused: true })
  socket.receive({ t: 'paused', paused: false })
  await finishing
  expect(stop).toHaveBeenCalledOnce()
  expect(microphone).toHaveLength(0)
  await pending
  expect(voiceLib.voice.active).toBe(false)
  expect(sentTypes(socket)).toEqual(['voiceStart', 'voiceStop'])
})
