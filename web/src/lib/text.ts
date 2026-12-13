// Live typing: turn each change in a text field into "delete N, insert S"
// against the end of the text, which is where the Mac's caret is.

const segmenter = typeof Intl !== 'undefined' && 'Segmenter' in Intl ? new Intl.Segmenter(undefined, { granularity: 'grapheme' }) : null

/** One Delete removes one user-perceived character. Older browsers fall back to code points. */
function characterCount(text: string, stopAt = Infinity): number {
  let count = 0
  for (const _ of segmenter?.segment(text) ?? text) {
    if (++count === stopAt) break
  }
  return count
}

export function exceedsCharacters(text: string, limit: number): boolean {
  return text.length > limit && characterCount(text, limit + 1) > limit
}

function characterStart(text: string, offset: number): number {
  if (!offset || offset === text.length) return offset
  if (segmenter) return segmenter.segment(text).containing(offset)!.index
  return text.codePointAt(offset - 1)! > 0xffff ? offset - 1 : offset
}

/**
 * Undo the typographic quotes, dashes and ellipses that phone keyboards put
 * in as you type (Smart Punctuation on iPhone). A shell reads them as other
 * characters, so a quoted argument or an option like --help stops working.
 */
export function plainPunctuation(text: string): string {
  return text
    .replace(/[“”„‟″]/g, '"')
    .replace(/[‘’‚‛′]/g, "'")
    .replace(/—/g, '--')
    .replace(/–/g, '-')
    .replace(/…/g, '...')
}

/** A field the on-screen keyboard types into. */
export function isTextField(el: Element | null): boolean {
  if (el instanceof HTMLTextAreaElement) return true
  if (el instanceof HTMLInputElement) return !['checkbox', 'radio', 'button', 'range', 'submit', 'reset', 'color', 'file'].includes(el.type)
  return el instanceof HTMLElement && el.isContentEditable
}

export function diff(previous: string, next: string): { delete: number; insert: string } {
  let common = 0
  while (common < previous.length && previous[common] === next[common]) common++
  // An accent, emoji modifier or joiner can change the *last* shared
  // character. Check its boundary on both sides, not the whole draft.
  common = Math.min(characterStart(previous, common), characterStart(next, common))
  return { delete: characterCount(previous.slice(common)), insert: next.slice(common) }
}
