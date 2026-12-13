import { mount, type VueWrapper } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { KeepAlive, h, nextTick, ref } from 'vue'
import type { AppEntry } from '../src/lib/protocol'
import { FakeSocket, lastSocket, welcome } from './fakeSocket'

let connection: typeof import('../src/lib/connection')
let wrapper: VueWrapper | undefined

const closedApp: AppEntry = { id: 'com.example.notes', name: 'Notes', running: false, active: false, hidden: false }

beforeEach(async () => {
  vi.useFakeTimers()
  vi.stubGlobal('WebSocket', FakeSocket)
  vi.stubGlobal('fetch', () => Promise.reject(new Error('offline')))
  FakeSocket.all = []
  localStorage.clear()
  localStorage.setItem('cmdpalm.token', 'saved')
  vi.resetModules()
  connection = await import('../src/lib/connection')
  connection.connect()
  lastSocket().open()
  lastSocket().receive(welcome)
})

afterEach(() => {
  wrapper?.unmount()
  wrapper = undefined
  connection.disconnect(false)
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

async function mountApps() {
  const { default: AppsView } = await import('../src/views/AppsView.vue')
  wrapper = mount(AppsView, { attachTo: document.body })
  lastSocket().receive({ t: 'apps', apps: [closedApp] })
  await nextTick()
  return wrapper
}

describe('catalog subscriptions', () => {
  const requests = () => lastSocket().sent.filter(message => message.t === 'apps')

  it('folds app changes and quit follow-ups into one refresh when a cached tab returns', async () => {
    const { default: AppsView } = await import('../src/views/AppsView.vue')
    const { markQuitting } = await import('../src/lib/apps')
    const shown = ref(true)
    wrapper = mount({ setup: () => () => h(KeepAlive, null, { default: () => shown.value ? h(AppsView) : h('div') }) })
    await nextTick()
    expect(requests()).toHaveLength(1)
    lastSocket().receive({ t: 'apps', apps: [closedApp] })
    markQuitting(closedApp.id)
    shown.value = false
    await nextTick()
    for (let i = 0; i < 10; i++) {
      lastSocket().receive({ t: 'appsChanged' })
      await vi.advanceTimersByTimeAsync(150)
    }
    expect(requests()).toHaveLength(1)
    shown.value = true
    await nextTick()
    expect(requests()).toHaveLength(2)
    shown.value = false
    await nextTick()
    shown.value = true
    await nextTick()
    expect(requests()).toHaveLength(2)
  })

  it('keeps app pickers current but does not refresh behind fullscreen or while paused', async () => {
    const { default: AppPicker } = await import('../src/components/AppPicker.vue')
    const { viewerFullscreen } = await import('../src/lib/display')
    wrapper = mount(AppPicker)
    await nextTick()
    expect(requests()).toHaveLength(1)
    viewerFullscreen.value = true
    lastSocket().receive({ t: 'appsChanged' })
    await nextTick()
    expect(requests()).toHaveLength(1)
    lastSocket().receive({ t: 'paused', paused: true })
    viewerFullscreen.value = false
    await nextTick()
    expect(requests()).toHaveLength(1)
    lastSocket().receive({ t: 'paused', paused: false })
    await nextTick()
    expect(requests()).toHaveLength(2)
    lastSocket().receive({ t: 'appsChanged' })
    await nextTick()
    expect(requests()).toHaveLength(3)
    wrapper.unmount()
    wrapper = undefined
    lastSocket().receive({ t: 'appsChanged' })
    await nextTick()
    expect(requests()).toHaveLength(3)
  })

  it('does not refetch a hidden catalog on reconnect, even if the first request never arrived', async () => {
    const { default: AppsView } = await import('../src/views/AppsView.vue')
    const shown = ref(true)
    wrapper = mount({ setup: () => () => h(KeepAlive, null, { default: () => shown.value ? h(AppsView) : h('div') }) })
    await nextTick()
    expect(requests()).toHaveLength(1)
    lastSocket().drop()
    shown.value = false
    await vi.advanceTimersByTimeAsync(1000)
    lastSocket().open()
    lastSocket().receive(welcome)
    await nextTick()
    expect(requests()).toHaveLength(0)
    shown.value = true
    await nextTick()
    expect(requests()).toHaveLength(1)
  })
})

describe('AppsView empty-state recovery', () => {
  it('shows a closed catalog app after switching from Open to All apps', async () => {
    const view = await mountApps()
    expect(view.text()).toContain('No apps are open.')
    expect(view.find('button[aria-label="Notes"]').exists()).toBe(false)

    await view
      .findAll('button')
      .find((button) => button.text() === 'Show all apps')!
      .trigger('click')
    expect(view.find('button[aria-label="Notes"]').exists()).toBe(true)
  })

  it('clears an unmatched search and retains the selected filter', async () => {
    const view = await mountApps()
    await view.get('button[role="radio"]:nth-child(2)').trigger('click')
    await view.get('input[aria-label="Search apps on the Mac"]').setValue('missing app')
    expect(view.text()).toContain('Clear search')
    await view
      .findAll('button')
      .find((button) => button.text() === 'Clear search')!
      .trigger('click')
    expect(view.find('button[aria-label="Notes"]').exists()).toBe(true)
    expect(view.get('[role="radiogroup"]').text()).toContain('All apps')
    expect(view.get('button[role="radio"]:nth-child(2)').attributes('aria-checked')).toBe('true')
  })
})

describe('AppsView long press', () => {
  const toggles = () => lastSocket().sent.filter((m) => m.t === 'appAction' && m.op === 'toggle')

  async function longPress() {
    const view = await mountApps()
    await view.get('button[role="radio"]:nth-child(2)').trigger('click')
    const button = view.get('button[aria-label="Notes"]')
    await button.trigger('pointerdown')
    vi.advanceTimersByTime(600)
    await nextTick()
    expect(document.querySelector('[role="dialog"]')).not.toBeNull()
    await button.trigger('pointerup')
    return button
  }

  it('activates with the keyboard after the sheet from a long press is closed', async () => {
    const button = await longPress()
    ;(document.querySelector('[aria-label="Close"]') as HTMLElement).click()
    await nextTick()
    await button.trigger('click', { detail: 0 })
    expect(toggles()).toHaveLength(1)
  })

  it('still swallows the pointer click that follows a long press', async () => {
    const button = await longPress()
    await button.trigger('click', { detail: 1 })
    expect(toggles()).toHaveLength(0)
  })
})

async function openWindowPicker(permission = true) {
  const view = await mountApps()
  const socket = lastSocket()
  socket.receive({ t: 'features', features: { ...welcome.features, windowMoves: true, permission } })
  socket.receive({ t: 'apps', apps: [{ ...closedApp, running: true }] })
  await nextTick()
  await view.get('button[aria-label="Notes, open"]').trigger('contextmenu')
  const dialog = () => document.querySelector('[role="dialog"]')!
  const choose = (label: string) => Array.from(dialog().querySelectorAll('button')).find((button) => button.textContent?.trim() === label)!
  choose('Move window to display').click()
  await nextTick()
  const requests = () => socket.sent.filter(message => message.t === 'windowDisplays')
  return { socket, dialog, choose, requests }
}

it('lists only other displays and reports when a window has already moved there', async () => {
  const { socket, dialog, choose, requests } = await openWindowPicker()
  const request = requests()[0]!
  expect(request.appId).toBe(closedApp.id)
  socket.receive({ t: 'windowDisplays', id: request.id, currentDisplayId: 'built-in', displays: [
    { id: 'built-in', name: 'Built-in', main: true },
    { id: 'tv', name: 'TV', main: false },
  ] })
  await nextTick()
  expect(choose('Built-in · Main')).toBeUndefined()
  choose('TV').click()
  const first = socket.sent.find((message) => message.t === 'moveWindow')!
  expect(first).toMatchObject({ appId: closedApp.id, displayId: 'tv' })
  socket.receive({ t: 'actionResult', id: first.id, ok: false, message: 'The window is already on that display.' })
  await nextTick()
  await nextTick()
  expect(dialog().textContent).toContain('The window is already on that display.')
  choose('TV').click()
  const second = socket.sent.filter((message) => message.t === 'moveWindow').at(-1)!
  expect(second.id).not.toBe(first.id)
  socket.receive({ t: 'actionResult', id: second.id, ok: true })
  await nextTick()
  await nextTick()
  expect(document.querySelector('[role="dialog"]')).toBeNull()
})

it('explains blocked moves and refreshes destinations when control returns', async () => {
  const { socket, dialog, choose, requests } = await openWindowPicker(false)
  expect(dialog().textContent).toContain('Accessibility')
  expect(requests()).toHaveLength(0)
  socket.receive({ t: 'features', features: { ...welcome.features, windowMoves: true } })
  await nextTick()
  expect(requests()).toHaveLength(1)
  socket.receive({ t: 'paused', paused: true })
  await nextTick()
  expect(dialog().textContent).toContain('Resume control')
  socket.receive({ t: 'paused', paused: false })
  await nextTick()
  expect(requests()).toHaveLength(2)

  const displays = [{ id: 'tv', name: 'TV' }, { id: 'desk', name: 'Desk' }]
  socket.receive({ t: 'windowDisplays', id: requests()[1]!.id, currentDisplayId: 'tv', displays })
  socket.receive({ t: 'windowDisplays', id: requests()[0]!.id, currentDisplayId: 'desk', displays })
  await nextTick()
  expect(choose('TV')).toBeUndefined()
  expect(choose('Desk')).toBeDefined()
  socket.receive({ t: 'apps', apps: [closedApp] })
  await nextTick()
  expect(dialog().textContent).toContain('Open the app')
  expect(choose('Desk')).toBeUndefined()
  expect(socket.sent.some(message => message.t === 'moveWindow')).toBe(false)
})

it('retries a missing window display list without reopening the app menu', async () => {
  const { socket, dialog, requests } = await openWindowPicker()
  const refresh = () => dialog().querySelector<HTMLButtonElement>('[aria-label="Refresh displays"]')!
  expect(refresh().disabled).toBe(true)
  await vi.advanceTimersByTimeAsync(5000)
  expect(dialog().textContent).toContain('Tap Refresh')
  refresh().click()
  await nextTick()
  expect(requests()).toHaveLength(2)
  socket.receive({ t: 'windowDisplays', id: requests()[1]!.id, displays: [] })
  await nextTick()
  expect(dialog().textContent).toContain('Connect another display')
  expect(refresh().disabled).toBe(false)
})
