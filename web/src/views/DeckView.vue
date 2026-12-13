<script setup lang="ts">
import { Check, LayoutTemplate, LoaderCircle, Pencil, Pin, Plus, Redo2, Undo2 } from '@lucide/vue'
import { computed, nextTick, onActivated, onBeforeUnmount, onDeactivated, onMounted, reactive, ref, watch } from 'vue'
import PageEditor from '@/components/PageEditor.vue'
import GroupTabs from '@/components/GroupTabs.vue'
import TileEditor from '@/components/TileEditor.vue'
import HapticSwitch from '@/components/HapticSwitch.vue'
import Sheet from '@/components/Sheet.vue'
import TileFace from '@/components/TileFace.vue'
import { notify, onMessage, runAction, send, state } from '@/lib/connection'
import { LIMITS, STARTER_PAGES, clone, deckHistory, makeStarterPage, newId, newPage, newTile, pageForApp, redoDeck, saveDeck, undoDeck } from '@/lib/deck'
import { REFERENCE_WIDTH, deckColumns, tileGap, tileWidth } from '@/lib/deckGrid'
import { viewerFullscreen } from '@/lib/display'
import { haptic } from '@/lib/haptics'
import { onPageHidden } from '@/lib/heldPointers'
import type { Deck, DeckPage, Tile } from '@/lib/protocol'
import { settings } from '@/lib/settings'
import { equalJson } from '@/lib/value'

const deck = computed(() => state.deck)
const pages = computed(() => deck.value?.pages ?? [])
const index = computed(() => Math.max(0, pages.value.findIndex((p) => p.id === settings.deckPage)))
const page = computed(() => pages.value[index.value])
const pageById = (id: string) => pages.value.find((p) => p.id === id)

const editing = ref(false)
const tileEdit = ref<{ tile: Tile; pageId: string; isNew: boolean } | null>(null)
/** The id of the page being edited. */
const pageEdit = ref<string | null>(null)
const editedPage = computed(() => (pageEdit.value ? pageById(pageEdit.value) : undefined))
const scroller = ref<HTMLElement>()
const choosingStarter = ref(false)
const visible = ref(false)
const foreground = ref(document.visibilityState !== 'hidden')
const activeApp = ref<string | null>(null)
const followEnabled = computed(() => settings.deckFollowApp && state.features.activeApp)
const trackingApp = computed(() => !!followEnabled.value && visible.value && foreground.value && !viewerFullscreen.value
  && !settings.deckPinned && !state.paused && state.status === 'connected')
const matchedPage = computed(() => trackingApp.value && activeApp.value ? pageForApp(pages.value, activeApp.value)?.id : undefined)
const pendingPage = ref<string>()
const scrolling = ref(false)
const pageTouches = reactive(new Set<number>())

watch(trackingApp, (enabled) => {
  activeApp.value = null
  if (state.features.activeApp && state.status === 'connected') send({ t: 'followActiveApp', enabled })
}, { flush: 'sync' })
watch(matchedPage, (id) => { pendingPage.value = id })
const offActiveApp = onMessage((message) => {
  if (message.t === 'activeApp' && trackingApp.value) activeApp.value = message.appId
})

/** Width inside a page's padding (px-3 on each side). */
const gridWidth = ref(0)
let resizer: ResizeObserver | undefined
watch(scroller, (el, old) => {
  if (old) resizer?.unobserve(old)
  if (!el) return
  resizer ??= new ResizeObserver(([entry]) => {
    if (entry) gridWidth.value = Math.max(0, entry.contentRect.width - 24)
  })
  resizer.observe(el)
})
onBeforeUnmount(() => resizer?.disconnect())

const grids = computed(() => pages.value.map((page) => {
  const width = gridWidth.value || REFERENCE_WIDTH
  const columns = deckColumns(page.columns, width, settings.deckButtonSize)
  return {
    page,
    size: tileWidth(columns, width),
    style: { gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`, gap: `${tileGap(columns, width)}px` },
  }
}))

async function mutate(change: (deck: Deck) => void): Promise<boolean> {
  if (!deck.value || deckHistory.saving) return false
  const next = clone(deck.value)
  change(next)
  if (equalJson(deck.value, next)) return true
  return saveDeck(next)
}

function selectPage(i: number, smooth = true) {
  const target = pages.value[i]
  if (!target) return
  settings.deckPage = target.id
  const el = scroller.value
  if (el && !editing.value) el.scrollTo({ left: i * el.clientWidth, behavior: smooth ? 'smooth' : 'instant' })
}

let scrollTimer: ReturnType<typeof setTimeout> | undefined
function onScroll() {
  clearTimeout(scrollTimer)
  scrolling.value = true
  scrollTimer = setTimeout(() => {
    scrolling.value = false
    const el = scroller.value
    if (!el || editing.value) return
    const i = Math.round(el.scrollLeft / Math.max(1, el.clientWidth))
    const target = pages.value[i]
    if (target && target.id !== settings.deckPage) {
      settings.deckPage = target.id
      haptic('select')
    }
  }, 60)
}

// Reposition only when the page order or edit mode changes, preserving a
// swipe in progress while another device changes a button.
watch(
  () => JSON.stringify([editing.value, pages.value.map((p) => p.id)]),
  async () => {
    await nextTick()
    if (settings.deckPinned && pages.value.length && !pageById(settings.deckPage)) settings.deckPinned = false
    selectPage(index.value, false)
  },
  { immediate: true },
)

// The page strip loses its scroll position while another tab is open.
onActivated(() => {
  visible.value = true
  selectPage(index.value, false)
})

function selectGroup(id: string) {
  pendingPage.value = undefined
  if (id === page.value?.id && editing.value) pageEdit.value = id
  else selectPage(pages.value.findIndex((p) => p.id === id))
}

function reorderPages(ids: string[]) {
  const order = new Map(ids.map((id, i) => [id, i]))
  mutate((d) => d.pages.sort((a, b) => (order.get(a.id) ?? ids.length) - (order.get(b.id) ?? ids.length)))
}

const status = reactive(new Map<string, 'running' | 'failed'>())

async function run(tile: Tile) {
  haptic('light')
  const slow = setTimeout(() => status.set(tile.id, 'running'), 250)
  const result = await runAction(tile.action)
  clearTimeout(slow)
  if (result.ok) {
    status.delete(tile.id)
    return
  }
  status.set(tile.id, 'failed')
  haptic('error')
  if (result.message) notify(result.message, 'error')
  setTimeout(() => status.delete(tile.id), 600)
}

interface Press {
  pointerId: number
  pageId: string
  index: number
  tile: Tile
  x: number
  y: number
  offsetX: number
  offsetY: number
  width: number
  height: number
  moved: boolean
  /** Tiles were reordered on screen, not yet on the Mac. */
  reordered: boolean
  longPressed: boolean
}
const press = ref<Press | null>(null)
const busyWithPage = computed(() => editing.value || !!press.value || !!tileEdit.value
  || !!pageEdit.value || choosingStarter.value || scrolling.value || pageTouches.size > 0)
watch([pendingPage, busyWithPage], ([id, busy]) => {
  if (!id || busy || id !== matchedPage.value) return
  pendingPage.value = undefined
  selectPage(pages.value.findIndex((page) => page.id === id), false)
})
const ghost = ref({ x: 0, y: 0 })
let longTimer: ReturnType<typeof setTimeout> | undefined

function onTileDown(pageId: string, i: number, event: PointerEvent) {
  if (press.value || (editing.value && deckHistory.saving) || (event.pointerType === 'mouse' && event.button !== 0)) return
  const tile = pageById(pageId)?.tiles[i]
  if (!tile) return
  const el = event.currentTarget as HTMLElement
  el.setPointerCapture(event.pointerId)
  const rect = el.getBoundingClientRect()
  press.value = {
    pointerId: event.pointerId,
    pageId,
    index: i,
    tile: clone(tile),
    x: event.clientX,
    y: event.clientY,
    offsetX: event.clientX - rect.left,
    offsetY: event.clientY - rect.top,
    width: rect.width,
    height: rect.height,
    moved: false,
    reordered: false,
    longPressed: false,
  }
  ghost.value = { x: rect.left, y: rect.top }
  clearTimeout(longTimer)
  if (!editing.value) {
    longTimer = setTimeout(() => {
      if (!press.value || press.value.moved) return
      press.value.longPressed = true
      haptic('medium')
      // Edit mode shows only the selected page, so select the one held.
      settings.deckPage = press.value.pageId
      editing.value = true
    }, 550)
  }
}

function onTileMove(event: PointerEvent) {
  const p = press.value
  if (!p || p.pointerId !== event.pointerId) return
  if (!p.moved && Math.hypot(event.clientX - p.x, event.clientY - p.y) > 8) {
    p.moved = true
    clearTimeout(longTimer)
  }
  if (!editing.value || !p.moved) return
  ghost.value = { x: event.clientX - p.offsetX, y: event.clientY - p.offsetY }
  const over = document
    .elementsFromPoint(event.clientX, event.clientY)
    .map((el) => (el as HTMLElement).closest<HTMLElement>('[data-tile-index]'))
    .find((el) => el && Number(el.dataset.tileIndex) !== p.index)
  const target = over ? Number(over.dataset.tileIndex) : -1
  const tiles = pageById(p.pageId)?.tiles
  if (target < 0 || !tiles) return
  const from = tiles.findIndex((tile) => tile.id === p.tile.id)
  if (from < 0) return
  // Reorder locally while dragging; save once on release.
  const [moved] = tiles.splice(from, 1)
  tiles.splice(target, 0, moved!)
  p.index = target
  p.reordered = true
  haptic('select')
}

function onTileUp(event: PointerEvent, cancelled = false) {
  const p = press.value
  if (!p || p.pointerId !== event.pointerId) return
  endPress()
  const tile = pageById(p.pageId)?.tiles.find((tile) => tile.id === p.tile.id)
  if (!tile || cancelled || p.moved) return
  if (JSON.stringify(tile.action) !== JSON.stringify(p.tile.action)) return
  if (editing.value || p.longPressed) tileEdit.value = { tile, pageId: p.pageId, isNew: false }
  else void run(tile)
}

/** A button pressed from a keyboard, or by a screen reader. */
function activate(pageId: string, tile: Tile) {
  if (editing.value) tileEdit.value = { tile, pageId, isNew: false }
  else void run(tile)
}

// Taps run on pointerup and give their click a detail of 1 or more; a
// screen reader's click has none. The hidden switch's own copy of the
// click is ignored.
function onTileClick(pageId: string, tile: Tile, event: MouseEvent) {
  if (event.detail === 0 && !(event.target instanceof HTMLInputElement)) activate(pageId, tile)
}

function onLostCapture(event: PointerEvent) {
  // A tile being dragged can lose capture when the reorder moves it in the
  // DOM; the drag still ends on the next lift (see onStrayUp).
  if (editing.value && press.value?.moved) return
  onTileUp(event, true)
}

// A lift that no tile saw (it landed outside the grid after capture was
// lost) must still end the press, or no tile would respond again.
function onStrayUp(event: PointerEvent) {
  if (press.value?.pointerId === event.pointerId) onTileUp(event, true)
  if (pageTouches.delete(event.pointerId) && event.type === 'pointercancel') onScroll()
}

function endPress(save = true) {
  clearTimeout(longTimer)
  const p = press.value
  press.value = null
  // Keep the new order even when the drag ends early (Done tapped or the tab
  // switched mid-drag): otherwise it shows here but never reaches the Mac.
  if (save && p?.reordered && deck.value) void saveDeck(deck.value)
}

// A remote save replaces the draft being dragged. End that drag without
// saving its earlier positions back over the newer deck.
watch(deck, () => {
  if (press.value?.reordered) endPress(false)
  if (pageEdit.value && !editedPage.value) pageEdit.value = null
})

function visibilityChanged() { foreground.value = document.visibilityState !== 'hidden' }
onMounted(() => {
  visible.value = true
  document.addEventListener('visibilitychange', visibilityChanged)
  document.addEventListener('pointerup', onStrayUp)
  document.addEventListener('pointercancel', onStrayUp)
})
function clearInteraction() {
  clearTimeout(scrollTimer)
  scrolling.value = false
  pageTouches.clear()
  endPress()
}
onPageHidden(clearInteraction)
onDeactivated(() => { visible.value = false; clearInteraction() })
onBeforeUnmount(() => {
  visible.value = false
  clearInteraction()
  offActiveApp()
  document.removeEventListener('visibilitychange', visibilityChanged)
  document.removeEventListener('pointerup', onStrayUp)
  document.removeEventListener('pointercancel', onStrayUp)
})

function freshTileId(pages: DeckPage[]): string {
  const used = new Set(pages.flatMap((p) => p.tiles.map((t) => t.id)))
  let id = newId()
  while (used.has(id)) id = newId()
  return id
}

function addTile(target: DeckPage) {
  if (target.tiles.length >= LIMITS.tiles) return
  settings.deckPage = target.id
  const tile = newTile({ kind: 'keys', code: 0x08, mods: 1, char: 'c' })
  tile.id = freshTileId(pages.value)
  tileEdit.value = { tile, pageId: target.id, isNew: true }
}

// Tiles are found by id, not position: another device can change the page
// while the editor is open. The editor stays open when the change can't be
// saved, so nothing typed into it is lost.
async function editTile(change: (tiles: Tile[], at: number, id: string) => void, removing = false): Promise<boolean> {
  const edit = tileEdit.value
  if (!edit || !deck.value || deckHistory.saving) return false
  if (!pageById(edit.pageId)) {
    if (removing) {
      tileEdit.value = null
      return true
    }
    const fallback = page.value
    if (fallback) {
      edit.pageId = fallback.id
      edit.tile = { ...edit.tile, id: freshTileId(deck.value.pages) }
      edit.isNew = true
    }
    notify(
      fallback
        ? `This button’s page was deleted on another device. Tap Add to put it on “${fallback.name}”.`
        : 'This button’s page was deleted on another device.',
      'warning',
      'deck',
    )
    return false
  }
  const saved = await mutate((d) => {
    const target = d.pages.find((p) => p.id === edit.pageId)
    if (!target) return
    const at = edit.isNew ? -1 : target.tiles.findIndex((t) => t.id === edit.tile.id)
    const id = at < 0 && target.tiles.some((t) => t.id === edit.tile.id) ? freshTileId(d.pages) : edit.tile.id
    change(target.tiles, at, id)
  })
  if (saved && tileEdit.value === edit) tileEdit.value = null
  return saved
}

function saveTile(tile: Tile) {
  const edit = tileEdit.value
  const target = edit ? pageById(edit.pageId) : undefined
  if (target && target.tiles.length >= LIMITS.tiles && (edit?.isNew || !target.tiles.some((t) => t.id === edit?.tile.id))) {
    notify('This page already has the maximum of 64 buttons.', 'warning', 'deck')
    return
  }
  void editTile((tiles, at, id) => {
    const next = { ...tile, id }
    if (at < 0) tiles.push(next)
    else tiles[at] = next
  })
}

function removeTile() {
  void editTile((tiles, at) => at >= 0 && tiles.splice(at, 1), true)
}

async function duplicateTile(tile: Tile) {
  const edit = tileEdit.value
  const target = edit ? pageById(edit.pageId) : undefined
  if (target && target.tiles.length >= LIMITS.tiles && (edit?.isNew || !target.tiles.some((t) => t.id === edit?.tile.id))) {
    notify('This page already has the maximum of 64 buttons.', 'warning', 'deck')
    return
  }
  let full = false
  const saved = await editTile((tiles, at, id) => {
    const next = { ...tile, id }
    const i = at < 0 ? tiles.push(next) - 1 : at
    tiles[i] = next
    full = tiles.length >= LIMITS.tiles
    if (!full) tiles.splice(i + 1, 0, { ...clone(next), id: freshTileId(deck.value?.pages ?? []) })
  })
  if (saved && full) notify('This page is full, so the button was saved but not duplicated.', 'warning')
}

async function addPage() {
  if (pages.value.length >= LIMITS.pages) return
  const created = newPage(`Page ${pages.value.length + 1}`)
  if (!(await mutate((d) => d.pages.push(created)))) return
  settings.deckPage = created.id
  pageEdit.value = created.id
}

async function addStarter(starter: (typeof STARTER_PAGES)[number]) {
  if (pages.value.length >= LIMITS.pages) return
  const created = makeStarterPage(starter)
  if (!(await mutate((d) => d.pages.push(created)))) return
  settings.deckPage = created.id
  choosingStarter.value = false
}

// Like tiles, the edited page is found by id, and the editor closes by
// itself if another device removes the page.
async function savePage(values: { name: string; columns: number; appId?: string }) {
  const id = pageEdit.value
  const current = id ? pageById(id) : undefined
  if (!current || (current.name === values.name && current.columns === values.columns && current.appId === values.appId)) { pageEdit.value = null; return }
  const saved = await mutate((d) => {
    const target = d.pages.find((p) => p.id === id)
    if (target) {
      target.name = values.name
      target.columns = values.columns
      if (values.appId) target.appId = values.appId
      else delete target.appId
    }
  })
  if (saved && pageEdit.value === id) pageEdit.value = null
}

function movePage(by: number) {
  const id = pageEdit.value
  mutate((d) => {
    const i = d.pages.findIndex((p) => p.id === id)
    const j = i + by
    if (i < 0 || j < 0 || j >= d.pages.length) return
    ;[d.pages[i], d.pages[j]] = [d.pages[j]!, d.pages[i]!]
  })
}

async function removePage() {
  const id = pageEdit.value
  const i = pages.value.findIndex((p) => p.id === id)
  if (i < 0) return
  const removed = await mutate((d) => {
    if (d.pages.length > 1) d.pages.splice(i, 1)
  })
  if (removed) {
    pageEdit.value = null
    settings.deckPage = pages.value[Math.max(0, i - 1)]?.id ?? ''
  }
}

function tileStyle(tile: Tile) {
  return tile.color ? { background: `color-mix(in srgb, ${tile.color} 20%, var(--surface))`, color: tile.color } : {}
}

const dragged = computed(() => (press.value?.moved && editing.value ? pageById(press.value.pageId)?.tiles.find((tile) => tile.id === press.value!.tile.id) : undefined))
</script>

<template>
  <div class="flex h-full flex-col">
    <div class="flex items-center gap-2 px-3 pt-1 pb-2">
      <GroupTabs :items="pages" :active="page?.id ?? ''" :editing="editing && !deckHistory.saving" label="Deck pages" @select="selectGroup" @reorder="reorderPages">
        <button
          v-if="editing && pages.length < LIMITS.pages"
          type="button"
          class="grid size-8 shrink-0 place-items-center rounded-full text-muted"
          aria-label="Add page"
          :disabled="deckHistory.saving"
          @click="addPage"
        >
          <Plus :size="17" />
        </button>
      </GroupTabs>
      <button
        v-if="followEnabled && !editing && page"
        type="button"
        class="grid size-8 shrink-0 place-items-center rounded-full"
        :class="settings.deckPinned ? 'bg-accent-soft text-accent' : 'text-muted'"
        aria-label="Pin Deck page"
        :aria-pressed="settings.deckPinned"
        :title="settings.deckPinned ? 'Unpin this Deck page' : 'Pin this Deck page'"
        @click="settings.deckPinned = !settings.deckPinned"
      ><Pin :size="17" /></button>
      <template v-if="editing">
        <button
          v-if="pages.length < LIMITS.pages"
          type="button"
          class="grid size-8 shrink-0 place-items-center rounded-full text-muted disabled:opacity-30"
          aria-label="Add starter page"
          title="Starter pages"
          :disabled="deckHistory.saving"
          @click="choosingStarter = true"
        ><LayoutTemplate :size="17" /></button>
        <button
          type="button"
          class="grid size-8 shrink-0 place-items-center rounded-full text-muted disabled:opacity-30"
          aria-label="Undo last Deck edit"
          title="Undo"
          :disabled="!deckHistory.undo || deckHistory.saving"
          @click="undoDeck"
          @keydown.enter.prevent="undoDeck"
          @keydown.space.prevent="undoDeck"
        ><Undo2 :size="17" /></button>
        <button
          type="button"
          class="grid size-8 shrink-0 place-items-center rounded-full text-muted disabled:opacity-30"
          aria-label="Redo Deck edit"
          title="Redo"
          :disabled="!deckHistory.redo || deckHistory.saving"
          @click="redoDeck"
          @keydown.enter.prevent="redoDeck"
          @keydown.space.prevent="redoDeck"
        ><Redo2 :size="17" /></button>
      </template>
      <button
        type="button"
        class="flex h-8 shrink-0 items-center gap-1.5 rounded-full px-3 text-[13px] font-semibold transition-colors"
        :class="editing ? 'bg-accent text-accent-text' : 'bg-surface-3 text-muted'"
        :disabled="deckHistory.saving"
        @click="editing = !editing"
      >
        <LoaderCircle v-if="deckHistory.saving" :size="15" class="animate-spin" />
        <Check v-else-if="editing" :size="15" />
        <Pencil v-else :size="14" />
        {{ deckHistory.saving ? 'Saving…' : editing ? 'Done' : 'Edit' }}
      </button>
    </div>

    <div v-if="!deck" class="grid flex-1 place-items-center text-muted"><LoaderCircle class="animate-spin" /></div>

    <div
      v-else
      ref="scroller"
      class="no-scrollbar flex min-h-0 flex-1 snap-x snap-mandatory"
      :class="editing ? 'overflow-hidden' : 'overflow-x-auto'"
      @pointerdown="pageTouches.add($event.pointerId)"
      @scroll.passive="onScroll"
    >
      <section
        v-for="({ page: p, size, style }, pi) in grids"
        v-show="!editing || pi === index"
        :key="p.id"
        class="no-scrollbar h-full w-full shrink-0 snap-start overflow-y-auto overscroll-contain px-3 pb-3"
        role="tabpanel"
        :aria-label="p.name"
      >
        <div class="grid" :style="style">
          <label
            v-for="(tile, ti) in p.tiles"
            :key="tile.id"
            role="button"
            tabindex="0"
            :data-tile-index="pi === index ? ti : undefined"
            class="tile relative block aspect-square rounded-[22px] border border-line transition-[transform,opacity,background-color] duration-150 active:scale-[0.96]"
            :class="[
              !tile.color && 'bg-surface',
              // Outside edit mode the page must still scroll under a finger.
              editing && 'wiggle touch-none',
              dragged?.id === tile.id && 'opacity-25',
              status.get(tile.id) === 'failed' && 'shake border-bad',
            ]"
            :style="tileStyle(tile)"
            :aria-label="tile.label || undefined"
            @pointerdown="onTileDown(p.id, ti, $event)"
            @pointermove="onTileMove"
            @pointerup="onTileUp($event)"
            @pointercancel="onTileUp($event, true)"
            @lostpointercapture="onLostCapture"
            @click="onTileClick(p.id, tile, $event)"
            @keydown.enter.prevent="activate(p.id, tile)"
            @keydown.space.prevent="activate(p.id, tile)"
            @contextmenu.prevent
          >
            <TileFace :tile="tile" :size="size" />
            <span v-if="status.get(tile.id) === 'running'" class="absolute inset-0 grid place-items-center rounded-[22px] bg-bg/50">
              <LoaderCircle class="animate-spin" :size="20" />
            </span>
            <HapticSwitch />
          </label>
          <button
            v-if="editing && p.tiles.length < LIMITS.tiles"
            type="button"
            class="grid aspect-square place-items-center rounded-[22px] border border-dashed border-line-strong text-muted"
            aria-label="Add button"
            :disabled="deckHistory.saving"
            @click="addTile(p)"
          >
            <Plus :size="26" />
          </button>
        </div>
        <div v-if="p.tiles.length === 0 && !editing" class="flex flex-col items-center gap-3 py-16 text-center text-muted">
          <p class="text-[15px]">No buttons on this page yet.</p>
          <button type="button" class="h-10 rounded-full bg-surface-3 px-4 text-[14px] font-medium text-text" @click="(addTile(p), (editing = true))">
            Add a button
          </button>
        </div>
        <p v-if="editing" class="pt-4 text-center text-[12px] text-faint">Drag tabs or buttons to reorder. Tap the selected tab to edit the page.</p>
      </section>
    </div>

    <div
      v-if="dragged && press"
      class="pointer-events-none fixed z-30 rounded-[22px] border border-line-strong shadow-2xl"
      :class="!dragged.color && 'bg-surface-2'"
      :style="{ left: `${ghost.x}px`, top: `${ghost.y}px`, width: `${press.width}px`, height: `${press.height}px`, transform: 'scale(1.06)', ...tileStyle(dragged) }"
    >
      <TileFace :tile="dragged" :size="grids[index]?.size" />
    </div>

    <TileEditor
      v-if="tileEdit"
      :tile="tileEdit.tile"
      :is-new="tileEdit.isNew"
      :busy="deckHistory.saving"
      @save="saveTile"
      @remove="removeTile"
      @duplicate="duplicateTile"
      @close="tileEdit = null"
    />
    <PageEditor
      v-if="editedPage"
      :page="editedPage"
      :index="pages.indexOf(editedPage)"
      :count="pages.length"
      :busy="deckHistory.saving"
      @save="savePage"
      @move="movePage"
      @remove="removePage"
      @close="pageEdit = null"
    />
    <Sheet v-if="choosingStarter" title="Starter pages" :closable="!deckHistory.saving" @close="choosingStarter = false">
      <button
        v-for="starter in STARTER_PAGES"
        :key="starter.appId"
        type="button"
        class="mb-2 flex min-h-14 w-full items-center gap-3 rounded-2xl bg-surface-2 px-4 py-2 text-left disabled:opacity-50"
        :disabled="deckHistory.saving"
        @click="addStarter(starter)"
      >
        <Plus :size="18" class="shrink-0 text-accent" />
        <span class="min-w-0">
          <span class="block text-[15px]">{{ starter.name }}</span>
          <span class="block text-[13px] text-muted">{{ starter.tiles.map((tile) => tile.label).join(' · ') }}</span>
        </span>
      </button>
    </Sheet>
  </div>
</template>

<style scoped>
.tile {
  box-shadow: 0 1px 0 rgb(0 0 0 / 0.25);
}
.wiggle {
  animation: wiggle 260ms ease-in-out infinite alternate;
}
.wiggle:nth-child(2n) {
  animation-delay: -130ms;
}
@keyframes wiggle {
  from {
    transform: rotate(-0.8deg);
  }
  to {
    transform: rotate(0.8deg);
  }
}
.shake {
  animation: shake 300ms ease;
}
@keyframes shake {
  25% {
    transform: translateX(-4px);
  }
  75% {
    transform: translateX(4px);
  }
}
</style>
