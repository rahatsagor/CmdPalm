// The control connection to the Mac: authentication, reconnects, heartbeats
// and coalesced pointer traffic.

import { reactive, shallowRef } from 'vue'
import { deviceInfo, lastHost, token } from './device'
import { clearAppIcons } from './icons'
import { LabelMap } from './keys'
import {
  PROTOCOL_VERSION,
  ScrollPhase,
  encodeFling,
  encodeGesture,
  encodeMove,
  GestureKind,
  encodeScroll,
  encodeTouch,
  type Action,
  type AppEntry,
  type AuthRequest,
  type ClientMessage,
  type Deck,
  type DenyReason,
  type Features,
  type ServerMessage,
  type VolumeState,
} from './protocol'
import { settings } from './settings'

export type Status =
  | 'idle' // never paired on this origin
  | 'connecting'
  | 'pending' // waiting for approval on the Mac
  | 'connected'
  | 'reconnecting'
  | 'denied'

export interface Notice {
  id: number
  level: 'info' | 'warning' | 'error'
  message: string
  code?: string
}

const HEARTBEAT_MS = 2000
const DEAD_AFTER_MS = 6000
const OPEN_TIMEOUT_MS = 5000
const BACKOFF_MS = [250, 500, 1000, 2000, 3500, 5000]
const PAIR_ATTEMPTS = 3
const PAIR_RETRY_MS = 1000
// Even 1 KiB represents more than a hundred 9-byte pointer positions.
const MOTION_BACKLOG = 1024

export const state = reactive({
  status: 'idle' as Status,
  hostName: '',
  hostVersion: '',
  features: { voice: false, shell: false, secure: false, permission: true } as Features,
  deck: null as Deck | null,
  deckRevision: undefined as number | undefined,
  volume: null as VolumeState | null,
  paused: false,
  /** Caps Lock on the Mac, so the keyboard can show it like the key's light. */
  capsLock: false,
  sessionKey: '',
  denied: null as { reason: DenyReason; retryAfter?: number } | null,
  byeReason: '',
  latency: null as number | null,
  attempts: 0,
  notices: [] as Notice[],
  apps: [] as AppEntry[],
  appsLoaded: false,
})

export const labels = shallowRef(new LabelMap())
/** A click, drag or gesture action can change where the next live edit lands. */
export const caretRevision = shallowRef(0)

type Listener = (message: ServerMessage) => void
const listeners = new Set<Listener>()
export function onMessage(listener: Listener): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

let ws: WebSocket | null = null
let pendingAuth: AuthRequest | null = null
let answered = false
let pairTries = 0
let heartbeat: ReturnType<typeof setInterval> | undefined
let retryTimer: ReturnType<typeof setTimeout> | undefined
let openTimer: ReturnType<typeof setTimeout> | undefined
let lastHeard = 0
/** When the current socket was created. */
let openedAt = 0
let pingId = 0
const pingSent = new Map<number, number>()
let noticeId = 0
let actionId = 0
const pendingActions = new Map<number, { resolve: (r: { ok: boolean; message?: string }) => void; timer: ReturnType<typeof setTimeout> }>()

export function notify(message: string, level: Notice['level'] = 'info', code?: string) {
  // Repeated warnings (e.g. secure input) replace the previous one.
  if (code) state.notices = state.notices.filter((n) => n.code !== code)
  const notice = { id: ++noticeId, level, message, code }
  state.notices = [...state.notices.slice(-2), notice]
  setTimeout(() => dismiss(notice.id), level === 'error' ? 7000 : 4500)
}

export function dismiss(id: number) {
  state.notices = state.notices.filter((n) => n.id !== id)
}

function socketUrl(): string {
  const scheme = location.protocol === 'https:' ? 'wss' : 'ws'
  return `${scheme}://${location.host}/ws`
}

function clearTimers() {
  clearInterval(heartbeat)
  clearTimeout(retryTimer)
  clearTimeout(openTimer)
  heartbeat = undefined
  retryTimer = undefined
  openTimer = undefined
}

function settleActions() {
  for (const { resolve, timer } of pendingActions.values()) {
    clearTimeout(timer)
    resolve({ ok: false, message: 'Lost the connection to the Mac.' })
  }
  pendingActions.clear()
}

function teardown() {
  clearTimers()
  pingSent.clear()
  state.latency = null
  if (ws) {
    ws.onopen = ws.onclose = ws.onmessage = ws.onerror = null
    try {
      ws.close()
    } catch {
      // already closed
    }
    ws = null
  }
  pointer.reset()
  settleActions()
}

/** Connect with the stored token, or with `auth` when pairing. */
export function connect(auth?: AuthRequest) {
  // A pairing in progress (code, PIN or approval) wins over the saved token.
  if (!auth && (ws || retryTimer) && pendingAuth && pendingAuth.method !== 'token') return
  const saved = token.get()
  const request: AuthRequest | null = auth ?? (saved ? { method: 'token', token: saved } : null)
  if (!request) {
    if (!ws) state.status = 'idle'
    return
  }
  pairTries = 0
  open(request)
}

function open(request: AuthRequest) {
  teardown()
  pendingAuth = request
  answered = false
  state.denied = null
  state.byeReason = ''
  // A live session stays 'reconnecting' so the shell, and every view's state, stays up.
  state.status = state.status === 'connected' || state.status === 'reconnecting' ? 'reconnecting' : 'connecting'
  const socket = new WebSocket(socketUrl())
  socket.binaryType = 'arraybuffer'
  ws = socket
  openedAt = Date.now()
  // An unreachable address can leave the socket connecting for a long time.
  openTimer = setTimeout(() => {
    if (ws !== socket) return
    connectionLost()
  }, OPEN_TIMEOUT_MS)
  socket.onopen = () => {
    clearTimeout(openTimer)
    openTimer = undefined
    lastHeard = Date.now()
    // The Mac answers pings while an approval is pending, so a link that dies
    // before the welcome is caught too.
    startHeartbeat()
    const hello: ClientMessage = {
      t: 'hello',
      v: PROTOCOL_VERSION,
      device: deviceInfo(),
      auth: request,
      remember: settings.rememberDevice,
    }
    socket.send(JSON.stringify(hello))
  }
  socket.onmessage = (event) => {
    lastHeard = Date.now()
    answered = true
    if (typeof event.data !== 'string') return
    let message: ServerMessage
    try {
      message = JSON.parse(event.data) as ServerMessage
    } catch {
      return
    }
    handle(message)
  }
  socket.onclose = () => {
    if (ws !== socket) return
    ws = null
    if (state.status === 'denied' || state.status === 'idle') {
      teardown()
      return
    }
    connectionLost()
  }
}

function connectionLost() {
  teardown()
  const request = pendingAuth
  if (!request || request.method === 'token') {
    scheduleReconnect()
    return
  }
  // Until the Mac answers, it hasn't used the code or PIN, so the same one can be tried again.
  if (!answered && ++pairTries < PAIR_ATTEMPTS) {
    retryTimer = setTimeout(() => open(request), PAIR_RETRY_MS)
    return
  }
  pendingAuth = null
  state.status = 'idle'
  if (state.byeReason) return
  if (answered) {
    state.byeReason = 'Lost the connection to the Mac while waiting for approval. Check that this phone is on the same network as the Mac, then try again.'
  } else {
    const next = request.method === 'pair' ? 'scan the QR code again' : 'try again'
    state.byeReason = `Couldn’t reach the Mac. Check that this phone is on the same network as the Mac, then ${next}.`
  }
}

function scheduleReconnect() {
  // Pairing codes and PINs are single-use; only tokens reconnect on their own.
  if (!token.get()) {
    if (state.status !== 'denied') state.status = 'idle'
    return
  }
  state.status = 'reconnecting'
  const delay = BACKOFF_MS[Math.min(state.attempts, BACKOFF_MS.length - 1)]!
  state.attempts++
  clearTimeout(retryTimer)
  retryTimer = setTimeout(() => connect(), delay * (0.8 + Math.random() * 0.4))
}

/** Reconnect now (e.g. when the page becomes visible again). */
export function reconnectSoon() {
  const stale = state.status === 'connected' && Date.now() - lastHeard > DEAD_AFTER_MS
  if (state.status !== 'reconnecting' && !stale) return
  state.attempts = 0
  // visibilitychange, online and pageshow often arrive together; each would
  // otherwise throw away the attempt the previous one just started.
  if (!stale && ws && Date.now() - openedAt < OPEN_TIMEOUT_MS) return
  connect()
}

/** Try the Mac again right away, from a button the person pressed. */
export function retryNow() {
  state.attempts = 0
  connect()
}

export function disconnect(forget: boolean) {
  if (forget) {
    token.set(null)
    lastHost.set('')
    clearAppIcons()
  }
  state.status = 'idle'
  teardown()
  pendingAuth = null
  state.attempts = 0
  // The next Mac has its own apps.
  if (forget) {
    state.apps = []
    state.appsLoaded = false
  }
}

function handle(message: ServerMessage) {
  switch (message.t) {
    case 'welcome': {
      if (message.token) {
        token.set(message.token)
        clearAppIcons()
      }
      state.status = 'connected'
      state.attempts = 0
      state.hostName = message.host.name
      lastHost.set(message.host.name, message.host.homeScreenName)
      state.hostVersion = message.host.version
      state.features = message.features
      state.deck = message.deck
      state.deckRevision = message.deckRevision
      state.volume = message.volume ?? null
      state.paused = message.paused
      state.capsLock = message.capsLock ?? false
      state.sessionKey = message.sessionKey
      labels.value = new LabelMap(message.layout)
      pendingAuth = null
      break
    }
    case 'pending':
      state.status = 'pending'
      break
    case 'denied':
      // Other reasons (a version mismatch after a Mac update, a busy Mac) leave the pairing intact.
      if (pendingAuth?.method === 'token' && message.reason === 'unknown') {
        token.set(null)
        clearAppIcons()
      }
      state.denied = { reason: message.reason, retryAfter: message.retryAfter }
      state.status = message.reason === 'unknown' ? 'idle' : 'denied'
      if (message.reason === 'unknown') state.byeReason = 'This device is no longer paired with the Mac. Pair it again.'
      pendingAuth = null
      teardown()
      break
    case 'pong': {
      const sent = pingSent.get(message.id)
      if (sent !== undefined) {
        const rtt = performance.now() - sent
        state.latency = Math.round(state.latency === null ? rtt : state.latency * 0.7 + rtt * 0.3)
        pingSent.delete(message.id)
      }
      break
    }
    case 'apps':
      state.apps = message.apps
      state.appsLoaded = true
      break
    case 'deck':
      state.deck = message.deck
      state.deckRevision = message.revision
      break
    case 'layout':
      labels.value = new LabelMap(message.layout)
      break
    case 'volume':
      state.volume = { value: message.value, muted: message.muted }
      break
    case 'volumeUnavailable':
      state.volume = null
      break
    case 'paused':
      if (message.paused) pointer.reset()
      state.paused = message.paused
      break
    case 'capsLock':
      state.capsLock = message.on
      break
    case 'features':
      state.features = message.features
      break
    case 'notice':
      notify(message.message, message.level, message.code)
      break
    case 'actionResult': {
      const pending = message.id !== undefined ? pendingActions.get(message.id) : undefined
      if (pending) {
        clearTimeout(pending.timer)
        pendingActions.delete(message.id!)
        pending.resolve({ ok: message.ok, message: message.message })
      } else if (!message.ok && message.message) {
        notify(message.message, 'error')
      }
      break
    }
    case 'bye':
      state.byeReason = message.reason
      // The server has already stopped processing input. Don't wait for TCP close.
      if (message.reconnect) connectionLost()
      else {
        // Disconnected or removed on the Mac: only the person here reconnects.
        teardown()
        state.status = 'idle'
      }
      break
    default:
      break
  }
  for (const listener of listeners) {
    // One failing listener must not keep the message from the rest, such as
    // the one that presses locked modifiers again after a reconnect.
    try {
      listener(message)
    } catch (error) {
      queueMicrotask(() => {
        throw error
      })
    }
  }
}

function startHeartbeat() {
  clearInterval(heartbeat)
  heartbeat = setInterval(() => {
    if (!ws) return
    if (ws.readyState !== WebSocket.OPEN || Date.now() - lastHeard > DEAD_AFTER_MS) {
      // A lost Wi-Fi link can leave a socket stuck open or closing for a minute.
      connectionLost()
      return
    }
    const id = ++pingId
    pingSent.set(id, performance.now())
    if (pingSent.size > 8) pingSent.delete(pingSent.keys().next().value!)
    send({ t: 'ping', id })
  }, HEARTBEAT_MS)
}

export function isOpen(): boolean {
  return ws?.readyState === WebSocket.OPEN && state.status === 'connected'
}

export function send(message: ClientMessage): boolean {
  if (!ws || ws.readyState !== WebSocket.OPEN) return false
  // Input sent mid-handshake can reach the Mac after the welcome, which makes
  // this side forget held keys, so their key ups would never follow.
  if (state.status !== 'connected' && message.t !== 'hello' && message.t !== 'ping') return false
  // Display moves are absolute. Skip intermediate positions on a slow link;
  // the lift includes the final position and must always get through.
  if (ws.bufferedAmount > MOTION_BACKLOG &&
      ((message.t === 'displayTouch' && message.op === 'move') ||
       (message.t === 'displayTransform' && message.phase === 'change'))) return false
  // A click must land where the pointer is now, not before the last frame.
  if (message.t === 'release') pointer.reset()
  else if (message.t !== 'ping' && message.t !== 'hello' && message.t !== 'displayAlive') pointer.flush()
  ws.send(JSON.stringify(message))
  // Invalidate only after sending. Scrolling, pointer motion and local
  // preview gestures leave the current typing context intact.
  if ((message.t === 'button' && message.op !== 'up') ||
      message.t === 'displayTap' ||
      (message.t === 'displayTouch' && (message.op === 'dragStart' || message.op === 'rightClick')) ||
      message.t === 'appAction' ||
      (message.t === 'action' && message.action.kind !== 'media' && message.action.kind !== 'delay'
        && !(message.action.kind === 'system' && message.action.name === 'findPointer'))) {
    caretRevision.value++
  }
  return true
}

export function sendBinary(data: ArrayBuffer): boolean {
  if (!ws || ws.readyState !== WebSocket.OPEN || state.status !== 'connected') return false
  ws.send(data)
  return true
}

function requestAction(makeMessage: (id: number) => ClientMessage, onTimeout: { ok: boolean; message?: string }) {
  const id = ++actionId
  return new Promise<{ ok: boolean; message?: string }>((resolve) => {
    if (!send(makeMessage(id))) {
      resolve({ ok: false, message: 'Not connected to the Mac.' })
      return
    }
    const timer = setTimeout(() => {
      pendingActions.delete(id)
      resolve(onTimeout)
    }, 15000)
    pendingActions.set(id, { resolve, timer })
  })
}

/** A sequence or shell command can still be running after the wait. */
export function runAction(action: Action) {
  return requestAction((id) => ({ t: 'action', action, id }), { ok: true })
}

export function moveWindow(appId: string, displayId: string) {
  return requestAction((id) => ({ t: 'moveWindow', id, appId, displayId }), { ok: false, message: 'The Mac hasn’t confirmed the move.' })
}

const ICON_BUCKETS = [64, 128, 256, 512]

/** The size the Mac serves for a request: the first bucket that fits. */
export function iconPixels(size = 128): number {
  const wanted = Math.round(size * Math.min(devicePixelRatio || 2, 3))
  return ICON_BUCKETS.find(bucket => bucket >= wanted) ?? 512
}

export function iconUrl(appId: string, size = 128): string {
  const params = new URLSearchParams({ id: appId, size: String(iconPixels(size)), k: state.sessionKey })
  return `/api/icon?${params}`
}

/**
 * Pointer and scroll deltas from one burst of touch events are summed and
 * sent together, at most every few milliseconds, and held back while the
 * socket is congested so motion never queues up behind stale packets.
 *
 * Timers rather than animation frames: Low Power Mode and some Android
 * browsers drop frames to 30 per second, which would halve the update rate.
 */
export const pointer = (() => {
  const MIN_GAP_MS = 6
  const MAX_AGE_MS = 100
  let mx = 0
  let my = 0
  let sx = 0
  let sy = 0
  let scrollPhase: number = ScrollPhase.None
  /** Zoom and rotation summed since the last frame, by gesture kind. */
  const gestures = new Map<GestureKind, { phase: number; value: number }>()
  let timer: ReturnType<typeof setTimeout> | undefined
  let queuedAt: number | undefined
  let lastSent = 0

  const reset = () => {
    clearTimeout(timer)
    timer = undefined
    queuedAt = undefined
    mx = my = sx = sy = 0
    scrollPhase = ScrollPhase.None
    gestures.clear()
  }
  const flush = (force = false) => {
    if (queuedAt === undefined) return
    const now = performance.now()
    // Bound a batch from its first sample. A long stall must not replay a
    // pile of motion on recovery, even when a click forces a flush.
    if (!ws || !isOpen() || state.paused || now - queuedAt >= MAX_AGE_MS) {
      reset()
      return
    }
    if (!force && ws.bufferedAmount > MOTION_BACKLOG) {
      timer = setTimeout(() => flush(), 16)
      return
    }
    if (mx !== 0 || my !== 0) sendBinary(encodeMove(mx, my))
    if (scrollPhase !== ScrollPhase.None) sendBinary(encodeScroll(scrollPhase, sx, sy))
    for (const [kind, g] of gestures) sendBinary(encodeGesture(kind, g.phase, g.value))
    reset()
    lastSent = now
  }
  const schedule = () => {
    if (queuedAt !== undefined) return
    if (!isOpen() || state.paused) { reset(); return }
    queuedAt = performance.now()
    const wait = MIN_GAP_MS - (queuedAt - lastSent)
    if (wait <= 0) {
      // After the current event handler, so coalesced samples go out as one.
      queueMicrotask(() => { if (timer === undefined) flush() })
    } else {
      timer = setTimeout(() => flush(), wait)
    }
  }
  return {
    move(dx: number, dy: number) {
      mx += dx
      my += dy
      schedule()
    },
    scroll(phase: number, dx: number, dy: number) {
      if (phase === ScrollPhase.Ended || phase === ScrollPhase.Cancelled) {
        flush(true)
        sendBinary(encodeScroll(phase, 0, 0))
        return
      }
      if (phase === ScrollPhase.Began) {
        flush(true)
        scrollPhase = ScrollPhase.Began
      } else if (scrollPhase === ScrollPhase.None) {
        scrollPhase = ScrollPhase.Changed
      }
      sx += dx
      sy += dy
      schedule()
    },
    fling(vx: number, vy: number) {
      flush(true)
      if (ws && ws.bufferedAmount <= MOTION_BACKLOG) sendBinary(encodeFling(vx, vy))
    },
    /** A zoom or rotation step, or a smart zoom. Steps between frames add up. */
    gesture(kind: GestureKind, phase: number, value: number) {
      if (kind === GestureKind.SmartZoom || phase === ScrollPhase.Ended || phase === ScrollPhase.Cancelled) {
        flush(true)
        sendBinary(encodeGesture(kind, phase, 0))
        return
      }
      if (phase === ScrollPhase.Began) flush(true)
      const pending = gestures.get(kind)
      if (pending) pending.value += value
      else gestures.set(kind, { phase, value })
      schedule()
    },
    touch() {
      sendBinary(encodeTouch())
    },
    /** Send anything pending now, before a discrete event like a click. */
    flush() {
      flush(true)
    },
    reset,
  }
})()

if (typeof document !== 'undefined') {
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'hidden') {
      // Never leave keys or buttons held while the phone is locked.
      send({ t: 'release' })
    } else {
      reconnectSoon()
    }
  })
  addEventListener('online', () => reconnectSoon())
  addEventListener('pageshow', (event) => {
    if (event.persisted) reconnectSoon()
  })
}
