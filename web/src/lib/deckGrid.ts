// How many columns a deck page shows on this screen.
//
// A page's column count is chosen on (and for) a phone held upright. Wider
// screens fit proportionally more columns, so buttons keep about the same
// size on a phone turned sideways or a tablet instead of growing to fill the
// width. The button size setting scales that per device.

/** Width of a deck page on a phone held upright, inside its padding. */
export const REFERENCE_WIDTH = 366
export const MAX_COLUMNS = 12
const MIN_TILE = 44
const MIN_GAP = 2
const TILE_GAP = 10

export function deckColumns(pageColumns: number, width: number, buttonSize: number): number {
  const scale = width > REFERENCE_WIDTH ? width / REFERENCE_WIDTH : 1
  const columns = Math.round((pageColumns * scale) / Math.max(buttonSize, 0.1))
  const fit = Math.floor(((width || REFERENCE_WIDTH) + MIN_GAP) / (MIN_TILE + MIN_GAP))
  return Math.max(1, Math.min(MAX_COLUMNS, fit, columns))
}

/** Tighten the spacing before dropping a column on narrow screens. */
export function tileGap(columns: number, width: number): number {
  if (columns <= 1) return TILE_GAP
  const available = (width - MIN_TILE * columns) / (columns - 1)
  return Math.max(MIN_GAP, Math.min(TILE_GAP, Math.floor(available)))
}

export function tileWidth(columns: number, width: number): number {
  return (width - tileGap(columns, width) * (columns - 1)) / columns
}
