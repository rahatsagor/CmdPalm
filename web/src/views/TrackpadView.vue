<script setup lang="ts">
import { Keyboard, KeyboardOff, Locate, Mic, Square } from '@lucide/vue'
import { computed, nextTick, onBeforeUnmount, onDeactivated, ref } from 'vue'
import ClickBar from '@/components/ClickBar.vue'
import Composer from '@/components/Composer.vue'
import ModifierStrip from '@/components/ModifierStrip.vue'
import QuickActions from '@/components/QuickActions.vue'
import ScrollRail from '@/components/ScrollRail.vue'
import TrackpadSurface from '@/components/TrackpadSurface.vue'
import { send, state } from '@/lib/connection'
import { haptic } from '@/lib/haptics'
import { onPageHidden } from '@/lib/heldPointers'
import { modifiers, typeText } from '@/lib/input'
import { layout } from '@/lib/layout'
import { settings } from '@/lib/settings'
import { startVoice, stopVoice, voice, voiceSupported } from '@/lib/voice'

const typing = ref(false)
const composer = ref<InstanceType<typeof Composer>>()
const touched = ref(false)
const micUsed = ref(false)
const micAvailable = computed(() => location.protocol === 'https:' && state.features.voice && voiceSupported())
const micOn = computed(() => micUsed.value && (voice.starting || voice.active))
const showClickRow = computed(() => !typing.value && (settings.clickButtons || micAvailable.value || state.features.findPointer))

// In landscape the click and dictation controls sit right of the trackpad.
const atEdge = computed(() => !layout.compact || settings.scrollStripSide !== 'right' || !showClickRow.value)

function findPointer() {
  if (!state.features.findPointer || state.paused) return
  if (send({ t: 'action', action: { kind: 'system', name: 'findPointer' } })) haptic('light')
}

function toggleDictation() {
  if (micOn.value) {
    void stopVoice()
    return
  }
  micUsed.value = true
  haptic('medium')
  let addSpace = false
  void startVoice((phrase) => {
    modifiers.clearLatched()
    if (typeText(addSpace && !/^\s/.test(phrase) ? ` ${phrase}` : phrase)) addSpace = !/\s$/.test(phrase)
  })
}

function cancelDictation() {
  if (!micUsed.value) return
  micUsed.value = false
  void stopVoice(true)
}
onDeactivated(cancelDictation)
onBeforeUnmount(cancelDictation)
onPageHidden(cancelDictation)

async function toggleTyping() {
  typing.value = !typing.value
  if (typing.value) {
    cancelDictation()
    await nextTick()
    composer.value?.focus()
  }
}
</script>

<template>
  <div class="flex h-full flex-col gap-2 px-2 pt-1 pb-2 [container:typing_/_size]" :class="layout.compact && 'pt-2'">
    <!-- Landscape phones put the keys and buttons beside the trackpad. -->
    <div class="flex min-h-0 flex-1 gap-2" :class="!layout.compact && 'flex-col'">
      <ModifierStrip v-if="!typing" :vertical="layout.compact">
        <button
          type="button"
          class="key grid shrink-0 place-items-center rounded-[9px] bg-key text-muted active:bg-key-down"
          :class="layout.compact ? 'min-h-0 flex-1' : 'w-12'"
          aria-label="Type on the Mac"
          @click="toggleTyping"
        >
          <Keyboard :size="19" />
        </button>
      </ModifierStrip>

      <div class="flex min-h-0 min-w-0 flex-1 flex-col gap-2 [container:pad_/_size]">
        <QuickActions v-if="settings.showQuickActions && !typing" />
        <TrackpadSurface class="min-h-0 w-auto! min-w-0 flex-1" :edge="atEdge" @pointerdown.capture="touched = true">
          <ScrollRail v-if="settings.scrollStrip !== 'off'" />
          <div
            v-if="!touched && !typing"
            class="pointer-events-none absolute inset-0 grid place-items-center px-10 text-center text-[13px] leading-relaxed text-muted transition-opacity"
          >
            <p>
              One finger moves the pointer · Two fingers scroll<br />
              <template v-if="settings.tapToClick">Tap to click<span v-if="settings.twoFingerTapRightClick"> · </span></template>
              <template v-if="settings.twoFingerTapRightClick">Two-finger tap to right-click</template>
              <template v-if="!settings.tapToClick && !settings.twoFingerTapRightClick && settings.clickButtons">Use the Click and Right-click buttons</template>
            </p>
          </div>
        </TrackpadSurface>
      </div>

      <div v-if="showClickRow" class="flex min-w-0 shrink-0 gap-1.5" :class="layout.compact && 'flex-col'">
        <ClickBar v-if="settings.clickButtons" class="min-h-0 flex-1" :vertical="layout.compact" />
        <button
          v-if="state.features.findPointer"
          type="button"
          class="flex h-14 min-w-14 shrink-0 items-center justify-center gap-2 rounded-2xl border border-line bg-pad text-muted active:bg-key-down active:text-accent disabled:opacity-40"
          :class="!settings.clickButtons && !layout.compact && 'flex-1'"
          aria-label="Find My Pointer"
          title="Highlight the pointer on the Mac without moving it"
          :disabled="state.status !== 'connected' || state.paused"
          @click="findPointer"
        >
          <Locate :size="20" />
          <span v-if="!settings.clickButtons && !layout.compact" class="text-[13px] font-medium">Find My Pointer</span>
        </button>
        <button
          v-if="micAvailable"
          type="button"
          class="grid h-14 min-w-14 shrink-0 place-items-center rounded-2xl border border-line transition-colors"
          :class="micOn ? 'bg-bad text-white' : 'bg-pad text-muted'"
          :aria-label="micOn ? 'Stop dictation' : 'Dictate'"
          @click="toggleDictation"
        >
          <Square v-if="micOn" :size="16" fill="currentColor" />
          <Mic v-else :size="20" />
        </button>
      </div>
    </div>

    <p v-if="micUsed && (micOn || voice.error)" class="px-2 text-center text-[13px]" :class="voice.error ? 'max-h-24 overflow-y-auto text-bad' : 'truncate text-muted'" role="status">
      {{ voice.error || (voice.starting ? 'Opening microphone…' : voice.partial || 'Listening…') }}
    </p>

    <div v-if="typing">
      <Composer ref="composer" :compact="settings.simpleTyping" />
      <button
        type="button"
        class="mt-2 flex h-9 w-full items-center justify-center gap-2 rounded-xl text-[13px] font-medium text-muted"
        @click="toggleTyping"
      >
        <KeyboardOff :size="16" /> Hide typing
      </button>
    </div>
  </div>
</template>

<style scoped>
.key {
  box-shadow: 0 1px 0 rgb(0 0 0 / 0.35);
}
</style>
