import { computed, onActivated, onBeforeUnmount, onDeactivated, onMounted, reactive, ref, watch } from 'vue'
import { onMessage, send, state } from './connection'
import { viewerFullscreen } from './display'
import type { AppEntry } from './protocol'

let requested = -Infinity
let retryOnWelcome = false
const changes = ref(0)

function invalidateApps() {
  requested = -Infinity
  changes.value++
}

/** Apps asked to quit from this device, and when. */
const quitting = reactive(new Map<string, number>())
/** Long enough for an app to finish quitting, short enough that one which
 * asked to save a document comes back into the list. */
const QUIT_GRACE_MS = 5000
let followUps: ReturnType<typeof setTimeout>[] = []

/**
 * Show an app as closed as soon as it is asked to quit. The Mac announces
 * the change once the app is gone, but a list made while it was still
 * quitting would bring it back, so ask again after it should have finished.
 */
export function markQuitting(id: string) {
  quitting.set(id, Date.now())
  followUps.forEach(clearTimeout)
  followUps = [1200, QUIT_GRACE_MS + 100].map((ms) =>
    setTimeout(() => {
      for (const [app, at] of quitting) if (Date.now() - at >= QUIT_GRACE_MS) quitting.delete(app)
      invalidateApps()
    }, ms),
  )
}

/** Whether the app is open, counting one asked to quit as closed. */
export function isOpen(app: AppEntry): boolean {
  const at = quitting.get(app.id)
  return app.running && (at === undefined || Date.now() - at >= QUIT_GRACE_MS)
}

/** Ask the Mac for its app list, at most every few seconds. */
export function loadApps(force = false) {
  const now = Date.now()
  if (!force && now - requested < 3000) return
  // A request that couldn't be sent (reconnecting) is asked again on welcome.
  retryOnWelcome = !send({ t: 'apps' })
  if (!retryOnWelcome) requested = now
}

/** A cached tab is still mounted. Only a visible list (including a picker in
 * an editor) needs a new catalog when the Mac switches apps. */
export function useAppList() {
  const active = ref(false)
  const foreground = ref(document.visibilityState !== 'hidden')
  const visibilityChanged = () => { foreground.value = document.visibilityState !== 'hidden' }
  const activate = () => { active.value = true }
  onMounted(() => {
    document.addEventListener('visibilitychange', visibilityChanged)
    activate()
  })
  onActivated(activate)
  onDeactivated(() => { active.value = false })
  onBeforeUnmount(() => document.removeEventListener('visibilitychange', visibilityChanged))

  const visible = computed(() => active.value && foreground.value && !viewerFullscreen.value && !state.paused && state.status === 'connected')
  watch([visible, changes], ([shown]) => { if (shown) loadApps() })
}

onMessage((message) => {
  // One request on return covers every missed change, including a reconnect.
  if (message.t === 'appsChanged' || message.t === 'welcome') invalidateApps()
  if (message.t === 'welcome' && retryOnWelcome) loadApps()
  // The quit app is gone from the list the Mac sent, so it no longer needs hiding.
  if (message.t === 'apps') for (const id of quitting.keys()) if (!message.apps.some((a) => a.id === id && a.running)) quitting.delete(id)
})

export const appNames = computed(() => new Map(state.apps.map((app) => [app.id, app.name])))
