<script setup lang="ts">
import { AppWindow } from '@lucide/vue'
import { computed, ref, watch, watchEffect } from 'vue'
import { state } from '@/lib/connection'
import { appIcon, loadAppIcon, observeIcon } from '@/lib/icons'

const props = withDefaults(defineProps<{ id: string; size?: number; lazy?: boolean }>(), { size: 48 })
const frame = ref<HTMLElement>()
const visible = ref(false)
watchEffect((cleanup) => {
  if (!props.lazy || typeof IntersectionObserver === 'undefined') visible.value = true
  else if (frame.value) cleanup(observeIcon(frame.value, (shown) => { visible.value = shown }))
})

const failed = ref(false)
const src = ref<string>()
const fallback = computed(() => failed.value || !props.id || (visible.value && !state.sessionKey))
watch(
  () => [props.id, props.size, visible.value && state.sessionKey] as const,
  ([id, size, key], _, cleanup) => {
    failed.value = false
    src.value = undefined
    if (!id || !key) return
    src.value = appIcon(id, size)
    if (src.value) return
    let current = true
    cleanup(() => { current = false })
    loadAppIcon(id, size).then(
      (url) => {
        if (current) src.value = url
      },
      () => {
        if (current) failed.value = true
      },
    )
  },
  { immediate: true },
)
</script>

<template>
  <span
    ref="frame"
    class="pointer-events-none grid place-items-center select-none"
    :class="fallback && 'rounded-[22%] bg-surface-3 text-muted'"
    :style="{ width: `${size}px`, height: `${size}px` }"
  >
    <AppWindow v-if="fallback" :size="size * 0.5" />
    <img v-else-if="src" :src="src" :width="size" :height="size" alt="" draggable="false" @error="failed = true" />
  </span>
</template>
