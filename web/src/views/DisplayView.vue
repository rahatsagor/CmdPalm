<script setup lang="ts">
import { Eye, Grip, Hand, LocateFixed, Maximize, Minimize, Monitor, Pin, Play, RefreshCw, RotateCcwSquare, RotateCwSquare, Settings2, Square, X, ZoomIn, ZoomOut } from '@lucide/vue'
import { computed, nextTick, onActivated, onBeforeUnmount, onDeactivated, onMounted, reactive, ref, watch, watchPostEffect } from 'vue'
import DisplayPreferences from '@/components/DisplayPreferences.vue'
import ScrollRail from '@/components/ScrollRail.vue'
import Segmented from '@/components/Segmented.vue'
import Sheet from '@/components/Sheet.vue'
import TrackpadSurface from '@/components/TrackpadSurface.vue'
import { notify, state as connection } from '@/lib/connection'
import { viewerFullscreen as fullView } from '@/lib/display'
import { createDisplayContact, createDisplayPair, TAP_SLOP } from '@/lib/displayTouch'
import { releaseHardwareKeys } from '@/lib/hardware'
import { releaseAll } from '@/lib/input'
import { activeTrackpad } from '@/lib/layout'
import { activateScreen, cancelAccessRequest, deactivateScreen, focusDisplay, playViewing, refreshDisplays, requestScreenAccess, screen, selectedDisplay, startViewing, stopViewing } from '@/lib/screen'
import { settings } from '@/lib/settings'
import KeyboardView from './KeyboardView.vue'

const props = defineProps<{ floating?: boolean; pinned?: boolean }>()
const emit = defineEmits<{ 'update:pinned': [pinned: boolean]; expand: [] }>()

const video = ref<HTMLVideoElement>()
const picture = ref<HTMLCanvasElement>()
const displayArea = ref<HTMLElement>()
const body = ref<HTMLElement>()
const preview = ref<HTMLElement>()
const panel = ref<HTMLElement>()
const options = ref(false)
const floatingCard = computed(() => props.floating && !fullView.value)
const size = reactive({ width: 0, height: 0 })
const zoom = ref(1)
const pan = reactive({ x: 0, y: 0 })
const rotation = ref(0)
const sideways = computed(() => rotation.value % 180 !== 0)
let observer: ResizeObserver | undefined
const pointers = new Map<number, { x: number; y: number }>()
const contact = createDisplayContact(pointOnDisplay, markTouch)
const pair = createDisplayPair(pointOnDisplay, markTouch)
let firstTouchAt: number | undefined
let gesture: { distance: number; zoom: number; x: number; y: number } | undefined
let fullscreenOpener: HTMLElement | null = null
let fullscreenObserver: MutationObserver | undefined
const outsideFullscreen = new Map<HTMLElement, string | null>()

type Point = { x: number; y: number }
const defaultInset = { left: 12, right: 12, top: 12, bottom: 12 }
const PAD_GAP = 4
// On a short pad, fit the three controls and a picture tap side by side.
const MIN_CARD_WIDTH = 4 * 44 + 2
const MIN_CARD_HEIGHT = 44 + 2
const FLOAT_STEP = 32
const floatPosition = ref<Point>({ x: 1, y: 1 })
let floatDrag: { id: number; pointer: Point; origin: Point; travel: Point; moved: boolean } | undefined
let skipFloatClick = false
const floatInset = ref(defaultInset)
// Measure the pad instead of guessing the height of the typing panel. Keep
// the video in its own view so switching tabs never reattaches the stream.
watchPostEffect((cleanup) => {
  const parent = floatingCard.value ? panel.value?.offsetParent : null
  const pad = activeTrackpad.value
  if (!(parent instanceof HTMLElement) || !pad || !parent.contains(pad)) {
    floatInset.value = defaultInset
    return
  }
  const measure = () => {
    const frame = parent.getBoundingClientRect()
    const area = pad.getBoundingClientRect()
    if (area.width < MIN_CARD_WIDTH + 2 * PAD_GAP) { floatInset.value = defaultInset; return }
    const top = Math.max(0, area.top - frame.top + PAD_GAP)
    floatInset.value = {
      left: Math.max(PAD_GAP, area.left - frame.left + PAD_GAP),
      right: Math.max(PAD_GAP, frame.right - area.right + PAD_GAP),
      top,
      bottom: Math.max(0, Math.min(frame.bottom - area.bottom + PAD_GAP, frame.height - top - MIN_CARD_HEIGHT)),
    }
  }
  measure()
  const observer = new ResizeObserver(measure)
  observer.observe(parent)
  observer.observe(pad)
  cleanup(() => observer.disconnect())
})
const floatStyle = computed(() => {
  const { x, y } = floatPosition.value
  const { left, right, top, bottom } = floatInset.value
  const width = `calc(100% - ${left + right}px)`
  const height = `calc(100% - ${top + bottom}px)`
  // With aspect-ratio, WebKit also shrinks the width to match max-height,
  // which can leave the picture completely covered by the buttons.
  const cardWidth = `clamp(${MIN_CARD_WIDTH}px, 48vw, 240px)`
  // Anchor to a fraction of the available space so rotation keeps the preview in bounds.
  return {
    left: `calc(${left}px + ${width} * ${x})`,
    top: `calc(${top}px + ${height} * ${y})`,
    transform: `translate(${-100 * x}%, ${-100 * y}%)`,
    width: cardWidth,
    height: `calc(${cardWidth} * 9 / 16)`,
    maxWidth: width,
    maxHeight: height,
  }
})

const streaming = computed(() => screen.status === 'connecting' || screen.status === 'live')
const live = computed(() => screen.status === 'live')
const touchUnavailable = computed(() => {
  if (!connection.features.displayTap) return 'Update CmdPalm on the Mac to click on the picture.'
  if (!connection.features.permission) return 'Allow CmdPalm in System Settings → Privacy & Security → Accessibility on the Mac.'
  return ''
})
const directTap = computed(() => live.value && !floatingCard.value && !options.value && !screen.message && !touchUnavailable.value
  && (fullView.value ? settings.fullscreenTouch : settings.displayTapToClick))
const gestures = computed(() => directTap.value && fullView.value && !!connection.features.displayTouch)
const macGestures = computed(() => gestures.value && !!connection.features.displayTransform)
const touchHint = ref('')
const touchMark = ref<Point>()
let hintTimer: ReturnType<typeof setTimeout> | undefined
let markTimer: ReturnType<typeof setTimeout> | undefined

function showHint(text: string) {
  clearTimeout(hintTimer)
  touchHint.value = text
  hintTimer = setTimeout(() => { touchHint.value = '' }, 3200)
}

function toggleTouch() {
  if (touchUnavailable.value) { showHint(touchUnavailable.value); return }
  settings.fullscreenTouch = !settings.fullscreenTouch
  if (!settings.fullscreenTouch) showHint('View only. Keys stay on this device. Pinch to zoom and drag to pan.')
  else if (macGestures.value) showHint('Pinch or turn two fingers to zoom or rotate on the Mac. Swipe to scroll. Hold to right-click or drag.')
  else if (gestures.value) showHint('Swipe to scroll. Hold to right-click or drag. Use two fingers to pan and zoom.')
  else showHint('Tap the picture to click on the Mac.')
}

function markTouch(x: number, y: number) {
  if (!settings.showTouches || !preview.value) return
  const bounds = preview.value.getBoundingClientRect()
  touchMark.value = { x: x - bounds.left, y: y - bounds.top }
  clearTimeout(markTimer)
  markTimer = setTimeout(() => { touchMark.value = undefined }, 240)
}

function clearFeedback() {
  clearTimeout(hintTimer)
  clearTimeout(markTimer)
  touchMark.value = undefined
  touchHint.value = ''
}

const wide = computed(() => size.width >= (settings.displayControls === 'trackpad' ? 440 : 640) && size.width > size.height * 1.3)
const display = computed(selectedDisplay)
const previewLength = computed(() => {
  const available = wide.value ? size.width : size.height
  const controls = wide.value ? (settings.displayControls === 'keyboard' ? 260 : 120) : (settings.displayControls === 'keyboard' ? 176 : 96)
  return Math.max(0, Math.min(available - 48, Math.max(64, Math.min(available * settings.displaySplit, available - controls - 8))))
})
const previewStyle = computed(() => settings.displayControls === 'view' ? { flex: '1 1 0%' } : { flex: `0 0 ${previewLength.value}px` })
const controlsHeight = computed(() => wide.value ? size.height : Math.max(0, size.height - previewLength.value - 8))
const compactPreview = computed(() => !fullView.value && settings.displayControls !== 'view'
  && (wide.value ? size.height < 140 || previewLength.value < 200 : previewLength.value < 140))
const media = reactive({ width: 0, height: 0 })
const previewSize = reactive({ width: 0, height: 0 })
const orientedSize = computed(() => sideways.value ? { width: media.height, height: media.width } : media)
const mediaStyle = computed(() => {
  if (floatingCard.value) return
  const transform = `translate(${pan.x}px, ${pan.y}px) rotate(${rotation.value}deg) scale(${zoom.value})`
  if (!sideways.value) return { transform }
  // Give object-contain the long edge of the phone before turning the picture.
  return {
    position: 'absolute' as const, top: '50%', left: '50%', maxWidth: 'none',
    width: `${previewSize.height}px`, height: `${previewSize.width}px`,
    transform: `translate(-50%, -50%) ${transform}`,
  }
})
function fitScale(width: number, height: number) {
  return Math.min(width / orientedSize.value.width, height / orientedSize.value.height)
}
const maxZoom = computed(() => {
  const floor = screen.original ? 8 : 4
  const ceiling = screen.original ? 12 : 8
  if (!media.width || !media.height || !previewSize.width || !previewSize.height) return floor
  const fit = fitScale(previewSize.width, previewSize.height)
  if (!Number.isFinite(fit) || fit <= 0) return floor
  return Math.max(floor, Math.min(ceiling, Math.round((4 / fit) * 10) / 10))
})
const mode = computed({ get: () => settings.displayControls, set: value => { releaseAll(); settings.displayControls = value } })
const placeholder = computed(() => {
  if (screen.status === 'loading') return 'Finding displays…'
  if (screen.needsPlay) return 'Tap to show the display'
  if (screen.status === 'connecting') return screen.original ? 'Connecting HD view…' : 'Connecting video…'
  if (screen.message) return screen.message
  if (display.value) return 'Start viewing to see this display.'
  return 'Choose a display to start viewing.'
})

function activate() { if (video.value) activateScreen(video.value, picture.value) }
function restoreInert(element: HTMLElement, previous: string | null) {
  if (previous === null) element.removeAttribute('inert')
  else element.setAttribute('inert', previous)
}
function isolateFullscreen() {
  if (!fullView.value || !displayArea.value || !screen.active) return
  // Responsive navigation can be replaced while rotating. Do not retain
  // detached controls or leave cached elements inert when they return.
  for (const [element, previous] of outsideFullscreen) {
    if (!element.isConnected) { restoreInert(element, previous); outsideFullscreen.delete(element) }
  }
  let branch: HTMLElement = displayArea.value
  while (branch.parentElement && branch !== document.body) {
    for (const sibling of branch.parentElement.children) {
      if (sibling instanceof HTMLElement && sibling !== branch && !outsideFullscreen.has(sibling)) {
        outsideFullscreen.set(sibling, sibling.getAttribute('inert'))
        sibling.setAttribute('inert', '')
      }
    }
    branch = branch.parentElement
  }
}
function enterFullscreen() {
  if (fullView.value) return
  releaseAll()
  fullscreenOpener = document.activeElement instanceof HTMLElement ? document.activeElement : null
  fullView.value = true
  options.value = false
  const element = displayArea.value
  // Also dismiss a phone keyboard and keep focus out of controls hidden by
  // the viewport fallback, where the browser does not isolate fullscreen.
  element?.focus({ preventScroll: true })
  void nextTick(() => {
    if (!fullView.value || !element || !screen.active) return
    isolateFullscreen()
    fullscreenObserver = new MutationObserver(isolateFullscreen)
    fullscreenObserver.observe(document.body, { childList: true, subtree: true })
  })
  if (element?.requestFullscreen && document.fullscreenEnabled) {
    void element.requestFullscreen().then(() => {
      if (!fullView.value || !screen.active || !streaming.value) {
        if (document.fullscreenElement === element) void document.exitFullscreen().catch(() => {})
      }
    }).catch(() => {})
  }
}
function leaveFullscreen(restoreFocus = true) {
  const wasFull = fullView.value
  resetGesture()
  clearFeedback()
  fullView.value = false
  if (rotation.value) rotateDisplay(0)
  fullscreenObserver?.disconnect(); fullscreenObserver = undefined
  for (const [element, previous] of outsideFullscreen) restoreInert(element, previous)
  outsideFullscreen.clear()
  if (document.fullscreenElement === displayArea.value) void document.exitFullscreen().catch(() => {})
  const opener = fullscreenOpener
  if (wasFull && restoreFocus && opener) {
    // The card's controls are hidden until Vue restores the small preview.
    void nextTick(() => { if (!fullView.value && opener.isConnected) opener.focus({ preventScroll: true }) })
  }
  fullscreenOpener = null
}
function fullscreenChanged() { if (document.fullscreenElement !== displayArea.value) leaveFullscreen() }
function fullscreenKeys(event: KeyboardEvent) {
  if (!fullView.value) return
  // The hardware keyboard also forwards Caps Lock on keyup in some browsers.
  if (!directTap.value) event.stopPropagation()
  if (event.type === 'keyup') return
  if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); leaveFullscreen() }
  else if (['Enter', ' ', 'Tab'].includes(event.key) && !event.altKey && !event.ctrlKey && !event.metaKey && event.target instanceof Element && displayArea.value?.contains(event.target) && event.target.closest('button')) {
    // Explicitly focused viewer buttons use the browser's keyboard actions.
    // Other hardware keyboard input can still be sent to the Mac.
    event.stopPropagation()
  }
}
onMounted(() => {
  observer = new ResizeObserver(entries => {
    for (const entry of entries) {
      const target = entry.target === preview.value ? previewSize : size
      if (target === previewSize) resetGesture()
      target.width = entry.contentRect.width
      target.height = entry.contentRect.height
    }
    clampPan()
  })
  if (body.value) observer.observe(body.value)
  if (preview.value) observer.observe(preview.value)
  document.addEventListener('fullscreenchange', fullscreenChanged)
  addEventListener('keydown', fullscreenKeys, true)
  addEventListener('keyup', fullscreenKeys, true)
  addEventListener('blur', resetGesture)
  activate()
})
onActivated(activate)
onDeactivated(() => { options.value = false; leaveFullscreen(false); deactivateScreen() })
onBeforeUnmount(() => {
  leaveFullscreen(false); observer?.disconnect(); deactivateScreen()
  document.removeEventListener('fullscreenchange', fullscreenChanged)
  removeEventListener('keydown', fullscreenKeys, true)
  removeEventListener('keyup', fullscreenKeys, true)
  removeEventListener('blur', resetGesture)
})

function resetGesture() { pointers.clear(); gesture = undefined; contact.cancel(); pair.cancel() }
function resetZoom() { zoom.value = 1; pan.x = 0; pan.y = 0; resetGesture() }
function rotateDisplay(degrees: number) {
  rotation.value = (degrees + 360) % 360
  resetZoom()
}
watch([directTap, gestures, macGestures], ([enabled]) => {
  resetGesture()
  clearFeedback()
  if (fullView.value && !enabled) releaseHardwareKeys()
}, { flush: 'sync' })
watch(() => [settings.displayId, settings.displayQuality], () => { stopViewing(); resetZoom() }, { flush: 'sync' })
watch(() => screen.status, (status) => {
  if (status !== 'live') resetZoom()
  if (!streaming.value) {
    leaveFullscreen()
    if (props.floating && screen.message && connection.status === 'connected' && !connection.paused && document.visibilityState === 'visible') {
      notify(screen.message, 'warning', 'display')
    }
    if (props.pinned) emit('update:pinned', false)
  }
})
watch(() => props.floating, () => { options.value = false; leaveFullscreen(false) })
watch([floatingCard, fullView], () => {
  floatDrag = undefined
  skipFloatClick = false
  resetGesture()
  void nextTick(clampPan)
})
watch(() => [settings.displayControls, settings.displaySplit], () => { void nextTick(clampPan) })

function floatTravel(): Point {
  const element = panel.value
  const parent = element?.offsetParent
  if (!element || !(parent instanceof HTMLElement)) return { x: 0, y: 0 }
  const { left, right, top, bottom } = floatInset.value
  return {
    x: Math.max(0, parent.clientWidth - element.offsetWidth - left - right),
    y: Math.max(0, parent.clientHeight - element.offsetHeight - top - bottom),
  }
}

function moveFloatingPreview(origin: Point, travel: Point, dx: number, dy: number) {
  const clamp = (position: number) => Math.max(0, Math.min(1, position))
  floatPosition.value = {
    x: travel.x ? clamp(origin.x + dx / travel.x) : origin.x,
    y: travel.y ? clamp(origin.y + dy / travel.y) : origin.y,
  }
}

function grabFloatingPreview(event: PointerEvent) {
  if (event.button !== 0 || floatDrag) return
  skipFloatClick = false
  floatDrag = {
    id: event.pointerId,
    pointer: { x: event.clientX, y: event.clientY },
    origin: floatPosition.value,
    travel: floatTravel(),
    moved: false,
  }
  // Touch already has implicit capture. Keep the native tap on its own button.
  if (event.pointerType === 'mouse') (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId)
}

function dragFloatingPreview(event: PointerEvent) {
  if (!floatDrag || floatDrag.id !== event.pointerId) return
  const dx = event.clientX - floatDrag.pointer.x
  const dy = event.clientY - floatDrag.pointer.y
  if (!floatDrag.moved && Math.hypot(dx, dy) <= TAP_SLOP) return
  floatDrag.moved = true
  moveFloatingPreview(floatDrag.origin, floatDrag.travel, dx, dy)
}

function releaseFloatingPreview(event: PointerEvent) {
  if (!floatDrag || floatDrag.id !== event.pointerId) return
  if (event.type === 'pointerup') dragFloatingPreview(event)
  skipFloatClick = floatDrag.moved || event.type !== 'pointerup'
  floatDrag = undefined
}

function activateFloatingPreview(event: MouseEvent, action: 'expand' | 'move') {
  const pointerClick = event.detail > 0 || (event instanceof PointerEvent && event.pointerType)
  const dragged = skipFloatClick && pointerClick
  skipFloatClick = false
  if (dragged || floatDrag) return
  if (action === 'expand') {
    emit('expand')
  } else {
    // Cycle clockwise, skipping corners that coincide when the phone
    // keyboard leaves only enough room to move sideways.
    const { x, y } = floatPosition.value
    const travel = floatTravel()
    if (travel.y <= TAP_SLOP) floatPosition.value = { x: x < 0.5 ? 1 : 0, y }
    else if (travel.x <= TAP_SLOP) floatPosition.value = { x, y: y < 0.5 ? 1 : 0 }
    else floatPosition.value = { x: y < 0.5 ? 1 : 0, y: x < 0.5 ? 0 : 1 }
  }
}

const floatDirections = new Map<string, Point>([
  ['ArrowLeft', { x: -FLOAT_STEP, y: 0 }],
  ['ArrowRight', { x: FLOAT_STEP, y: 0 }],
  ['ArrowUp', { x: 0, y: -FLOAT_STEP }],
  ['ArrowDown', { x: 0, y: FLOAT_STEP }],
])
function moveFloatingWithKeys(event: KeyboardEvent) {
  const direction = floatDirections.get(event.key)
  if (!direction || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return
  event.preventDefault()
  event.stopPropagation()
  moveFloatingPreview(floatPosition.value, floatTravel(), direction.x, direction.y)
}

function chooseDisplay(id: string) {
  if (id === settings.displayId) return
  const resume = streaming.value
  settings.displayId = id
  if (resume) void startViewing()
}
function quality(value: typeof settings.displayQuality) {
  const resume = streaming.value && value !== settings.displayQuality
  settings.displayQuality = value
  options.value = false
  if (resume) void startViewing()
}

function clampPan() {
  const element = preview.value
  const width = screen.original ? picture.value?.width : video.value?.videoWidth
  const height = screen.original ? picture.value?.height : video.value?.videoHeight
  if (media.width !== width || media.height !== height) resetGesture()
  media.width = width || 0
  media.height = height || 0
  if (floatingCard.value) return
  if (!element || !width || !height) { pan.x = 0; pan.y = 0; return }
  if (zoom.value > maxZoom.value) zoom.value = maxZoom.value
  const scale = fitScale(element.clientWidth, element.clientHeight) * zoom.value
  const x = Math.max(0, (orientedSize.value.width * scale - element.clientWidth) / 2)
  const y = Math.max(0, (orientedSize.value.height * scale - element.clientHeight) / 2)
  pan.x = Math.min(x, Math.max(-x, pan.x))
  pan.y = Math.min(y, Math.max(-y, pan.y))
}

function changeZoom(value: number) { resetGesture(); zoom.value = Math.max(1, Math.min(maxZoom.value, value)); clampPan() }

/** Pan stays in phone coordinates. Undo the turn around the picture's center
 * before normalizing a tap against the Mac's unrotated pixels. */
function pointOnDisplay(clientX: number, clientY: number, clamp = false) {
  const bounds = preview.value?.getBoundingClientRect()
  if (!bounds || !media.width || !media.height) return
  const scale = fitScale(bounds.width, bounds.height) * zoom.value
  if (!Number.isFinite(scale) || scale <= 0) return
  let dx = (clientX - bounds.left - bounds.width / 2 - pan.x) / scale
  let dy = (clientY - bounds.top - bounds.height / 2 - pan.y) / scale
  switch (rotation.value) {
    case 90: [dx, dy] = [dy, -dx]; break
    case 180: [dx, dy] = [-dx, -dy]; break
    case 270: [dx, dy] = [-dy, dx]; break
  }
  const x = 0.5 + dx / media.width
  const y = 0.5 + dy / media.height
  if (x >= 0 && x < 1 && y >= 0 && y < 1) return { x, y }
  // Only an already active gesture may reach the edge from outside.
  if (clamp) return { x: Math.max(0, Math.min(1 - Number.EPSILON, x)), y: Math.max(0, Math.min(1 - Number.EPSILON, y)) }
}

function beginPictureGesture() {
  const points = [...pointers.values()]
  const a = points[0]
  const b = points[1]
  if (a && b) gesture = { distance: Math.max(1, Math.hypot(b.x - a.x, b.y - a.y)), zoom: zoom.value, x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }
  else gesture = undefined
}
function down(event: PointerEvent) {
  if (floatingCard.value || !live.value || (event.target as HTMLElement).closest('button')) return
  if (event.button !== 0 && !(event.button === 2 && gestures.value)) return
  const point = pointers.size === 0 && pointOnDisplay(event.clientX, event.clientY)
  if (!pointers.size) firstTouchAt = point && event.pointerType === 'touch' ? event.timeStamp : undefined
  if (pointers.size) contact.cancel()
  else if (point && directTap.value) contact.begin(event, point, gestures.value)
  else if (point && fullView.value && !screen.message) {
    showHint(touchUnavailable.value || 'Tap View only below to turn Mac control back on.')
  }
  pointers.set(event.pointerId, { x: event.clientX, y: event.clientY })
  ;(event.currentTarget as HTMLElement).setPointerCapture(event.pointerId)
  if (!macGestures.value) { beginPictureGesture(); return }
  if (pointers.size < 2) return
  const [a, b] = pointers.values()
  if (pointers.size === 2 && a && b && firstTouchAt !== undefined && event.pointerType === 'touch') {
    pair.begin(a, b, firstTouchAt)
  } else {
    pair.cancel()
  }
}
function move(event: PointerEvent) {
  const previous = pointers.get(event.pointerId)
  if (!previous) return
  pointers.set(event.pointerId, { x: event.clientX, y: event.clientY })
  if (contact.move(event)) return
  const [a, b] = pointers.values()
  if (macGestures.value) {
    if (a && b) pair.move(a, b)
    return
  }
  if (gesture && a && b) {
    const x = (a.x + b.x) / 2
    const y = (a.y + b.y) / 2
    const bounds = preview.value!.getBoundingClientRect()
    const centerX = bounds.left + bounds.width / 2
    const centerY = bounds.top + bounds.height / 2
    const nextZoom = Math.max(1, Math.min(maxZoom.value, gesture.zoom * Math.hypot(b.x - a.x, b.y - a.y) / gesture.distance))
    // Keep the content under the pinch midpoint in place as zoom changes.
    pan.x = x - centerX - (gesture.x - centerX - pan.x) * nextZoom / zoom.value
    pan.y = y - centerY - (gesture.y - centerY - pan.y) * nextZoom / zoom.value
    zoom.value = nextZoom
    gesture.x = x
    gesture.y = y
  } else if (zoom.value > 1) {
    pan.x += event.clientX - previous.x
    pan.y += event.clientY - previous.y
  }
  clampPan()
}
function up(event: PointerEvent) {
  if (!pointers.has(event.pointerId)) return
  if (macGestures.value && pointers.size > 1) {
    if (event.type !== 'pointerup' || pointers.size !== 2) pair.cancel()
    else {
      pointers.set(event.pointerId, { x: event.clientX, y: event.clientY })
      const [a, b] = pointers.values()
      if (a && b) pair.finish(a, b, event.timeStamp)
    }
    firstTouchAt = undefined
  } else if (firstTouchAt !== undefined) pair.cancel()
  pointers.delete(event.pointerId)
  contact.finish(event)
  if (!macGestures.value) beginPictureGesture()
}
</script>

<template>
  <div
    ref="panel"
    class="flex min-h-0 flex-col"
    :class="{
      'absolute z-[9] overflow-hidden rounded-2xl border border-line-strong bg-black shadow-xl': floatingCard,
      'absolute inset-0': floating && fullView,
      'h-full gap-2 px-2 pt-1 pb-2': !floating,
    }"
    :style="floatingCard ? floatStyle : undefined"
  >
    <div v-if="!floating" class="flex shrink-0 items-center gap-1.5">
      <Monitor :size="19" class="ml-1 shrink-0 text-muted" aria-hidden="true" />
      <select
        v-if="screen.displays.length > 1 || (screen.displays.length && !display)"
        :value="display ? settings.displayId : ''"
        class="h-11 min-w-0 flex-1 rounded-xl bg-surface-2 px-2 text-[14px] font-medium"
        aria-label="Mac display"
        @change="chooseDisplay(($event.target as HTMLSelectElement).value)"
      >
        <option v-if="!display" value="" disabled>Choose a display</option>
        <option v-for="source in screen.displays" :key="source.id" :value="source.id">{{ source.name }} · {{ source.width }} × {{ source.height }}</option>
      </select>
      <span v-else class="min-w-0 flex-1 truncate px-1 text-[14px] font-medium">{{ display?.name || 'Display' }}</span>
      <button
        type="button"
        class="grid size-11 shrink-0 place-items-center rounded-xl text-muted active:bg-surface-3 disabled:opacity-40"
        :disabled="screen.status === 'loading' || connection.status !== 'connected'"
        aria-label="Refresh displays"
        @click="refreshDisplays"
      ><RefreshCw :size="17" :class="{ 'animate-spin': screen.status === 'loading' }" /></button>
      <button
        v-if="streaming"
        type="button"
        class="flex h-11 shrink-0 items-center gap-1.5 rounded-xl bg-surface-3 px-3 text-[13px] font-semibold"
        @click="stopViewing()"
      ><Square :size="14" />Stop</button>
      <button
        v-else
        type="button"
        class="flex h-11 shrink-0 items-center gap-1.5 rounded-xl bg-accent px-3 text-[13px] font-semibold text-accent-text disabled:opacity-40"
        :disabled="!display || screen.status === 'loading' || connection.paused || connection.status !== 'connected'"
        @click="startViewing"
      ><Play :size="15" />View</button>
      <button
        v-if="live"
        type="button"
        class="grid size-11 shrink-0 place-items-center rounded-xl"
        :class="pinned ? 'bg-accent-soft text-accent' : 'text-muted active:bg-surface-3'"
        aria-label="Keep preview on other tabs"
        :title="pinned ? 'Unpin floating preview' : 'Keep preview on other tabs'"
        :aria-pressed="Boolean(pinned)"
        @click="emit('update:pinned', !pinned)"
      ><Pin :size="18" /></button>
    </div>

    <div v-if="!floating" class="flex shrink-0 items-center gap-2">
      <Segmented
        v-model="mode"
        class="min-w-0 flex-1 py-0!"
        label=""
        :options="[{ value: 'view', label: 'View' }, { value: 'trackpad', label: 'Trackpad' }, { value: 'keyboard', label: 'Keyboard' }]"
        aria-label="Controls below the display"
        :keyboard-navigation="false"
      />
      <button v-if="live" type="button" class="grid size-11 shrink-0 place-items-center rounded-xl text-muted active:bg-surface-3" aria-label="Fullscreen display" @click="enterFullscreen" @keydown.enter.prevent="enterFullscreen" @keydown.space.prevent="enterFullscreen"><Maximize :size="19" /></button>
      <button type="button" class="grid size-11 shrink-0 place-items-center rounded-xl text-muted active:bg-surface-3" aria-label="Display options" @click="options = true"><Settings2 :size="19" /></button>
    </div>

    <div ref="body" class="flex min-h-0 flex-1 gap-2" :class="wide ? 'flex-row' : 'flex-col'">
      <div
        ref="displayArea"
        tabindex="-1"
        role="region"
        :aria-label="fullView ? 'Fullscreen Mac display' : floating ? 'Floating Mac display' : 'Mac display preview'"
        class="display-preview relative flex min-h-0 min-w-0 flex-col overflow-hidden bg-black select-none"
        :class="[fullView ? 'fixed! inset-0 z-[100] safe-top safe-bottom pl-[max(0.5rem,env(safe-area-inset-left))] pr-[max(0.5rem,env(safe-area-inset-right))]' : 'rounded-2xl', { 'float-frame': floatingCard }]"
        :style="fullView ? undefined : floating ? { flex: '1 1 0%' } : previewStyle"
      >
        <div v-if="fullView" class="flex h-13 shrink-0 items-center justify-between gap-1 text-white" @pointerdown="resetGesture">
          <span class="fullscreen-name min-w-0 flex-1 truncate px-2 text-[13px]">{{ display?.name }}{{ screen.original ? ' · HD text · lossless' : '' }}</span>
          <div class="flex shrink-0 items-center rounded-xl bg-white/10" role="group" aria-label="Display rotation">
            <button type="button" class="grid size-11 place-items-center rounded-xl active:bg-white/15" aria-label="Rotate display left" title="Rotate left" @click="rotateDisplay(rotation - 90)"><RotateCcwSquare :size="19" /></button>
            <button type="button" class="size-11 text-[13px] font-medium text-accent tabular-nums disabled:cursor-default disabled:text-white/70" :disabled="!rotation" aria-label="Reset display rotation" title="Return to upright" @click="rotateDisplay(0)">
              <span aria-live="polite">{{ rotation }}°</span>
            </button>
            <button type="button" class="grid size-11 place-items-center rounded-xl active:bg-white/15" aria-label="Rotate display right" title="Rotate right" @click="rotateDisplay(rotation + 90)"><RotateCwSquare :size="19" /></button>
          </div>
          <button type="button" class="flex min-h-11 items-center gap-1.5 rounded-xl px-2 text-[13px]" @click="stopViewing()"><Square :size="15" />Stop</button>
          <button type="button" class="flex min-h-11 items-center gap-1.5 rounded-xl px-2 text-[13px]" @click="leaveFullscreen()"><Minimize :size="17" />Exit</button>
        </div>
        <!-- Keep the picture a click target too. Touch browsers otherwise
             retarget taps near its edges to the closest toolbar button. -->
        <div
          ref="preview"
          class="relative min-h-0 min-w-0 flex-1 overflow-hidden"
          :class="{ 'touch-none': live, 'cursor-crosshair': directTap }"
          @pointerdown="down"
          @pointermove="move"
          @pointerup="up"
          @pointercancel="up"
          @lostpointercapture.self="up"
          @click.self.prevent
          @contextmenu.prevent
        >
        <video
          ref="video"
          v-show="streaming && !screen.original"
          autoplay
          muted
          playsinline
          disablepictureinpicture
          class="pointer-events-none h-full w-full object-contain"
          :class="{ 'opacity-0': !live }"
          :style="mediaStyle"
          aria-label="Live view of the selected Mac display"
          @loadedmetadata="clampPan"
          @resize="clampPan"
        />
        <canvas
          ref="picture"
          v-show="live && screen.original"
          role="img"
          aria-label="Lossless HD view of the selected Mac display"
          class="pointer-events-none h-full w-full object-contain"
          :style="mediaStyle"
          @load="clampPan"
        />
        <div v-if="!live && !floating" class="absolute inset-0 flex flex-col items-center justify-center-safe gap-3 overflow-y-auto px-5 py-2 text-center text-[#d7dce2] *:shrink-0" role="status" aria-live="polite">
          <Monitor v-if="!compactPreview" :size="28" :class="{ 'animate-pulse': screen.status === 'connecting' || screen.status === 'loading' }" class="opacity-50" aria-hidden="true" />
          <p class="max-w-sm text-[13px] leading-relaxed">{{ placeholder }}</p>
          <template v-if="screen.canRequest && connection.status === 'connected' && !connection.paused">
            <button type="button" class="min-h-11 rounded-full bg-accent px-4 text-[13px] font-semibold text-accent-text disabled:opacity-50" :disabled="screen.accessState === 'pending'" @click="requestScreenAccess">{{ screen.accessState === 'pending' ? 'Waiting for the Mac…' : 'Ask Mac to allow viewing' }}</button>
            <p v-if="screen.accessMessage" class="max-w-sm text-[12px] leading-relaxed">{{ screen.accessMessage }}</p>
            <button v-if="screen.accessState === 'pending'" type="button" class="min-h-11 px-3 text-[12px]" @click="cancelAccessRequest">Cancel request</button>
          </template>
          <button v-if="screen.needsPlay" type="button" class="flex min-h-11 items-center gap-2 rounded-full bg-accent px-4 text-[13px] font-semibold text-accent-text" @click="playViewing"><Play :size="16" />Show display</button>
        </div>
        <span
          v-if="touchMark"
          aria-hidden="true"
          class="pointer-events-none absolute size-8 -translate-1/2 rounded-full border-2 border-white bg-accent/40 ring-2 ring-black/60"
          :style="{ left: `${touchMark.x}px`, top: `${touchMark.y}px` }"
        />
        <p
          v-if="live && !floatingCard && (screen.message || touchHint)"
          class="absolute top-2 right-2 left-2 mx-auto max-w-sm rounded-lg bg-black/80 px-3 py-2 text-center text-[13px] text-white"
          role="status"
          @pointerdown.stop="resetGesture(); clearFeedback()"
        >{{ screen.message || touchHint }}</p>
        <div v-if="floating" v-show="!fullView" class="absolute inset-0 text-white">
          <div v-if="!live || screen.message" class="absolute inset-0 grid place-items-center bg-black/60 px-11 text-center text-[12px]" role="status">
            {{ screen.needsPlay ? 'Tap to open' : live ? 'Interrupted' : 'Connecting…' }}
          </div>
          <div
            class="absolute inset-0 touch-none"
            @pointermove="dragFloatingPreview"
            @pointerup="releaseFloatingPreview"
            @pointercancel="releaseFloatingPreview"
            @lostpointercapture="releaseFloatingPreview"
            @keydown="moveFloatingWithKeys"
          >
            <button
              type="button"
              class="absolute inset-0 size-full cursor-grab focus-visible:-outline-offset-2 active:cursor-grabbing"
              aria-label="Expand display preview"
              aria-description="Open the Display tab. Drag or use the arrow keys to move the preview."
              @pointerdown="grabFloatingPreview"
              @click="activateFloatingPreview($event, 'expand')"
            />
            <button
              type="button"
              class="float-button top-0 left-0 cursor-grab active:cursor-grabbing"
              aria-label="Move floating preview"
              title="Drag to move or tap for the next corner"
              @pointerdown="grabFloatingPreview"
              @click="activateFloatingPreview($event, 'move')"
            ><Grip :size="18" /></button>
          </div>
          <button type="button" class="float-button float-fullscreen bottom-0 left-0" aria-label="Fullscreen display" :disabled="!live" @click="enterFullscreen">
            <Maximize :size="17" />
          </button>
          <button type="button" class="float-button top-0 right-0" aria-label="Stop floating preview" @click="stopViewing()">
            <X :size="18" />
          </button>
        </div>
        </div>
        <div v-if="live && !compactPreview && !floatingCard" class="flex shrink-0 items-center justify-between gap-1 px-2 py-1" :class="{ 'fullscreen-tools': fullView }" @pointerdown="resetGesture">
          <button
            v-if="fullView"
            type="button"
            class="flex h-11 shrink-0 items-center gap-1.5 rounded-xl px-2.5 text-[12px] font-semibold disabled:opacity-50"
            :class="directTap ? 'bg-accent-soft text-accent' : 'bg-white/10 text-white'"
            aria-label="Fullscreen touch"
            :aria-pressed="directTap"
            :disabled="!!screen.message"
            :title="touchUnavailable || (directTap ? 'Switch to view only' : 'Enable touch and keyboard control')"
            @click="toggleTouch"
          >
            <Hand v-if="directTap" :size="16" /><Eye v-else :size="16" />
            {{ directTap ? 'Touch on' : 'View only' }}
          </button>
          <button
            type="button"
            class="flex min-h-11 min-w-11 items-center justify-center gap-1.5 rounded-xl bg-black/70 px-2.5 text-[12px] text-white disabled:opacity-40"
            :disabled="fullView ? !directTap : !connection.features.permission || !!screen.message"
            aria-label="Move the Mac pointer to this display"
            title="Move the Mac pointer to this display"
            @click="focusDisplay"
          ><LocateFixed :size="16" /><span class="pointer-label">Pointer here</span></button>
          <div class="flex items-center rounded-xl bg-black/70 text-white" role="group" aria-label="Picture zoom on this device">
            <button type="button" class="grid size-11 place-items-center disabled:opacity-30" aria-label="Zoom out preview" :disabled="zoom <= 1" @click="changeZoom(zoom / 1.4)"><ZoomOut :size="17" /></button>
            <button type="button" class="grid h-11 min-w-10 place-items-center text-[12px]" aria-label="Fit display in preview" @click="resetZoom">Fit</button>
            <button type="button" class="grid size-11 place-items-center disabled:opacity-30" aria-label="Zoom in preview" :disabled="zoom >= maxZoom" @click="changeZoom(zoom * 1.4)"><ZoomIn :size="17" /></button>
          </div>
        </div>
      </div>

      <TrackpadSurface v-if="!floating && settings.displayControls === 'trackpad'" class="min-h-0 min-w-0 flex-1" :edge="!wide || settings.scrollStripSide === 'right'">
        <ScrollRail v-if="settings.scrollStrip !== 'off' && controlsHeight >= 70" />
      </TrackpadSurface>
      <KeyboardView v-else-if="!floating && settings.displayControls === 'keyboard'" embedded :compact="controlsHeight < 240" class="min-h-0 min-w-0 flex-1" />
    </div>

    <Sheet v-if="options" title="Display options" @close="options = false">
      <div v-if="live && compactPreview" class="mb-4 flex items-center justify-between gap-2 rounded-2xl bg-surface-2 p-2">
        <button type="button" class="flex min-h-11 items-center gap-1.5 rounded-xl px-2 text-[12px] disabled:opacity-40" :disabled="!connection.features.permission" @click="focusDisplay(); options = false"><LocateFixed :size="16" />Pointer here</button>
        <div class="flex items-center">
          <button type="button" class="grid size-11 place-items-center disabled:opacity-30" aria-label="Zoom out preview" :disabled="zoom <= 1" @click="changeZoom(zoom / 1.4)"><ZoomOut :size="17" /></button>
          <button type="button" class="grid h-11 min-w-10 place-items-center text-[12px]" aria-label="Fit display in preview" @click="resetZoom">Fit</button>
          <button type="button" class="grid size-11 place-items-center disabled:opacity-30" aria-label="Zoom in preview" :disabled="zoom >= maxZoom" @click="changeZoom(zoom * 1.4)"><ZoomIn :size="17" /></button>
        </div>
      </div>
      <DisplayPreferences :show-layout="false" @quality="quality" />
    </Sheet>
  </div>
</template>

<style scoped>
@reference '../style.css';
.float-button {
  @apply absolute grid size-11 place-items-center rounded-xl focus-visible:-outline-offset-2 disabled:opacity-40;
}
.float-button svg {
  @apply pointer-events-none size-8 rounded-[10px] bg-black/75 p-[7px] ring-1 ring-inset ring-white/15;
}
.float-button:active svg {
  @apply bg-accent text-accent-text;
}
.display-preview { container-type: inline-size; }
.float-frame { container-type: size; }
@container (width < 360px) {
  .fullscreen-name { display: none; }
}
@container (height < 88px) {
  .float-button { top: 50%; bottom: auto; transform: translateY(-50%); }
  .float-fullscreen { left: 44px; }
}
.pointer-label { display: none; }
@container (min-width: 300px) {
  .pointer-label { display: inline; }
}
@container (width < 368px) {
  .fullscreen-tools .pointer-label { display: none; }
}
@container (width < 300px) {
  .fullscreen-tools { padding-inline: 0; }
}
</style>
