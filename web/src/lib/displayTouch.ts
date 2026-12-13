import { LONG_PRESS_MS, SMART_ZOOM_MS, startsTurn, startsZoom, TAP_MS, TRANSFORM_RATIO, turn } from './gestures'
import { haptic } from './haptics'
import { tapDisplay, touchDisplay, transformDisplay } from './screen'

type Point = { x: number; y: number }
type Project = (x: number, y: number, clamp?: boolean) => Point | undefined
export const TAP_SLOP = 8

interface Contact {
  id: number
  start: Point
  x: number
  y: number
  time: number
  mode: 'tap' | 'touch' | 'mouse' | 'secondary'
  held: boolean
  moving: boolean
}

/** A second finger takes over from this contact, including a pending hold. */
export function createDisplayContact(project: Project, mark: (x: number, y: number) => void) {
  let contact: Contact | undefined
  let hold: ReturnType<typeof setTimeout> | undefined
  let frame: number | undefined
  let pending: Point | undefined

  function clear() {
    clearTimeout(hold)
    if (frame !== undefined) cancelAnimationFrame(frame)
    frame = undefined
    pending = undefined
    contact = undefined
  }

  function cancel() {
    if (contact?.moving) touchDisplay('cancel', contact.start.x, contact.start.y)
    clear()
  }

  function begin(event: PointerEvent, start: Point, gestures: boolean) {
    const primary = event.pointerType === 'mouse' || event.pointerType === 'pen' ? 'mouse' : 'touch'
    const mode = !gestures ? 'tap' : event.button === 2 ? 'secondary' : primary
    const { clientX: x, clientY: y, pointerId: id, timeStamp: time } = event
    contact = { id, start, x, y, time, mode, held: false, moving: false }
    if (mode === 'touch') {
      // Wait for movement or lift to distinguish dragging from a context menu.
      hold = setTimeout(() => {
        if (!contact) return
        contact.held = true
        mark(x, y)
        haptic('medium')
      }, LONG_PRESS_MS)
    }
  }

  function move(event: PointerEvent) {
    if (!contact || contact.id !== event.pointerId) return false
    if (!contact.moving) {
      if (Math.hypot(event.clientX - contact.x, event.clientY - contact.y) <= TAP_SLOP) return true
      clearTimeout(hold)
      if (contact.mode === 'tap' || contact.mode === 'secondary') {
        clear()
        return false
      }
      const drag = contact.mode === 'mouse' || contact.held || event.timeStamp - contact.time >= LONG_PRESS_MS
      if (!touchDisplay(drag ? 'dragStart' : 'scrollStart', contact.start.x, contact.start.y)) {
        clear()
        return true
      }
      contact.moving = true
    }
    // Fast pens and touchscreens can produce several samples per paint.
    pending = { x: event.clientX, y: event.clientY }
    frame ??= requestAnimationFrame(() => {
      frame = undefined
      const point = pending && project(pending.x, pending.y, true)
      if (point) touchDisplay('move', point.x, point.y)
    })
    return true
  }

  function finish(event: PointerEvent) {
    if (!contact || contact.id !== event.pointerId) return
    if (event.type !== 'pointerup') { cancel(); return }
    const { x, y, time, held, mode, moving } = contact
    const point = project(event.clientX, event.clientY, moving)
    if (!point) { cancel(); return }
    clear()
    if (moving) {
      touchDisplay('end', point.x, point.y)
      return
    }
    if (Math.hypot(event.clientX - x, event.clientY - y) > TAP_SLOP) return
    const long = held || event.timeStamp - time >= LONG_PRESS_MS
    if (mode === 'tap' && long) return
    const secondary = mode === 'secondary' || (mode === 'touch' && long)
    const sent = secondary ? touchDisplay('rightClick', point.x, point.y) : tapDisplay(point.x, point.y)
    if (sent) {
      mark(event.clientX, event.clientY)
      if (!held) haptic('select')
    }
  }

  return { begin, move, finish, cancel }
}

function geometry(a: Point, b: Point) {
  const dx = b.x - a.x
  const dy = b.y - a.y
  return {
    x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, dx, dy,
    distance: Math.hypot(dx, dy), angle: Math.atan2(dy, dx) * 180 / Math.PI,
  }
}

/** Both fingers report separately. Decide once per frame, not halfway through
 * a two-finger scroll when the first report alone looks like a twist. */
export function createDisplayPair(project: Project, mark: (x: number, y: number) => void) {
  let start: ReturnType<typeof geometry>
  let anchor: Point | undefined
  let started: number
  let mode: 'pending' | 'scroll' | 'transform'
  let moved = false
  let zooming = false
  let turning = false
  let angle = 0
  let degrees = 0
  let lastTap: (Point & { time: number }) | undefined
  let frame: number | undefined
  let latest: [Point, Point]

  function clear() {
    if (frame !== undefined) cancelAnimationFrame(frame)
    frame = undefined
    anchor = undefined
  }

  function cancel() {
    if (anchor && mode !== 'pending') touchDisplay('cancel', anchor.x, anchor.y)
    lastTap = undefined
    clear()
  }

  function begin(a: Point, b: Point, time: number) {
    start = geometry(a, b)
    if (start.distance < TAP_SLOP || !project(a.x, a.y) || !project(b.x, b.y)) { cancel(); return }
    anchor = project(start.x, start.y)
    started = time
    mode = 'pending'
    moved = false
    zooming = turning = false
    angle = start.angle
    degrees = 0
    latest = [a, b]
  }

  function sample(end: boolean) {
    if (!anchor) return
    const p = geometry(...latest)
    const shared = Math.hypot(p.x - start.x, p.y - start.y)
    const relative = Math.hypot(p.dx - start.dx, p.dy - start.dy)
    if (mode === 'pending') {
      if (Math.max(shared, relative) < TAP_SLOP) return
      moved = true
      lastTap = undefined
      if (relative < shared * TRANSFORM_RATIO) {
        if (!touchDisplay('scrollStart', anchor.x, anchor.y)) { clear(); return }
        mode = 'scroll'
      }
    }
    if (mode === 'scroll') {
      const point = project(p.x, p.y, true)
      if (!point) { cancel(); return }
      touchDisplay(end ? 'end' : 'move', point.x, point.y)
      return
    }

    // A picture quarter-turn preserves angles and scale. Only the midpoint
    // needs projecting; Mac rotation is positive counterclockwise.
    if (p.distance >= TAP_SLOP) {
      degrees -= turn(angle, p.angle)
      angle = p.angle
    }
    const radial = Math.abs(p.distance - start.distance)
    const twist = Math.abs(degrees) * Math.PI * start.distance / 180
    // After a decisive turn the fingers may spread without untwisting, or
    // vice versa. Don't make a second axis compete with past motion.
    const deciding = mode === 'pending'
    zooming ||= startsZoom(radial, deciding ? twist : 0, shared)
    turning ||= startsTurn(deciding ? radial : 0, twist, shared, degrees)
    if (!zooming && !turning) return
    const scale = zooming ? Math.max(TAP_SLOP, p.distance) / start.distance : 1
    const rotation = turning ? degrees : 0
    if (mode === 'pending') {
      if (!transformDisplay('begin', anchor, scale, rotation)) { clear(); return }
      mode = 'transform'
      if (!end) return
    }
    transformDisplay(end ? 'end' : 'change', anchor, scale, rotation)
  }

  function move(a: Point, b: Point) {
    if (!anchor) return
    latest = [a, b]
    frame ??= requestAnimationFrame(() => { frame = undefined; sample(false) })
  }

  function finish(a: Point, b: Point, time: number) {
    latest = [a, b]
    sample(true)
    if (anchor && !moved && time - started <= TAP_MS * 1.4) {
      if (lastTap && time - lastTap.time <= SMART_ZOOM_MS && Math.hypot(start.x - lastTap.x, start.y - lastTap.y) <= 40) {
        if (touchDisplay('smartZoom', anchor.x, anchor.y)) {
          mark(start.x, start.y)
          haptic('select')
        }
        lastTap = undefined
      } else {
        lastTap = { x: start.x, y: start.y, time }
      }
    } else {
      lastTap = undefined
    }
    clear()
  }

  return { begin, move, finish, cancel }
}
