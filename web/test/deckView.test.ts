import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { KeepAlive, defineComponent, h, nextTick, ref, type Component } from 'vue'
import { FakeSocket, lastSocket, welcome } from './fakeSocket'

let conn: typeof import('../src/lib/connection')

const deck = {
  version: 1,
  pages: [
    {
      id: 'essentials',
      name: 'Essentials',
      columns: 4,
      tiles: [
        { id: 'mute', label: 'Mute', action: { kind: 'media', key: 'mute' } },
        { id: 'play', label: 'Play / Pause', action: { kind: 'media', key: 'playPause' } },
      ],
    },
    {
      id: 'apps',
      name: 'Apps',
      columns: 4,
      tiles: [
        { id: 'finder', label: 'Finder', action: { kind: 'app', id: 'com.apple.finder', op: 'toggle' } },
        { id: 't-custom', label: 'My Button', action: { kind: 'app', id: 'com.apple.Safari', op: 'toggle' } },
      ],
    },
  ],
}

beforeEach(async () => {
  vi.useFakeTimers()
  vi.stubGlobal('WebSocket', FakeSocket)
  vi.stubGlobal('fetch', () => Promise.reject(new Error('offline')))
  FakeSocket.all = []
  localStorage.clear()
  localStorage.setItem('cmdpalm.token', 'saved')
  vi.resetModules()
  conn = await import('../src/lib/connection')
})

afterEach(() => {
  conn.disconnect(false)
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

async function deckView(selected: string, wrap?: (deckView: Component) => Component) {
  conn.connect()
  const socket = lastSocket()
  socket.open()
  socket.receive({ ...welcome, deck })
  socket.acceptDeckSaves = true
  const { settings } = await import('../src/lib/settings')
  settings.deckPage = selected
  const { default: DeckView } = await import('../src/views/DeckView.vue')
  const view = mount(wrap ? wrap(DeckView) : DeckView, { attachTo: document.body })
  await nextTick()
  return { socket, settings, view }
}

function tile(label: string): HTMLElement {
  const el = Array.from(document.querySelectorAll<HTMLElement>('label[role="button"]')).find((e) => e.getAttribute('aria-label') === label)
  if (!el) throw new Error(`no ${label} button`)
  return el
}

function pointer(el: HTMLElement, type: string) {
  el.dispatchEvent(new PointerEvent(type, { pointerId: 1, pointerType: 'touch', isPrimary: true, bubbles: true }))
}

function dialogButton(text: string): HTMLButtonElement {
  const button = Array.from(document.querySelectorAll<HTMLButtonElement>('[role="dialog"] button')).find((b) => b.textContent?.trim() === text)
  if (!button) throw new Error(`no ${text} button`)
  return button
}

describe('DeckView', () => {
  it('follows linked apps after a press finishes, and holds the page when pinned', async () => {
    const { socket, settings, view } = await deckView('essentials')
    socket.receive({ t: 'features', features: { ...welcome.features, activeApp: true } })
    socket.receive({ t: 'deck', revision: 1, deck: { ...deck, pages: [
      { ...deck.pages[0], appId: 'com.apple.finder' },
      { ...deck.pages[1], appId: 'com.apple.Safari' },
    ] } })
    expect(socket.sent.some((message) => message.t === 'followActiveApp')).toBe(false)
    settings.deckFollowApp = true
    await nextTick()
    expect(socket.sent).toContainEqual({ t: 'followActiveApp', enabled: true })
    expect(socket.sent.some((message) => message.t === 'apps')).toBe(false)

    pointer(tile('Mute'), 'pointerdown')
    socket.receive({ t: 'activeApp', appId: 'com.apple.Safari' })
    await nextTick()
    expect(settings.deckPage).toBe('essentials')
    pointer(tile('Mute'), 'pointerup')
    await nextTick()
    expect(settings.deckPage).toBe('apps')
    expect(socket.sent).toContainEqual(expect.objectContaining({ t: 'action', action: { kind: 'media', key: 'mute' } }))

    const pin = view.get('button[aria-label="Pin Deck page"]')
    await pin.trigger('click')
    expect(pin.attributes('aria-pressed')).toBe('true')
    expect(socket.sent).toContainEqual({ t: 'followActiveApp', enabled: false })
    socket.receive({ t: 'activeApp', appId: 'com.apple.finder' })
    await nextTick()
    expect(settings.deckPage).toBe('apps')
    await pin.trigger('click')
    socket.receive({ t: 'activeApp', appId: 'com.apple.finder' })
    await nextTick()
    expect(settings.deckPage).toBe('essentials')
    view.unmount()
  })

  it('subscribes to the front app only while Deck is visible and control is available', async () => {
    const { socket, settings, view } = await deckView('essentials')
    const subscriptions = () => socket.sent.filter(m => m.t === 'followActiveApp').map(m => m.enabled)
    const visibility = (value: DocumentVisibilityState) => {
      Object.defineProperty(document, 'visibilityState', { configurable: true, value })
      document.dispatchEvent(new Event('visibilitychange'))
    }
    try {
      socket.receive({ t: 'features', features: { ...welcome.features, activeApp: true } })
      socket.receive({ t: 'deck', deck: { ...deck, pages: [deck.pages[0], { ...deck.pages[1], appId: 'com.apple.Safari' }] } })
      settings.deckFollowApp = true
      visibility('hidden')
      expect(subscriptions()).toEqual([true, false])
      socket.receive({ t: 'activeApp', appId: 'com.apple.Safari' })
      await nextTick()
      expect(settings.deckPage).toBe('essentials')
      socket.receive({ t: 'paused', paused: true })
      visibility('visible')
      expect(subscriptions()).toEqual([true, false])
      socket.receive({ t: 'paused', paused: false })
      expect(subscriptions()).toEqual([true, false, true])
      socket.receive({ t: 'activeApp', appId: 'com.apple.Safari' })
      await nextTick()
      expect(settings.deckPage).toBe('apps')
    } finally {
      Reflect.deleteProperty(document, 'visibilityState')
      view.unmount()
    }
  })

  it('resumes following after another device removes the page being edited', async () => {
    const { socket, settings, view } = await deckView('essentials')
    socket.receive({ t: 'features', features: { ...welcome.features, activeApp: true } })
    settings.deckFollowApp = true
    await view.findAll('button').find(button => button.text() === 'Edit')!.trigger('click')
    await view.get('[data-group-id="essentials"]').trigger('click')
    expect(document.querySelector('[role="dialog"]')).not.toBeNull()
    socket.receive({ t: 'deck', deck: { ...deck, pages: [
      deck.pages[1],
      { id: 'browser', name: 'Browser', columns: 3, appId: 'com.apple.Safari', tiles: [] },
    ] } })
    await flushPromises()
    expect(document.querySelector('[role="dialog"]')).toBeNull()
    socket.receive({ t: 'activeApp', appId: 'com.apple.Safari' })
    await nextTick()
    expect(settings.deckPage).toBe('apps')
    await view.findAll('button').find(button => button.text() === 'Done')!.trigger('click')
    expect(settings.deckPage).toBe('browser')
    view.unmount()
  })

  it.each([
    ['com.apple.iWork.Keynote', 'com.apple.Keynote'],
    ['com.apple.Keynote', 'com.apple.iWork.Keynote'],
  ])('follows a page linked to %s when %s is active', async (linked, active) => {
    const { socket, settings, view } = await deckView('essentials')
    socket.receive({ t: 'features', features: { ...welcome.features, activeApp: true } })
    socket.receive({ t: 'deck', revision: 1, deck: { ...deck, pages: [
      deck.pages[0],
      { ...deck.pages[1], appId: linked },
    ] } })
    settings.deckFollowApp = true
    socket.receive({ t: 'activeApp', appId: active })
    await nextTick()
    expect(settings.deckPage).toBe('apps')

    socket.receive({ t: 'deck', revision: 2, deck: { ...deck, pages: [
      { ...deck.pages[0], appId: active },
      { ...deck.pages[1], appId: linked },
    ] } })
    await nextTick()
    expect(settings.deckPage).toBe('essentials')
    view.unmount()
  })

  it('adds a linked starter page without altering the existing deck', async () => {
    const { view, settings } = await deckView('essentials')
    await view.findAll('button').find((button) => button.text() === 'Edit')!.trigger('click')
    await view.get('button[aria-label="Add starter page"]').trigger('click')
    const dialog = document.querySelector('[role="dialog"][aria-label="Starter pages"]')!
    Array.from(dialog.querySelectorAll('button')).find((button) => button.textContent?.trim().startsWith('Keynote'))!.click()
    await flushPromises()
    expect(conn.state.deck?.pages.slice(0, 2)).toEqual(deck.pages)
    const starter = conn.state.deck?.pages[2]
    expect(starter).toMatchObject({ appId: 'com.apple.Keynote', name: 'Keynote' })
    expect(starter?.tiles.map((tile) => tile.label)).toEqual(['Previous slide', 'Next slide', 'Black screen'])
    expect(settings.deckPage).toBe(starter?.id)
    view.unmount()
  })

  it('saves an app link on an existing page through the page editor', async () => {
    const { socket, view } = await deckView('essentials')
    socket.receive({ t: 'features', features: { ...welcome.features, activeApp: true } })
    await view.findAll('button').find((button) => button.text() === 'Edit')!.trigger('click')
    await view.get('[data-group-id="essentials"]').trigger('click')
    dialogButton('Choose app').click()
    await nextTick()
    socket.receive({ t: 'apps', apps: [{ id: 'com.apple.Notes', name: 'Notes', running: false, active: false, hidden: false }] })
    await nextTick()
    dialogButton('Notes').click()
    await nextTick()
    dialogButton('Done').click()
    await flushPromises()
    expect(conn.state.deck?.pages[0]).toMatchObject({ id: 'essentials', appId: 'com.apple.Notes' })
    expect(conn.state.deck?.pages[1]).toEqual(deck.pages[1])
    view.unmount()
  })

  it('runs the pressed tile by id when another device reorders before the finger lifts', async () => {
    const { socket, view } = await deckView('essentials')
    pointer(tile('Mute'), 'pointerdown')
    socket.receive({ t: 'deck', revision: 1, deck: { ...deck, pages: [{ ...deck.pages[0], tiles: [...deck.pages[0]!.tiles].reverse() }, deck.pages[1]] } })
    await nextTick()
    pointer(tile('Mute'), 'pointerup')
    expect(socket.sent.filter((m) => m.t === 'action')).toMatchObject([{ action: { key: 'mute' } }])
    view.unmount()
  })

  it('never runs a neighbouring tile if the pressed tile was removed remotely', async () => {
    const { socket, view } = await deckView('essentials')
    const target = tile('Mute')
    pointer(target, 'pointerdown')
    socket.receive({ t: 'deck', revision: 1, deck: { ...deck, pages: [{ ...deck.pages[0], tiles: [deck.pages[0]!.tiles[1]] }, deck.pages[1]] } })
    // The captured element can receive the lift before Vue removes it.
    pointer(target, 'pointerup')
    expect(socket.sent.filter((m) => m.t === 'action')).toEqual([])
    view.unmount()
  })

  it('keeps a rejected draft and lets the person retry the same edit', async () => {
    const { socket, view } = await deckView('essentials')
    socket.acceptDeckSaves = false
    pointer(tile('Mute'), 'pointerdown')
    vi.advanceTimersByTime(600)
    pointer(tile('Mute'), 'pointerup')
    await nextTick()
    const field = document.querySelector<HTMLInputElement>('[role="dialog"] input')!
    field.value = 'My saved label'
    field.dispatchEvent(new Event('input'))
    await nextTick()
    dialogButton('Save').click()
    await nextTick()
    expect(dialogButton('Saving…').disabled).toBe(true)
    const id = socket.sent.filter((m) => m.t === 'deckSave').at(-1)!.id
    socket.receive({ t: 'deckSaved', id, ok: false, revision: 0, message: 'The Mac could not save the deck.' })
    await nextTick()
    expect(document.querySelector<HTMLInputElement>('[role="dialog"] input')!.value).toBe('My saved label')
    socket.acceptDeckSaves = true
    dialogButton('Save').click()
    await flushPromises()
    expect(document.querySelector('[role="dialog"]')).toBeNull()
    expect(conn.state.deck?.pages[0]?.tiles[0]?.label).toBe('My saved label')
    expect(view.find('button[aria-label="Undo last Deck edit"]').attributes('disabled')).toBeUndefined()
    const activation = new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })
    view.find('button[aria-label="Undo last Deck edit"]').element.dispatchEvent(activation)
    await flushPromises()
    expect(activation.defaultPrevented).toBe(true)
    expect(conn.state.deck?.pages[0]?.tiles[0]?.label).toBe('Mute')
    view.unmount()
  })

  it('cancels a local drag when a newer deck arrives', async () => {
    const { socket, view } = await deckView('essentials')
    await view.findAll('button').find((b) => b.text() === 'Edit')!.trigger('click')
    const mute = tile('Mute')
    const play = tile('Play / Pause')
    Object.defineProperty(document, 'elementsFromPoint', { configurable: true, value: () => [play] })
    mute.dispatchEvent(new PointerEvent('pointerdown', { pointerId: 1, pointerType: 'touch', bubbles: true }))
    mute.dispatchEvent(new PointerEvent('pointermove', { pointerId: 1, pointerType: 'touch', clientX: 40, bubbles: true }))
    await nextTick()
    const remote = { ...deck, pages: [{ ...deck.pages[0], name: 'Remote page', tiles: deck.pages[0]!.tiles.slice(0, 1) }, deck.pages[1]] }
    socket.receive({ t: 'deck', deck: remote, revision: 1 })
    await nextTick()
    pointer(tile('Mute'), 'pointerup')
    Reflect.deleteProperty(document, 'elementsFromPoint')
    expect(socket.sent.filter((m) => m.t === 'deckSave')).toEqual([])
    expect(conn.state.deck?.pages[0]?.name).toBe('Remote page')
    view.unmount()
  })

  // The selected page and the page on screen can differ, for example after
  // the scroll position was lost while another tab was open.
  it('runs the button that was tapped, not the one at its spot on the selected page', async () => {
    const { socket, view } = await deckView('essentials')
    const target = tile('My Button')
    pointer(target, 'pointerdown')
    pointer(target, 'pointerup')
    await nextTick()
    expect(socket.sent.filter((m) => m.t === 'action')).toMatchObject([{ action: { kind: 'app', id: 'com.apple.Safari' } }])
    view.unmount()
  })

  it('runs a button from the keyboard, and edits it in edit mode', async () => {
    const { socket, view } = await deckView('essentials')
    const target = tile('My Button')
    expect(target.tabIndex).toBe(0)
    target.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
    await nextTick()
    expect(socket.sent.filter((m) => m.t === 'action')).toMatchObject([{ action: { kind: 'app', id: 'com.apple.Safari' } }])

    await view.findAll('button').find((b) => b.text() === 'Edit')!.trigger('click')
    tile('Mute').dispatchEvent(new KeyboardEvent('keydown', { key: ' ', bubbles: true }))
    await nextTick()
    expect(document.querySelector('[role="dialog"]')?.getAttribute('aria-label')).toBe('Edit button')
    view.unmount()
  })

  it('edits and saves the button that was held, on its own page', async () => {
    const { socket, settings, view } = await deckView('essentials')
    const target = tile('My Button')
    pointer(target, 'pointerdown')
    vi.advanceTimersByTime(600)
    pointer(target, 'pointerup')
    await nextTick()
    expect(settings.deckPage).toBe('apps')
    const field = document.querySelector<HTMLInputElement>('[role="dialog"] input')!
    expect(document.querySelector('[role="dialog"]')?.getAttribute('aria-label')).toBe('Edit button')
    expect(field.value).toBe('My Button')

    field.value = 'Safari'
    field.dispatchEvent(new Event('input'))
    await nextTick()
    dialogButton('Save').click()
    await nextTick()
    const saved = socket.sent.filter((m) => m.t === 'deckSave').at(-1) as { deck: typeof deck } | undefined
    expect(saved?.deck.pages.map((p) => p.tiles.map((t) => t.label))).toEqual([
      ['Mute', 'Play / Pause'],
      ['Finder', 'Safari'],
    ])
    view.unmount()
  })

  it('stays on the selected page when a new page could not be saved', async () => {
    const { socket, settings, view } = await deckView('apps')
    await view.findAll('button').find((b) => b.text() === 'Edit')!.trigger('click')
    socket.readyState = FakeSocket.CLOSED
    await view.find('button[aria-label="Add page"]').trigger('click')
    expect(settings.deckPage).toBe('apps')
    expect(view.findAll('[role="tab"]').map((t) => t.text())).toEqual(['Essentials', 'Apps'])
    expect(document.querySelector('[role="dialog"]')).toBeNull()
    view.unmount()
  })

  it('scrolls back to the selected page when the deck comes back into view', async () => {
    const shown = ref(true)
    const Other = defineComponent({ render: () => h('div') })
    const { view } = await deckView('apps', (DeckView) =>
      defineComponent({ render: () => h(KeepAlive, null, { default: () => h(shown.value ? DeckView : Other) }) }),
    )
    const strip = document.querySelector<HTMLElement>('[role="tabpanel"]')!.parentElement!
    Object.defineProperty(strip, 'clientWidth', { value: 320 })
    const scrollTo = vi.spyOn(strip, 'scrollTo')
    shown.value = false
    await nextTick()
    shown.value = true
    await nextTick()
    expect(scrollTo).toHaveBeenLastCalledWith({ left: 320, behavior: 'instant' })
    view.unmount()
  })
  it('scrolls to the selected page when another device reorders the pages', async () => {
    const { socket, view } = await deckView('essentials')
    const strip = document.querySelector<HTMLElement>('[role="tabpanel"]')!.parentElement!
    Object.defineProperty(strip, 'clientWidth', { value: 320 })
    const scrollTo = vi.spyOn(strip, 'scrollTo')
    socket.receive({ t: 'deck', deck: { ...deck, pages: [...deck.pages].reverse() } })
    await nextTick()
    await nextTick()
    expect(scrollTo).toHaveBeenLastCalledWith({ left: 320, behavior: 'instant' })
    view.unmount()
  })

  it('saves page-tab order to the Mac while keeping the selected page', async () => {
    const { socket, settings, view } = await deckView('apps')
    await view.findAll('button').find((b) => b.text() === 'Edit')!.trigger('click')
    await view.find('[data-group-id="apps"]').trigger('keydown', { key: 'ArrowLeft', altKey: true })
    const saved = socket.sent.filter((m) => m.t === 'deckSave') as { deck: typeof deck }[]
    expect(saved).toHaveLength(1)
    expect(saved[0]!.deck.pages.map((page) => page.id)).toEqual(['apps', 'essentials'])
    expect(settings.deckPage).toBe('apps')
    expect(view.find('[role="tab"][aria-selected="true"]').text()).toBe('Apps')
    view.unmount()
  })

  it('saves the edited button by id after another device reorders its page', async () => {
    const { socket, view } = await deckView('apps')
    const target = tile('My Button')
    pointer(target, 'pointerdown')
    vi.advanceTimersByTime(600)
    pointer(target, 'pointerup')
    await nextTick()
    const apps = deck.pages[1]!
    socket.receive({ t: 'deck', deck: { ...deck, pages: [deck.pages[0], { ...apps, tiles: [...apps.tiles].reverse() }] } })
    await nextTick()
    const field = document.querySelector<HTMLInputElement>('[role="dialog"] input')!
    field.value = 'Safari'
    field.dispatchEvent(new Event('input'))
    await nextTick()
    dialogButton('Save').click()
    await nextTick()
    const saved = socket.sent.filter((m) => m.t === 'deckSave').at(-1) as { deck: typeof deck } | undefined
    expect(saved?.deck.pages[1]?.tiles.map((t) => t.label)).toEqual(['Safari', 'Finder'])
    view.unmount()
  })

  it('keeps the button editor open when the change could not be saved', async () => {
    const { socket, view } = await deckView('apps')
    const target = tile('My Button')
    pointer(target, 'pointerdown')
    vi.advanceTimersByTime(600)
    pointer(target, 'pointerup')
    await nextTick()
    socket.readyState = FakeSocket.CLOSED
    dialogButton('Save').click()
    await nextTick()
    expect(document.querySelector('[role="dialog"]')?.getAttribute('aria-label')).toBe('Edit button')
    view.unmount()
  })

  it('keeps edits made before Duplicate, for the button and its copy', async () => {
    const { socket, view } = await deckView('apps')
    const target = tile('My Button')
    pointer(target, 'pointerdown')
    vi.advanceTimersByTime(600)
    pointer(target, 'pointerup')
    await nextTick()
    const field = document.querySelector<HTMLInputElement>('[role="dialog"] input')!
    field.value = 'Safari'
    field.dispatchEvent(new Event('input'))
    await nextTick()
    dialogButton('Duplicate').click()
    await nextTick()
    const saved = socket.sent.filter((m) => m.t === 'deckSave').at(-1) as { deck: typeof deck } | undefined
    const tiles = saved?.deck.pages[1]?.tiles ?? []
    expect(tiles.map((t) => t.label)).toEqual(['Finder', 'Safari', 'Safari'])
    expect(new Set(tiles.map((t) => t.id)).size).toBe(3)
    view.unmount()
  })

  it('saves a reorder when Done is tapped before the dragging finger lifts', async () => {
    const { socket, view } = await deckView('essentials')
    await view.findAll('button').find((b) => b.text() === 'Edit')!.trigger('click')
    const mute = tile('Mute')
    const play = tile('Play / Pause')
    Object.defineProperty(document, 'elementsFromPoint', { configurable: true, value: () => [play] })
    const at = (type: string, clientX: number) =>
      mute.dispatchEvent(new PointerEvent(type, { pointerId: 1, pointerType: 'touch', isPrimary: true, clientX, clientY: 0, bubbles: true }))
    at('pointerdown', 0)
    at('pointermove', 40)
    await nextTick()
    await view.findAll('button').find((b) => b.text() === 'Done')!.trigger('click')
    at('pointerup', 40)
    await nextTick()
    Reflect.deleteProperty(document, 'elementsFromPoint')
    const saved = socket.sent.filter((m) => m.t === 'deckSave').at(-1) as { deck: typeof deck } | undefined
    expect(saved?.deck.pages[0]?.tiles.map((t) => t.label)).toEqual(['Play / Pause', 'Mute'])
    view.unmount()
  })

  it('closes the page editor when another device deletes the page', async () => {
    const { socket, view } = await deckView('apps')
    await view.findAll('button').find((b) => b.text() === 'Edit')!.trigger('click')
    await view.findAll('[role="tab"]').find((t) => t.text().includes('Apps'))!.trigger('click')
    expect(document.querySelector('[role="dialog"]')?.getAttribute('aria-label')).toBe('Page')
    socket.receive({ t: 'deck', deck: { ...deck, pages: [deck.pages[0]] } })
    await nextTick()
    expect(document.querySelector('[role="dialog"]')).toBeNull()
    expect(socket.sent.filter((m) => m.t === 'deckSave')).toEqual([])
    view.unmount()
  })

  it('keeps a button draft when its page was deleted on another device and skips unchanged deck saves', async () => {
    const { socket, view } = await deckView('apps')
    const target = tile('My Button')
    pointer(target, 'pointerdown')
    vi.advanceTimersByTime(600)
    pointer(target, 'pointerup')
    await nextTick()

    const field = document.querySelector<HTMLInputElement>('[role="dialog"] input')!
    field.value = 'Important Button'
    field.dispatchEvent(new Event('input'))
    await nextTick()

    // Another device deletes the Apps page while the button editor is open,
    // and the remaining page already happens to contain a button with the same id.
    socket.receive({
      t: 'deck',
      deck: {
        ...deck,
        pages: [
          {
            ...deck.pages[0]!,
            tiles: [
              ...deck.pages[0]!.tiles,
              { id: 't-custom', label: 'Existing', action: { kind: 'media', key: 'next' } },
            ],
          },
        ],
      },
      revision: 2,
    })
    await nextTick()

    // First Save keeps the draft open as a new button and warns that its page was
    // removed; saving again appends a fresh button without overwriting Existing.
    dialogButton('Save').click()
    await flushPromises()
    expect(document.querySelector('[role="dialog"]')?.getAttribute('aria-label')).toBe('New button')
    expect(socket.sent.filter((m) => m.t === 'deckSave')).toEqual([])
    expect(conn.state.notices.at(-1)?.message).toContain('page was deleted')

    dialogButton('Add').click()
    await flushPromises()
    expect(document.querySelector('[role="dialog"]')).toBeNull()
    const saved = socket.sent.filter((m) => m.t === 'deckSave') as { deck: typeof deck }[]
    expect(saved).toHaveLength(1)
    const resultingTiles = saved[0]!.deck.pages[0]!.tiles
    expect(resultingTiles.map((t) => t.label)).toEqual(['Mute', 'Play / Pause', 'Existing', 'Important Button'])
    expect(new Set(resultingTiles.map((t) => t.id)).size).toBe(4)

    // Saving a button without changing anything closes the editor without sending deckSave.
    const mute = tile('Mute')
    pointer(mute, 'pointerdown')
    vi.advanceTimersByTime(600)
    pointer(mute, 'pointerup')
    await nextTick()
    dialogButton('Save').click()
    await flushPromises()
    expect(document.querySelector('[role="dialog"]')).toBeNull()
    expect(socket.sent.filter((m) => m.t === 'deckSave')).toHaveLength(1)
    view.unmount()
  })
})
