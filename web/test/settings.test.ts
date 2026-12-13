import { describe, expect, it } from 'vitest'
import { defaultSettings, migrate } from '../src/lib/settings'

describe('migrating stored settings', () => {
  it('keeps the shortcut row opt-in and accepts only supported, valid actions in order', () => {
    expect(migrate({}).showQuickActions).toBe(false)
    const copy = { label: '', action: { kind: 'system', name: 'copy' } }
    const custom = { label: 'Start', action: { kind: 'shortcut', name: 'Work' } }
    const result = migrate({ quickActions: [
      copy, { label: '', action: { kind: 'system', name: '__proto__' } },
      { label: '', action: { kind: 'keys', code: -1, mods: 1 } },
      { label: '', action: { kind: 'sequence', steps: [copy.action] } }, custom,
    ] })
    expect(result.quickActions).toEqual([copy, custom])
    expect(migrate({ quickActions: Array(10).fill(copy) }).quickActions).toHaveLength(5)
    expect(migrate({ quickActions: [null, { label: 5, action: copy.action }] }).quickActions).toEqual(defaultSettings().quickActions)
  })

  it('keeps other settings when a gesture map is null', () => {
    const out = migrate({ pointerSpeed: 2, theme: 'light', threeFinger: null, fourFinger: null })
    expect(out.pointerSpeed).toBe(2)
    expect(out.theme).toBe('light')
    expect(out.threeFinger).toEqual(defaultSettings().threeFinger)
    expect(out.fourFinger).toEqual(defaultSettings().fourFinger)
  })

  it('keeps known gesture slots and drops malformed ones', () => {
    const out = migrate({ threeFinger: { up: null, down: 'nope', tap: { kind: 'mouse', button: 'left' }, extra: null } })
    expect(out.threeFinger.up).toBeNull()
    expect(out.threeFinger.down).toEqual(defaultSettings().threeFinger.down)
    expect(out.threeFinger.tap).toEqual({ kind: 'mouse', button: 'left' })
    expect(out.threeFinger).not.toHaveProperty('extra')
  })

  it('carries the old scroll strip setting over to style and side', () => {
    expect(migrate({ scrollRail: 'off' })).toMatchObject({ scrollStrip: 'off', scrollStripSide: 'right' })
    expect(migrate({ scrollRail: 'left' })).toMatchObject({ scrollStrip: 'short', scrollStripSide: 'left' })
    expect(migrate({ scrollRail: 'off', scrollStrip: 'long', scrollStripSide: 'right' })).toMatchObject({ scrollStrip: 'long', scrollStripSide: 'right' })
    expect(migrate({})).toMatchObject({ scrollStrip: 'short', scrollStripSide: 'right' })
    expect(migrate({ scrollRail: 'left' })).not.toHaveProperty('scrollRail')
  })

  it('drops values of the wrong type or outside the choices', () => {
    const out = migrate({ theme: 'sepia', haptics: 'yes', scrollSpeed: 99, scrollStripWidth: 'huge', showAdvanced: true, pointerSpeed: 1.8 })
    expect(out.theme).toBe('system')
    expect(out.scrollStripWidth).toBe('normal')
    expect(out.haptics).toBe(true)
    expect(out.scrollSpeed).toBe(4)
    expect(out.pointerSpeed).toBe(1.8)
    expect(out).not.toHaveProperty('showAdvanced')
  })
})
