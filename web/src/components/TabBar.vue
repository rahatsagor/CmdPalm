<script setup lang="ts">
import { settings } from '@/lib/settings'
import { selectTab, TABS } from '@/lib/tabs'
</script>

<template>
  <!-- The home indicator needs less room than the full inset reserves. -->
  <nav class="tab-bar safe-x shrink-0 border-t border-line bg-bg" aria-label="Sections">
    <div class="mx-auto flex h-[52px] max-w-xl" role="tablist">
      <button
        v-for="tab in TABS"
        :key="tab.id"
        type="button"
        role="tab"
        :aria-selected="settings.tab === tab.id"
        class="my-1 flex min-w-0 flex-1 flex-col items-center justify-center gap-0.5 rounded-xl transition-colors"
        :class="settings.tab === tab.id ? 'bg-accent-soft text-accent' : 'text-muted'"
        @click="selectTab(tab.id)"
      >
        <component :is="tab.icon" :size="22" :stroke-width="settings.tab === tab.id ? 2.2 : 1.8" />
        <span class="tab-name text-[11px] font-medium" :class="settings.tab === tab.id && 'text-text'">{{ tab.label }}</span>
      </button>
    </div>
  </nav>
</template>

<style scoped>
.tab-bar {
  padding-bottom: max(calc(env(safe-area-inset-bottom) - 14px), 4px);
}
@media (max-width: 349px) {
  .tab-name { font-size: 10px; }
}
</style>
