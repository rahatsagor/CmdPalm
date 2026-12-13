<script setup lang="ts">
import {
  FastForward, Lightbulb, LightbulbOff, Pause, Play, Rewind, SkipBack, SkipForward, Sun, SunDim, Volume1, Volume2, VolumeX,
} from '@lucide/vue'
import { computed, onBeforeUnmount, onDeactivated, ref, watch } from 'vue'
import { send, state } from '@/lib/connection'
import { haptic } from '@/lib/haptics'
import { onPageHidden } from '@/lib/heldPointers'
import { pressMedia } from '@/lib/input'
import type { MediaKey } from '@/lib/protocol'

// Media keys act on whatever the Mac's Now Playing app is.
const held = ref<MediaKey | null>(null)
let holder: number | null = null
let release: (() => void) | null = null

function down(key: MediaKey, event: PointerEvent) {
  event.preventDefault()
  if (held.value) return
  ;(event.currentTarget as HTMLElement).setPointerCapture(event.pointerId)
  held.value = key
  holder = event.pointerId
  release = pressMedia(key)
  haptic('light')
}
function up(key: MediaKey, event: PointerEvent) {
  // A second finger on a held key mustn't let go of it when it lifts.
  if (held.value !== key || event.pointerId !== holder) return
  letGo()
}
function letGo() {
  held.value = null
  holder = null
  release?.()
  release = null
}
// Taps act on pointerdown, and their click has a detail of 1 or more. A
// click from a keyboard or screen reader has none, so it taps the key here.
function activate(key: MediaKey, event: MouseEvent) {
  if (event.detail !== 0 || held.value) return
  pressMedia(key)()
  haptic('light')
}
// The slider shows our own value while dragging, then follows the Mac.
const dragging = ref(false)
const local = ref(state.volume?.value ?? 0.5)
let sendTimer: ReturnType<typeof setTimeout> | undefined
let lastSent = -Infinity

function cancelVolume() {
  clearTimeout(sendTimer)
  sendTimer = undefined
  dragging.value = false
  if (state.volume) local.value = state.volume.value
}

watch(
  () => state.volume?.value,
  (value) => {
    if (value === undefined) return cancelVolume()
    // The slider replaces these buttons; a held one won't see the lift.
    if (held.value === 'volumeUp' || held.value === 'volumeDown') letGo()
    // An echo of an earlier step must not replace the final unsent value.
    if (!dragging.value && sendTimer === undefined) local.value = value
  },
)

// The finger may still be down when the tab changes; its lift never arrives.
function letGoAll() {
  letGo()
  cancelVolume()
}
onDeactivated(letGoAll)
onBeforeUnmount(letGoAll)
onPageHidden(letGoAll)

function flushVolume(muted: boolean) {
  clearTimeout(sendTimer)
  sendTimer = undefined
  lastSent = performance.now()
  send({ t: 'volume', value: local.value, muted })
}

function setVolume(value: number) {
  local.value = value
  if (sendTimer !== undefined) return
  const wait = 60 - (performance.now() - lastSent)
  if (wait <= 0) flushVolume(false)
  else sendTimer = setTimeout(() => flushVolume(false), wait)
}

const muted = computed(() => state.volume?.muted ?? false)
const VolumeIcon = computed(() => (muted.value || local.value === 0 ? VolumeX : local.value < 0.5 ? Volume1 : Volume2))

function toggleMute() {
  if (sendTimer !== undefined) flushVolume(!muted.value)
  else send({ t: 'volume', muted: !muted.value })
  haptic('light')
}

const transport = [
  { key: 'previous' as const, icon: SkipBack, label: 'Previous track', size: 26 },
  { key: 'playPause' as const, icon: null, label: 'Play or pause', size: 34 },
  { key: 'next' as const, icon: SkipForward, label: 'Next track', size: 26 },
]

const extra = [
  { key: 'rewind' as const, icon: Rewind, label: 'Rewind', name: 'Rewind' },
  { key: 'fastForward' as const, icon: FastForward, label: 'Forward', name: 'Fast forward' },
  { key: 'brightnessDown' as const, icon: SunDim, label: 'Dimmer', name: 'Display brightness down' },
  { key: 'brightnessUp' as const, icon: Sun, label: 'Brighter', name: 'Display brightness up' },
  { key: 'illuminationDown' as const, icon: LightbulbOff, label: 'Backlight −', name: 'Keyboard backlight down' },
  { key: 'illuminationUp' as const, icon: Lightbulb, label: 'Backlight +', name: 'Keyboard backlight up' },
]
</script>

<template>
  <div class="media no-scrollbar flex h-full flex-col items-center overflow-y-auto px-4 py-3">
    <div class="controls flex w-full max-w-md flex-1 flex-col justify-center gap-8">
      <div class="transport flex items-center justify-center gap-6" role="group" aria-label="Playback">
        <button
          v-for="item in transport"
          :key="item.key"
          type="button"
          class="grid touch-none place-items-center rounded-full transition-[scale,opacity] active:scale-95"
          :class="[
            item.key === 'playPause' ? 'size-24 bg-text text-bg' : 'size-16 bg-surface-3 text-text',
            held === item.key && 'scale-95 opacity-80',
          ]"
          :aria-label="item.label"
          @pointerdown="down(item.key, $event)"
          @pointerup="up(item.key, $event)"
          @pointercancel="up(item.key, $event)"
          @lostpointercapture.self="up(item.key, $event)"
          @click="activate(item.key, $event)"
        >
          <span v-if="!item.icon" class="flex items-center">
            <Play :size="22" fill="currentColor" /><Pause :size="22" fill="currentColor" />
          </span>
          <component :is="item.icon" v-else :size="item.size" fill="currentColor" />
        </button>
      </div>

      <div class="volume min-w-0 rounded-3xl border border-line bg-surface p-4">
        <div class="flex items-center gap-3">
          <button
            type="button"
            class="grid size-11 shrink-0 place-items-center rounded-full"
            :class="muted ? 'bg-bad/15 text-bad' : 'bg-surface-3 text-text'"
            :aria-label="muted ? 'Unmute' : 'Mute'"
            :aria-pressed="muted"
            @click="toggleMute"
          >
            <component :is="VolumeIcon" :size="20" />
          </button>
          <input
            v-if="state.volume"
            class="slider min-w-0 flex-1"
            type="range"
            min="0"
            max="1"
            step="0.01"
            :value="local"
            :style="{ '--fill': `${local * 100}%` }"
            aria-label="Volume"
            :aria-valuetext="`${Math.round(local * 100)}%`"
            @pointerdown="dragging = true"
            @pointerup="dragging = false"
            @pointercancel="cancelVolume"
            @lostpointercapture="dragging = false"
            @input="setVolume(Number(($event.target as HTMLInputElement).value))"
          />
          <div v-else class="flex flex-1 gap-2">
            <button
              v-for="key in ['volumeDown', 'volumeUp'] as const"
              :key="key"
              type="button"
              class="h-11 flex-1 touch-none rounded-xl bg-surface-3 text-[18px]"
              :aria-label="key === 'volumeUp' ? 'Volume up' : 'Volume down'"
              @pointerdown="down(key, $event)"
              @pointerup="up(key, $event)"
              @pointercancel="up(key, $event)"
              @lostpointercapture.self="up(key, $event)"
              @click="activate(key, $event)"
            >
              {{ key === 'volumeUp' ? '+' : '−' }}
            </button>
          </div>
          <span v-if="state.volume" class="w-10 text-right text-[13px] text-muted tabular-nums">{{ Math.round(local * 100) }}%</span>
        </div>
      </div>

      <div class="extra grid min-w-0 grid-cols-2 gap-2">
        <button
          v-for="item in extra"
          :key="item.key"
          type="button"
          class="flex h-14 touch-none items-center gap-3 rounded-2xl border border-line px-4 text-left text-[14px] whitespace-nowrap transition-colors"
          :class="held === item.key ? 'bg-accent-soft text-accent' : 'bg-surface'"
          :aria-label="item.name"
          @pointerdown="down(item.key, $event)"
          @pointerup="up(item.key, $event)"
          @pointercancel="up(item.key, $event)"
          @lostpointercapture.self="up(item.key, $event)"
          @click="activate(item.key, $event)"
        >
          <component :is="item.icon" :size="19" class="shrink-0" :class="held !== item.key && 'text-muted'" />
          {{ item.label }}
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.media { container: media / size; }
@container media (height < 450px) {
  .controls { gap: 1rem; }
  .volume { padding: 0.625rem; }
  .transport { gap: 1rem; }
  .transport button { width: 3rem; height: 3rem; }
  .transport button:nth-child(2) { width: 4.5rem; height: 4.5rem; }
}
@container media (width >= 430px) and (height < 450px) {
  .controls {
    display: grid;
    max-width: 51rem;
    grid-template-columns: 1fr 1fr;
    grid-template-rows: auto auto;
    align-content: center;
    align-items: center;
    column-gap: clamp(1rem, 4cqw, 2rem);
  }
  .extra { grid-column: 2; grid-row: 1 / 3; }
}
@container media (width < 325px) or ((width >= 430px) and (width < 690px) and (height < 450px)) {
  .extra button { justify-content: center; gap: 0.5rem; padding-inline: 0.25rem; font-size: 13px; }
}
@container media (width >= 430px) and (width < 560px) and (height < 450px) {
  .extra button { flex-direction: column; gap: 0.25rem; }
}
/* With very little height, keep each pair together in a column. Most of
   these buttons repeat on hold, so swiping across them can't scroll. */
@container media (width < 430px) and (height < 355px) {
  .controls { gap: clamp(4px, 6cqh - 8px, 16px); }
  .transport button:nth-child(2) { width: clamp(52px, 25cqh, 72px); height: auto; aspect-ratio: 1; }
  .volume { padding: 2px 8px; }
  .extra { grid-template-columns: repeat(3, 1fr); grid-template-rows: repeat(2, auto); grid-auto-flow: column; gap: 6px; }
  .extra button {
    height: clamp(44px, 21cqh, 56px);
    flex-direction: column;
    justify-content: center;
    padding-inline: 2px;
    gap: 2px;
    font-size: 12px;
    line-height: 1.1;
  }
}
</style>
