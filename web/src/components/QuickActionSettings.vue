<script setup lang="ts">
import { ArrowDown, ArrowUp, ChevronRight, Plus, Trash2 } from '@lucide/vue'
import { computed, ref } from 'vue'
import { ACTION_KINDS, actionProblem, actionSymbol, defaultAction, describe } from '@/lib/actions'
import { appNames } from '@/lib/apps'
import { labels } from '@/lib/connection'
import { clone } from '@/lib/deck'
import { QUICK_KINDS, QUICK_LIMITS, settings, type QuickAction } from '@/lib/settings'
import { symbol } from '@/lib/symbols'
import ActionEditor from './ActionEditor.vue'
import Sheet from './Sheet.vue'

const excluded = ACTION_KINDS.map(item => item.kind).filter(kind => !QUICK_KINDS.includes(kind))
const editor = ref<{ index: number; original?: QuickAction; draft: QuickAction }>()
// A newer setup from the Mac can replace the row while the editor is open.
const changed = computed(() => !!editor.value && settings.quickActions[editor.value.index] !== editor.value.original)
const problem = computed(() => {
  if (!editor.value) return ''
  if (changed.value) return 'The shortcuts changed on reconnect. Close this editor and choose a shortcut again.'
  return actionProblem(editor.value.draft.action)
})

function name(button: QuickAction) {
  return button.label || describe(button.action, labels.value, appNames.value)
}

function edit(index: number) {
  const original = settings.quickActions[index]
  editor.value = { index, original, draft: original ? clone(original) : { label: '', action: defaultAction('system') } }
}

function save() {
  if (!editor.value || problem.value) return
  const { index, draft } = editor.value
  settings.quickActions.splice(index, 1, { label: draft.label.trim(), action: draft.action })
  editor.value = undefined
}

function remove() {
  if (!editor.value?.original || changed.value || settings.quickActions.length <= 1) return
  settings.quickActions.splice(editor.value.index, 1)
  editor.value = undefined
}

function move(index: number, by: number) {
  const row = settings.quickActions
  const target = index + by
  if (!row[index] || !row[target]) return
  ;[row[index], row[target]] = [row[target], row[index]]
}
</script>

<template>
  <div v-for="(item, index) in settings.quickActions" :key="index" class="flex items-center border-t border-line">
    <button type="button" class="flex min-h-13 min-w-0 flex-1 items-center gap-2 py-2 text-left" :aria-label="`Edit ${name(item)}`" @click="edit(index)">
      <component :is="symbol(actionSymbol(item.action))" :size="17" class="shrink-0 text-accent" />
      <span class="min-w-0 flex-1">
        <span class="block truncate text-[14px] font-medium">{{ name(item) }}</span>
        <span v-if="item.label" class="block truncate text-[12px] text-muted">{{ describe(item.action, labels, appNames) }}</span>
      </span>
      <ChevronRight :size="15" class="shrink-0 text-muted" />
    </button>
    <button type="button" class="move" :disabled="!index" :aria-label="`Move ${name(item)} up`" @click="move(index, -1)"><ArrowUp :size="16" /></button>
    <button type="button" class="move" :disabled="index === settings.quickActions.length - 1" :aria-label="`Move ${name(item)} down`" @click="move(index, 1)"><ArrowDown :size="16" /></button>
  </div>
  <button
    v-if="settings.quickActions.length < QUICK_LIMITS.count"
    type="button"
    class="flex h-12 w-full items-center gap-2 border-t border-line text-[14px] font-medium text-accent"
    @click="edit(settings.quickActions.length)"
  ><Plus :size="17" />Add quick action</button>

  <Sheet v-if="editor" :title="editor.original ? 'Edit action' : 'New action'" full @close="editor = undefined">
    <template #actions>
      <button v-if="editor.original && settings.quickActions.length > 1 && !changed" type="button" class="grid size-11 place-items-center text-bad" aria-label="Remove quick action" title="Remove quick action" @click="remove"><Trash2 :size="17" /></button>
      <button type="button" class="h-11 rounded-full bg-accent px-4 text-[14px] font-semibold text-accent-text disabled:opacity-40" :disabled="!!problem" @click="save">Save</button>
    </template>
    <label class="mb-4 block text-[13px] text-muted">
      Label (optional)
      <input
        v-model="editor.draft.label"
        :maxlength="QUICK_LIMITS.label"
        :placeholder="describe(editor.draft.action, labels, appNames)"
        class="mt-1 h-11 w-full rounded-xl border border-line bg-surface-2 px-3 text-[16px] text-text outline-none focus:border-accent"
        autocomplete="off"
      />
    </label>
    <p v-if="problem" role="alert" class="mb-2 text-[13px] text-bad">{{ problem }}</p>
    <ActionEditor v-model="editor.draft.action" :exclude="excluded" />
  </Sheet>
</template>

<style scoped>
@reference '../style.css';
.move {
  @apply grid size-11 shrink-0 place-items-center rounded-xl text-muted active:bg-surface-3 disabled:opacity-25;
}
</style>
