import { describe, expect, it } from 'vitest'
import { diff, exceedsCharacters, plainPunctuation } from '../src/lib/text'

describe('live typing', () => {
  it('replaces the last character when composition extends or shortens it', () => {
    expect(diff('cafe', 'cafe\u0301')).toEqual({ delete: 1, insert: 'e\u0301' })
    expect(diff('cafe\u0301', 'cafe')).toEqual({ delete: 1, insert: 'e' })
    expect(diff('a\u{1f469}', 'a\u{1f469}\u200d\u{1f4bb}')).toEqual({ delete: 1, insert: '\u{1f469}\u200d\u{1f4bb}' })
  })

  it('counts whole characters in a corrected suffix, even across a shared surrogate', () => {
    expect(diff('a\u{1f600}e\u0301', 'a\u{1f601}!')).toEqual({ delete: 2, insert: '\u{1f601}!' })
    const word = 'e\u0301'.repeat(2000)
    expect(diff(word, `${word}!`)).toEqual({ delete: 0, insert: '!' })
    expect(exceedsCharacters(word, 2000)).toBe(false)
    expect(exceedsCharacters(`${word}!`, 2000)).toBe(true)
  })
})

describe('plain punctuation for shell commands', () => {
  it('turns smart quotes, dashes and ellipses back into what was typed', () => {
    expect(plainPunctuation('say “hi” ; echo ‘a’ >> ~/log — done…')).toBe(`say "hi" ; echo 'a' >> ~/log -- done...`)
    expect(plainPunctuation('ls -la; echo "ok"')).toBe('ls -la; echo "ok"')
  })
})
