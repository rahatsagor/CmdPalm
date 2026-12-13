<script setup lang="ts">
import { LoaderCircle } from '@lucide/vue'
import { ref, shallowReactive } from 'vue'
import { actionSymbol, describe } from '@/lib/actions'
import { appNames } from '@/lib/apps'
import { labels, notify, runAction, state } from '@/lib/connection'
import { viewerFullscreen } from '@/lib/display'
import { haptic } from '@/lib/haptics'
import type { Action } from '@/lib/protocol'
import { settings } from '@/lib/settings'
import { symbol } from '@/lib/symbols'
import AppIcon from './AppIcon.vue'

const row = ref<HTMLElement>()
const pending = shallowReactive(new Set<Action>())

function available(action: Action) {
  if (state.status !== 'connected' || state.paused || viewerFullscreen.value) return false
  if (action.kind === 'system' && action.name === 'findPointer') return state.features.findPointer
  if (action.kind === 'app' || action.kind === 'shortcut') return !pending.has(action)
  return state.features.permission
}

async function run(action: Action) {
  if (!available(action) || document.visibilityState === 'hidden' || settings.tab !== 'trackpad') return
  // Avoid queuing a second launch or toggle. Keys and volume can repeat freely.
  if (action.kind === 'app' || action.kind === 'shortcut') pending.add(action)
  haptic('light')
  const { ok, message } = await runAction(action)
  pending.delete(action)
  if (!ok && message && row.value?.isConnected && !document.hidden && available(action)) {
    haptic('error')
    notify(message, 'error')
  }
}
</script>

<template>
  <div ref="row" class="quick-actions flex shrink-0 gap-1.5" role="group" aria-label="Quick Actions">
    <button
      v-for="({ label, action }, index) in settings.quickActions"
      :key="index"
      type="button"
      class="flex h-12 min-w-0 flex-1 flex-col items-center justify-center gap-0.5 rounded-xl border border-line bg-surface px-1 text-[12px] font-medium active:bg-key-down disabled:opacity-40"
      :title="describe(action, labels, appNames)"
      :aria-busy="pending.has(action)"
      :disabled="!available(action)"
      @click="run(action)"
    >
      <LoaderCircle v-if="pending.has(action)" :size="17" class="shrink-0 animate-spin text-accent" />
      <AppIcon v-else-if="action.kind === 'app'" :id="action.id" :size="20" />
      <component :is="symbol(actionSymbol(action))" v-else :size="17" class="shrink-0 text-accent" />
      <span class="max-w-full truncate">{{ label || describe(action, labels, appNames, 'short') }}</span>
    </button>
  </div>
</template>

<style scoped>
@container pad (width >= 520px) {
  .quick-actions button { flex-direction: row; gap: 0.5rem; padding-inline: 0.5rem; }
}
@container pad (height < 136px) {
  .quick-actions { display: none; }
}
</style>
