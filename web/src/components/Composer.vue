<script setup lang="ts">
import { ArrowDown, ArrowLeft, ArrowRight, ArrowUp, ClipboardPaste, CornerDownLeft, Delete, Eraser, Mic, Send, Square } from '@lucide/vue'
import { computed, onBeforeUnmount, onDeactivated, ref, watch } from 'vue'
import { caretRevision, state } from '@/lib/connection'
import { viewerFullscreen } from '@/lib/display'
import { haptic, holdPointer, keyHaptic } from '@/lib/haptics'
import { onPageHidden, useHeldPointers } from '@/lib/heldPointers'
import { edit, keyDown, keyUp, modifiers, pasteText, tap, tapChar, typeText } from '@/lib/input'
import { Key } from '@/lib/keys'
import { settings } from '@/lib/settings'
import { diff, exceedsCharacters } from '@/lib/text'
import { startVoice, stopVoice, voice, voiceSupported } from '@/lib/voice'
import HapticSwitch from './HapticSwitch.vue'
import ModifierStrip from './ModifierStrip.vue'

const props = withDefaults(defineProps<{ autofocus?: boolean; compact?: boolean; draft?: { text: string } }>(), { autofocus: false, compact: false })

const field = ref<HTMLTextAreaElement>()
const text = ref(props.draft?.text ?? '')
/** What the Mac has received from this field in live mode. */
let sent = ''
let composing: false | 'active' | 'interrupted' = false

const canType = computed(() => state.status === 'connected' && !state.paused && state.features.permission && !viewerFullscreen.value)
const reviewDraft = ref(settings.liveTyping && !!text.value)
const live = computed(() => settings.liveTyping && !reviewDraft.value)
// Long sessions would make every diff slower and Delete key bursts larger.
const MAX_LIVE = 2000

function syncLive(): boolean {
  if (!live.value || composing || !canType.value) return false
  const next = text.value
  const change = diff(sent, next)
  if (change.delete === 0 && !change.insert) return true
  // A waiting one-shot modifier turns a single typed character into a shortcut.
  if (modifiers.pending() && change.delete === 0 && !exceedsCharacters(change.insert, 1) && tapChar(change.insert)) {
    text.value = sent
    return true
  }
  // Unsent changes stay in the next diff instead of being counted as typed.
  if (!edit(change.delete, change.insert)) return false
  modifiers.clearLatched()
  sent = next
  if (exceedsCharacters(sent, MAX_LIVE)) reset()
  return true
}

function reset() {
  text.value = ''
  sent = ''
  composing = false
  reviewDraft.value = false
}

// Keep just an unsent suffix, or the full draft if a correction changed
// earlier words. Never replay deletions against a different Mac caret.
function forgetCaret() {
  // v-model only receives the finished word at compositionend. Keep the
  // sent prefix until then, or the entire phrase could be sent again.
  if (composing) {
    composing = 'interrupted'
    return
  }
  if (text.value.startsWith(sent)) text.value = text.value.slice(sent.length)
  sent = ''
  reviewDraft.value = settings.liveTyping && !!text.value
}

watch(canType, ready => { if (ready) forgetCaret() }, { flush: 'sync' })
// The preference is shared, but a draft belongs to just one typing panel.
watch(() => settings.liveTyping, forgetCaret, { flush: 'sync' })
onDeactivated(forgetCaret)

function onBeforeInput(event: InputEvent) {
  if (!live.value || !canType.value) return
  // Delete / Return on an empty field still reach the Mac.
  if (event.inputType === 'deleteContentBackward' && text.value === '') {
    event.preventDefault()
    tap(Key.Delete)
  } else if ((event.inputType === 'insertLineBreak' || event.inputType === 'insertParagraph') && !composing) {
    event.preventDefault()
    tap(Key.Return)
    reset()
  }
}

function onKeydown(event: KeyboardEvent) {
  if (event.isComposing || composing || !canType.value) return
  if (event.key === 'Enter' && !event.shiftKey) {
    event.preventDefault()
    if (live.value) {
      tap(Key.Return)
      reset()
    } else submit()
  } else if (event.key === 'Backspace' && text.value === '' && live.value) {
    event.preventDefault()
    tap(Key.Delete)
  }
}

function submit() {
  if (!canType.value || composing) return
  // A one-letter draft is text, not a shortcut with an old modifier.
  if (reviewDraft.value) modifiers.clearLatched()
  if (!typeText(text.value)) return
  reset()
  haptic('light')
}

function toggleLive() {
  if (live.value) {
    settings.liveTyping = false
    return
  }
  // Only an explicit tap in this panel can send its existing draft.
  if (reviewDraft.value) return submit()
  settings.liveTyping = true
  reviewDraft.value = false
  if (syncLive()) reset()
  else settings.liveTyping = false
}

function finishComposition() {
  if (!composing) return
  const interrupted = composing === 'interrupted'
  composing = false
  if (interrupted) forgetCaret()
  else syncLive()
}

const voiceOk = computed(() => state.features.voice && voiceSupported())
const micOn = computed(() => voice.active || voice.starting)
let usedMic = false
let pasteRequest = 0

async function toggleVoice() {
  if (micOn.value) {
    await stopVoice()
    return
  }
  usedMic = true
  haptic('medium')
  await startVoice((phrase) => {
    const spaced = text.value && !/\s$/.test(text.value) ? ` ${phrase}` : phrase
    text.value += spaced
    if (live.value) syncLive()
  })
}

// A delayed result belongs to this typing session, not whichever Mac
// window is in front when a permission prompt or transcription finishes.
function cancelPending() {
  pasteRequest++
  if (usedMic) {
    usedMic = false
    void stopVoice(true)
  }
}
onDeactivated(cancelPending)
onBeforeUnmount(() => {
  cancelPending()
  if (!props.draft) return
  // The embedded keyboard unmounts even when the preview stays pinned.
  // Preserve an unfinished IME word without committing it to the Mac.
  if (composing && field.value) text.value = field.value.value
  composing = false
  forgetCaret()
  props.draft.text = text.value
})
watch(caretRevision, () => {
  cancelPending()
  forgetCaret()
}, { flush: 'sync' })
onPageHidden(() => {
  cancelPending()
  if (document.visibilityState === 'hidden') forgetCaret()
})

// Browsers only offer the clipboard on secure (HTTPS) pages.
const canPaste = typeof navigator.clipboard?.readText === 'function'

function pasteFromPhone() {
  const request = ++pasteRequest
  navigator.clipboard
    .readText()
    .then((value) => {
      if (request === pasteRequest && canType.value && value && pasteText(value) && live.value) reset()
    })
    .catch(() => { if (request === pasteRequest) field.value?.focus() })
}

const arrows = [
  { code: Key.Left, icon: ArrowLeft, label: 'Left' },
  { code: Key.Down, icon: ArrowDown, label: 'Down' },
  { code: Key.Up, icon: ArrowUp, label: 'Up' },
  { code: Key.Right, icon: ArrowRight, label: 'Right' },
  { code: Key.Delete, icon: Delete, label: 'Delete' },
  { code: Key.Return, icon: CornerDownLeft, label: 'Return' },
]

const fingers = useHeldPointers(keyUp)

function tapToolbarKey(code: number) {
  if (!canType.value) return
  if (live.value) reset()
  tap(code)
}

function down(code: number, event: PointerEvent) {
  if (!canType.value) return
  if (live.value) reset()
  holdPointer(event, true)
  ;(event.currentTarget as HTMLElement).setPointerCapture(event.pointerId)
  keyDown(event.pointerId, code)
  fingers.hold(event.pointerId)
  keyHaptic()
}

function up(event: PointerEvent) {
  fingers.lift(event.pointerId)
  keyUp(event.pointerId)
}

// A screen reader's click has no press before it (a detail of 0), so it taps
// the key here. The hidden switch's own copy of the click is ignored.
function onClick(code: number, event: MouseEvent) {
  if (event.detail === 0 && !(event.target instanceof HTMLInputElement)) tapToolbarKey(code)
}

defineExpose({ focus: () => field.value?.focus() })
</script>

<template>
  <div class="flex flex-col gap-2">
    <ModifierStrip v-if="!compact" class="typing-tools" />
    <div v-if="!compact" class="typing-tools flex h-11 gap-1.5">
      <label
        v-for="key in arrows"
        :key="key.code"
        role="button"
        class="key relative grid min-w-0 flex-1 touch-none place-items-center rounded-[9px] bg-key text-muted active:bg-key-down"
        tabindex="0"
        :aria-label="key.label"
        @pointerdown="down(key.code, $event)"
        @pointerup="up"
        @pointercancel="up"
        @lostpointercapture.self="up"
        @click="onClick(key.code, $event)"
        @keydown.enter.prevent="tapToolbarKey(key.code)"
        @keydown.space.prevent="tapToolbarKey(key.code)"
        @contextmenu.prevent
      >
        <component :is="key.icon" :size="18" />
        <HapticSwitch />
      </label>
    </div>

    <div class="rounded-2xl border border-line bg-surface-2 focus-within:border-accent/60">
      <p v-if="reviewDraft" role="status" class="px-3 pt-2.5 text-[13px] text-muted">Live paused. Send or clear this draft to resume.</p>
      <div v-if="micOn || voice.error" class="flex items-center gap-2 px-3 pt-2.5 text-[13px]" role="status">
        <span v-if="voice.active" class="size-2 shrink-0 rounded-full bg-bad" :style="{ transform: `scale(${1 + voice.level * 2.5})` }" />
        <span v-if="voice.error" class="text-bad">{{ voice.error }}</span>
        <span v-else class="truncate text-muted">{{ voice.starting ? 'Opening microphone…' : voice.partial || 'Listening…' }}</span>
      </div>
      <textarea
        ref="field"
        v-model="text"
        :autofocus="autofocus"
        rows="2"
        enterkeyhint="send"
        autocapitalize="sentences"
        autocomplete="off"
        spellcheck="true"
        :placeholder="live ? 'Type directly on the Mac' : 'Type, then send to the Mac'"
        class="block max-h-40 min-h-16 w-full resize-none bg-transparent px-3 py-2.5 text-[16px] leading-snug outline-none placeholder:text-faint"
        aria-label="Text to type on the Mac"
        @input="syncLive"
        @beforeinput="onBeforeInput"
        @keydown="onKeydown"
        @compositionstart="composing = 'active'"
        @compositionend="finishComposition"
        @blur="finishComposition"
      />
      <div class="flex items-center gap-1 px-1.5 pb-1.5">
        <button
          type="button"
          class="h-8 rounded-full px-3 text-[12px] font-medium transition-colors"
          :class="live ? 'bg-accent-soft text-accent' : 'bg-surface-3 text-muted'"
          :aria-pressed="live"
          @click="toggleLive"
        >
          Live
        </button>
        <button
          v-if="canPaste"
          type="button"
          class="grid size-8 place-items-center rounded-full text-muted"
          aria-label="Paste the phone clipboard on the Mac"
          :disabled="!canType"
          @click="pasteFromPhone"
        >
          <ClipboardPaste :size="17" />
        </button>
        <button v-if="text || reviewDraft" type="button" class="grid size-8 place-items-center rounded-full text-muted" aria-label="Clear the field (keeps the Mac’s text)" @click="reset">
          <Eraser :size="17" />
        </button>
        <span class="flex-1" />
        <button
          v-if="voiceOk"
          type="button"
          class="grid size-9 place-items-center rounded-full transition-colors"
          :class="micOn ? 'bg-bad text-white' : 'bg-surface-3 text-text'"
          :aria-label="micOn ? 'Stop dictation' : 'Dictate'"
          @click="toggleVoice"
        >
          <Square v-if="micOn" :size="14" fill="currentColor" />
          <Mic v-else :size="18" />
        </button>
        <button
          v-if="!live"
          type="button"
          class="grid size-9 place-items-center rounded-full bg-accent text-accent-text disabled:opacity-40"
          :disabled="!text || !canType"
          aria-label="Type on the Mac"
          @click="submit()"
        >
          <Send :size="17" />
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
/* The phone keyboard can leave much less space than the layout viewport.
   Keep the field and its actions above the navigation while it is open. */
@container typing (max-height: 344px) {
  .typing-tools { display: none; }
}
@container typing (max-height: 250px) {
  /* Keep both rows; trim the padding instead of cutting off the second line. */
  textarea { min-height: 44px; padding-block: 4px; line-height: 1.25; }
}
.key {
  box-shadow: 0 1px 0 rgb(0 0 0 / 0.35);
}
</style>
