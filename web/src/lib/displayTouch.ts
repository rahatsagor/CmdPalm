import { LONG_PRESS_MS } from './gestures'
import { haptic } from './haptics'
import { tapDisplay, touchDisplay } from './screen'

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

/** One contact controls the Mac. The viewer takes over when a second finger lands. */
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
