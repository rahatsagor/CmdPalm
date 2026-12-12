<script setup lang="ts">
import { ChevronLeft, EyeOff, LoaderCircle, Monitor, Power, RefreshCw, Search, SquarePlus, SquareArrowOutUpRight } from '@lucide/vue'
import { computed, onActivated, onBeforeUnmount, onDeactivated, onMounted, ref, watch } from 'vue'
import AppIcon from '@/components/AppIcon.vue'
import Segmented from '@/components/Segmented.vue'
import Sheet from '@/components/Sheet.vue'
import { isOpen, loadApps, markQuitting } from '@/lib/apps'
import { moveWindow, notify, onMessage, send, state } from '@/lib/connection'
import { addTileToCurrentPage, newTile } from '@/lib/deck'
import { haptic } from '@/lib/haptics'
import { onPageHidden } from '@/lib/heldPointers'
import type { AppEntry, AppOp, DisplayInfo } from '@/lib/protocol'
import { settings } from '@/lib/settings'

const filter = ref<'running' | 'all'>('running')
const query = ref('')
const menuId = ref<string>()
const menu = computed(() => menuId.value ? state.apps.find(app => app.id === menuId.value) : undefined)
const destination = ref<{ id: number; displays?: DisplayInfo[]; currentDisplayId?: string; message?: string; moving?: boolean } | null>(null)
const moveUnavailable = computed(() => {
  if (state.status !== 'connected') return 'Waiting to reconnect to the Mac.'
  if (state.paused) return 'Resume control from the CmdPalm menu on the Mac.'
  if (!state.features.windowMoves) return 'Update CmdPalm on the Mac to move windows.'
  if (!state.features.permission) return 'Allow CmdPalm in System Settings → Privacy & Security → Accessibility on the Mac.'
  if (!menu.value?.running) return 'Open the app on the Mac, then try again.'
  if (menu.value.hidden) return 'Choose App actions → Bring to front, then try again.'
  return ''
})
const otherDisplays = computed(() => {
  const picker = destination.value
  return picker?.displays?.filter((display) => display.id !== picker.currentDisplayId) ?? []
})
let requestId = 0
let listTimer: ReturnType<typeof setTimeout> | undefined

function closeDestinations() {
  clearTimeout(listTimer)
  destination.value = null
}

function closeMenu() {
  closeDestinations()
  menuId.value = undefined
}

function openMenu(app: AppEntry) {
  closeDestinations()
  menuId.value = app.id
}

function chooseDestination(app: AppEntry) {
  closeDestinations()
  const id = ++requestId
  destination.value = { id }
  if (moveUnavailable.value) return
  if (!send({ t: 'windowDisplays', id, appId: app.id })) {
    destination.value.message = 'Not connected to the Mac.'
    return
  }
  listTimer = setTimeout(() => {
    if (destination.value?.id === id) destination.value.message = 'The Mac did not list its displays. Tap Refresh to try again.'
  }, 5000)
}

// The window or its current display can change while the picker is open.
// Recheck the destinations when control returns, never replay the move.
watch(menu, app => { if (!app) closeMenu() })
watch(moveUnavailable, () => {
  if (destination.value && menu.value) chooseDestination(menu.value)
})

const offDestinations = onMessage((message) => {
  if (message.t !== 'windowDisplays' || destination.value?.id !== message.id) return
  clearTimeout(listTimer)
  destination.value.displays = message.displays
  destination.value.currentDisplayId = message.currentDisplayId
  destination.value.message = message.message
})

async function sendWindowMove(display: DisplayInfo) {
  const picker = destination.value
  const app = menu.value
  if (!picker || !app || picker.moving || moveUnavailable.value) return
  picker.moving = true
  picker.message = undefined
  const result = await moveWindow(app.id, display.id)
  if (destination.value !== picker) return
  if (result.ok) {
    closeMenu()
    notify(`Moved ${app.name} to ${display.name}.`)
  } else {
    picker.moving = false
    picker.message = result.message || 'Couldn’t move the window.'
  }
}

onMounted(() => loadApps(true))
// Kept alive between tabs, so refresh (at most every few seconds) on return.
onActivated(() => loadApps())

const apps = computed(() => {
  const q = query.value.trim().toLowerCase()
  let list = state.apps
  if (q) list = list.filter((a) => a.name.toLowerCase().includes(q))
  else if (filter.value === 'running') list = list.filter(isOpen)
  return [...list].sort((a, b) => a.name.localeCompare(b.name))
})

function act(app: AppEntry, op: AppOp) {
  closeMenu()
  if (!send({ t: 'appAction', id: app.id, op })) {
    notify('Not connected to the Mac.', 'warning')
    return
  }
  if (op === 'quit') markQuitting(app.id)
  haptic('light')
}

async function addToDeck(app: AppEntry) {
  closeMenu()
  const page = await addTileToCurrentPage(newTile({ kind: 'app', id: app.id, op: 'toggle' }, app.name), settings.deckPage)
  if (page === null) return
  notify(page ? `Added ${app.name} to “${page}”.` : 'That deck page is full.', page ? 'info' : 'warning')
}

let longTimer: ReturnType<typeof setTimeout> | undefined
let longFired = false
function onDown(app: AppEntry) {
  longFired = false
  clearTimeout(longTimer)
  longTimer = setTimeout(() => {
    longFired = true
    haptic('medium')
    openMenu(app)
  }, 500)
}
function onUp() {
  clearTimeout(longTimer)
}
// A hold that outlives the tab would open the menu over another tab.
function leave() { onUp(); closeMenu() }
onPageHidden(onUp)
onDeactivated(leave)
onBeforeUnmount(() => { leave(); offDestinations() })
function onClick(app: AppEntry, event: MouseEvent) {
  if (longFired && event.detail !== 0) return
  act(app, 'toggle')
}
</script>

<template>
  <div class="flex h-full flex-col">
    <div class="flex flex-col gap-2 px-3 pt-1 pb-2">
      <label class="flex h-10 items-center gap-2 rounded-xl bg-surface-3 px-3 text-muted">
        <Search :size="16" />
        <input v-model="query" type="search" class="min-w-0 flex-1 bg-transparent text-[16px] text-text outline-none" placeholder="Search apps on the Mac" aria-label="Search apps on the Mac" />
        <button type="button" class="grid size-7 place-items-center" aria-label="Refresh" @click="loadApps(true)"><RefreshCw :size="15" /></button>
      </label>
      <Segmented
        v-if="!query"
        v-model="filter"
        class="py-0!"
        aria-label="Apps to show"
        :keyboard-navigation="false"
        :options="[
          { value: 'running', label: 'Open' },
          { value: 'all', label: 'All apps' },
        ]"
      />
    </div>

    <div v-if="!state.appsLoaded" class="grid flex-1 place-items-center text-muted"><LoaderCircle class="animate-spin" /></div>
    <div v-else class="no-scrollbar min-h-0 flex-1 overflow-y-auto overscroll-contain px-3 pb-4">
      <div class="grid grid-cols-[repeat(auto-fill,minmax(84px,1fr))] gap-x-2 gap-y-4">
        <button
          v-for="app in apps"
          :key="app.id"
          type="button"
          class="flex flex-col items-center gap-1.5 rounded-2xl p-1.5 transition-transform active:scale-95"
          :aria-label="`${app.name}${isOpen(app) ? ', open' : ''}${app.active ? ', in front' : ''}`"
          @pointerdown="onDown(app)"
          @pointerup="onUp"
          @pointercancel="onUp"
          @pointerleave="onUp"
          @click="onClick(app, $event)"
          @contextmenu.prevent="openMenu(app)"
        >
          <span class="relative">
            <AppIcon :id="app.id" :size="56" :class="app.hidden && 'opacity-50'" />
            <span v-if="app.active" class="absolute -bottom-1 left-1/2 h-1 w-4 -translate-x-1/2 rounded-full bg-accent" />
            <span v-else-if="isOpen(app)" class="absolute -bottom-1 left-1/2 size-1 -translate-x-1/2 rounded-full bg-muted" />
          </span>
          <span class="line-clamp-2 w-full text-center text-[12px] leading-tight">{{ app.name }}</span>
        </button>
      </div>
      <div v-if="apps.length === 0" class="py-12 text-center">
        <p class="text-[15px] text-muted">{{ query ? `No apps match “${query}”.` : 'No apps are open.' }}</p>
        <button type="button" class="mt-3 min-h-11 rounded-xl bg-surface-2 px-4 text-[14px] font-medium text-accent" @click="query ? (query = '') : (filter = 'all')">{{ query ? 'Clear search' : 'Show all apps' }}</button>
      </div>
      <p v-else class="pt-6 text-center text-[12px] text-faint">Tap to show or hide · Touch and hold for more</p>
    </div>

    <Sheet v-if="menu" :title="destination ? `Move ${menu.name} to…` : menu.name" @close="closeMenu">
      <template v-if="destination && !moveUnavailable" #actions>
        <button
          type="button"
          class="grid size-11 shrink-0 place-items-center rounded-full text-muted disabled:opacity-40"
          aria-label="Refresh displays"
          :disabled="destination.moving || (!destination.displays && !destination.message)"
          @click="chooseDestination(menu)"
        ><RefreshCw :size="18" /></button>
      </template>
      <div v-if="destination" class="flex flex-col gap-1.5 pb-2">
        <button type="button" class="menu-row" @click="closeDestinations"><ChevronLeft :size="18" /> App actions</button>
        <p v-if="moveUnavailable || destination.message" class="px-1 py-2 text-[14px] text-muted" role="status">{{ moveUnavailable || destination.message }}</p>
        <p v-else-if="!destination.displays" class="px-1 py-2 text-[14px] text-muted" role="status">Finding displays…</p>
        <p v-else-if="destination.displays.length < 2" class="px-1 py-2 text-[14px] text-muted" role="status">Connect another display to move this window.</p>
        <template v-if="!moveUnavailable && destination.displays && destination.displays.length > 1">
          <button
            v-for="display in otherDisplays"
            :key="display.id"
            type="button"
            class="menu-row disabled:opacity-40"
            :disabled="destination.moving"
            @click="sendWindowMove(display)"
          >
            <Monitor :size="18" class="shrink-0" />
            <span class="truncate">{{ display.name }}{{ display.main ? ' · Main' : '' }}</span>
          </button>
          <p v-if="destination.moving" class="px-1 py-2 text-[14px] text-muted" role="status">Moving window…</p>
        </template>
      </div>
      <div v-else class="flex flex-col gap-1.5 pb-2">
        <button type="button" class="menu-row" @click="act(menu, 'open')"><SquareArrowOutUpRight :size="18" /> {{ menu.running ? 'Bring to front' : 'Open' }}</button>
        <button v-if="menu.running" type="button" class="menu-row" @click="act(menu, 'hide')"><EyeOff :size="18" /> Hide</button>
        <button v-if="menu.running && state.features.windowMoves" type="button" class="menu-row" @click="chooseDestination(menu)"><Monitor :size="18" /> Move window to display</button>
        <button type="button" class="menu-row" @click="addToDeck(menu)"><SquarePlus :size="18" /> Add to deck</button>
        <button v-if="menu.running" type="button" class="menu-row text-bad" @click="act(menu, 'quit')"><Power :size="18" /> Quit</button>
      </div>
    </Sheet>
  </div>
</template>

<style scoped>
@reference '../style.css';
.menu-row {
  @apply flex h-12 w-full items-center gap-3 rounded-xl bg-surface-2 px-4 text-left text-[15px];
}
</style>
