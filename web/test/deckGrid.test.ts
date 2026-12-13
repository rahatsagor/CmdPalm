import { describe, expect, it } from 'vitest'
import { deckColumns, MAX_COLUMNS, REFERENCE_WIDTH, tileWidth } from '@/lib/deckGrid'
import { DECK_SIZE } from '@/lib/settings'

describe('deck columns', () => {
  it('uses the page’s columns on a phone held upright', () => {
    expect(deckColumns(4, REFERENCE_WIDTH, 1)).toBe(4)
    expect(deckColumns(4, 340, 1)).toBe(4)
    expect(deckColumns(6, 300, 1)).toBe(6)
  })

  it('fits more buttons of the same size on wider screens', () => {
    // A phone turned sideways and an iPad held upright.
    expect(deckColumns(4, 820, 1)).toBe(9)
    expect(deckColumns(4, 744, 1)).toBe(8)
  })

  it('lets the button size trade size for count', () => {
    expect(deckColumns(4, REFERENCE_WIDTH, 0.8)).toBe(5)
    expect(deckColumns(4, REFERENCE_WIDTH, 1.4)).toBe(3)
    expect(deckColumns(4, 820, 1.6)).toBe(6)
  })

  it('stays within limits', () => {
    expect(deckColumns(8, 2000, 0.5)).toBe(MAX_COLUMNS)
    expect(deckColumns(1, 200, 1.6)).toBe(1)
  })

  it('keeps buttons big enough to tap at the smallest size', () => {
    expect(tileWidth(4, REFERENCE_WIDTH)).toBe(84)
    // A 320 px phone leaves 296 px after the page's side padding.
    expect(deckColumns(8, 296, 1)).toBe(6)
    expect(deckColumns(8, REFERENCE_WIDTH, 1)).toBe(8)
    for (const width of [296, 320, REFERENCE_WIDTH, 406, 456, 820, 1024]) {
      for (const columns of [1, 4, 6, 8]) {
        expect(tileWidth(deckColumns(columns, width, DECK_SIZE.min), width)).toBeGreaterThanOrEqual(44)
      }
    }
  })
})
