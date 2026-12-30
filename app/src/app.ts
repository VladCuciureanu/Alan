import { backend, type Message } from './backend.ts'
import type { Given } from './code.ts'
import { type Child, clean, h, patchChildren } from './dom.ts'
import type { Failure, Request, Room, State } from './model.ts'
import { explain, t } from './text/index.ts'

export type Page = { at: 'rooms' | 'settings' } | { at: 'room' | 'desk'; id: string }

interface Dialog {
  title: () => Child
  body: () => Child
  /** Stays open until the program closes it. */
  must?: boolean
}

export const app = {
  state: null as State | null,
  version: '',
  /** Why there is no connection to the service. */
  failure: null as Failure | null,
  page: { at: 'rooms' } as Page,
  dialog: null as Dialog | null,
  /** What came with a link or a file and waits until the user can look at it. */
  given: null as Given | null,
  /** Whether the user has said what friends call them. The service starts with the name of the computer. */
  named: null as boolean | null,
  /** The first start is not over yet. */
  welcoming: null as boolean | null,
}

const NAMED = 'named'
export function setNamed() {
  app.named = true
  localStorage.setItem(NAMED, app.state!.me.id)
}

const appElement = document.getElementById('app')!
const dialogElement = document.getElementById('dialog') as HTMLDialogElement
const toastElement = document.getElementById('toast')!

let draw: () => Child = () => null
interface Handlers {
  /** Says whether it was taken. */
  given: (given: Given) => boolean
  badFile: () => void
  closing: () => void
  press: () => void
  /** The first connection to the service. */
  started: () => void
}
let on: Handlers
let planned = false

/** Draws everything again, once, after the current work. */
export function render() {
  if (planned) return
  planned = true
  queueMicrotask(() => {
    planned = false
    patchChildren(appElement, h('div', {}, draw()))
    if (app.dialog) patchChildren(dialogElement, h('div', {}, dialogContent(app.dialog)))
    offerGiven()
  })
}

export function start(page: () => Child, handlers: Handlers) {
  draw = page
  on = handlers
  render()
  void connect()
}

// The service

let started = false

export async function connect() {
  app.failure = null
  render()
  try {
    const hello = await backend.connect(receive)
    Object.assign(app, { version: hello.version, state: hello.state })
    const { me, rooms } = hello.state
    // Without an id, what the service has stored is damaged. With another one than before, Alan was removed and is new.
    app.named ??= Boolean(!me.id || rooms.length || localStorage.getItem(NAMED) === me.id)
    app.welcoming ??= !app.named
    if (!started) {
      started = true
      on.started()
    }
  } catch (error) {
    app.failure = asFailure(error)
  }
  render()
}

function receive(message: Message) {
  if (message.kind === 'state') {
    tellRemoved(app.state, message.state)
    app.state = message.state
    for (const [key, wish] of wishes) if (wish.answered) wishes.delete(key)
  } else if (message.kind === 'closing') {
    return on.closing()
  } else if (message.kind === 'press') {
    return on.press()
  } else if (message.kind === 'link') {
    app.given = { text: message.text, file: false }
  } else if (message.kind === 'file') {
    app.given = { text: message.text, file: true }
  } else if (message.kind === 'bad_file') {
    return on.badFile()
  } else {
    app.failure ??= { code: 'service_gone', message: '' }
    if (app.state) app.state = switchedOff(app.state)
    wishes.clear()
  }
  render()
}

/** What the service would say after switching off, for when it can no longer say so. */
const switchedOff = (state: State): State => ({
  ...state,
  power: 'off',
  problem: null,
  relay: null,
  rooms: state.rooms.map((room) => ({
    ...room,
    members: room.members.map((one) => ({ ...one, online: false, path: 'none', rtt_ms: null })),
    hosted: room.hosted.filter((game) => game.by === state.me.id),
  })),
})

/** Rooms that the user is leaving at this moment. */
const leaving = new Set<string>()

function tellRemoved(before: State | null, after: State) {
  const gone = before?.rooms.find((room) => !leaving.has(room.id) && !after.rooms.some((other) => other.id === room.id))
  if (gone) toast(t('removedFrom', { room: clean(gone.name) }))
}

export const ask = <T>(request: Request) => backend.request<T>(request)

export function asFailure(error: unknown): Failure {
  if (typeof error === 'object' && error && 'code' in error) return error as Failure
  return { code: 'unknown', message: String(error) }
}

/** Asks for something that needs no form around it; an error appears as a toast. */
export async function act(request: Request, success?: string) {
  try {
    if ('room' in request && (request.do === 'leave' || request.do === 'delete_room')) leaving.add(request.room)
    await ask(request)
    if (success) toast(success)
    return true
  } catch (error) {
    const { code } = asFailure(error)
    // Alan's server knows no device that is in no room
    toast(request.do === 'on' && code === 'not_allowed' ? t('onNeedsInvite') : explain(code), true)
    return false
  } finally {
    render()
  }
}

export async function openName(name: string, https: boolean) {
  await backend.openName(name, https).catch((error) => toast(explain(asFailure(error).code), true))
}

// Switches show at once what the user wants, until the service has said what is so

const wishes = new Map<string, { value: unknown; answered: boolean }>()

export function wished<T>(key: string, actual: T): T {
  const wish = wishes.get(key)
  return wish ? (wish.value as T) : actual
}

export async function wish(key: string, value: unknown, request: Request) {
  const own = { value, answered: false }
  wishes.set(key, own)
  render()
  const worked = await act(request)
  own.answered = true
  const forget = () => {
    if (wishes.get(key) === own) wishes.delete(key)
    render()
  }
  if (worked) setTimeout(forget, 1500)
  else forget()
}

/** The state of a form: whether it works on something, and what went wrong. */
export class Task {
  busy = false
  error: string | null = null
  detail = ''

  /** `says`: a better sentence than the usual one for some codes. */
  async run(work: () => Promise<void>, says: Record<string, string> = {}) {
    if (this.busy) return
    Object.assign(this, { busy: true, error: null, detail: '' })
    render()
    try {
      await work()
    } catch (error) {
      const failure = asFailure(error)
      this.error = says[failure.code] ?? explain(failure.code)
      this.detail = failure.message
    }
    this.busy = false
    render()
  }

  fail(error: string | null) {
    this.error = error
    render()
  }
}

// Where the user is

export const roomOf = (id: string) => app.state?.rooms.find((room) => room.id === id)

/** Where the list of rooms was, for the way back. */
let scrolled = 0

export function go(page: Page) {
  const list = document.getElementById('page')
  if (app.page.at === 'rooms' && page.at !== 'rooms') scrolled = list?.scrollTop ?? 0
  // A field that saves when it is left has to hear about it
  ;(document.activeElement as HTMLElement | null)?.blur()
  app.page = page
  render()
  queueMicrotask(() => {
    document.getElementById('page')?.scrollTo(0, page.at === 'rooms' ? scrolled : 0)
    document.querySelector<HTMLElement>('#page h1')?.focus({ preventScroll: true })
  })
}

/** Something was typed or made in the dialog, which a click beside it must not throw away. */
let worth = false
export const keepDialog = () => (worth = true)

export function openDialog(dialog: Dialog) {
  app.dialog = dialog
  worth = false
  dialogElement.replaceChildren(h('div', {}, dialogContent(dialog)))
  dialogElement.replaceChildren(...dialogElement.firstElementChild!.childNodes)
  if (!dialogElement.open) dialogElement.showModal()
  else (dialogElement.querySelector<HTMLElement>('[autofocus]') ?? dialogElement.querySelector('h1'))?.focus()
}

export function closeDialog() {
  app.dialog = null
  dialogElement.close()
  render()
}

function dialogContent(dialog: Dialog) {
  return [h('h1', { id: 'dialogTitle', tabindex: -1 }, dialog.title()), dialog.body()]
}

dialogElement.addEventListener('input', keepDialog)
dialogElement.addEventListener('cancel', (event) => {
  if (app.dialog?.must) event.preventDefault()
})
dialogElement.addEventListener('close', () => {
  // Another one may be open by now
  if (dialogElement.open) return
  // The browser lets a second Escape through
  if (app.dialog?.must) return dialogElement.showModal()
  app.dialog = null
  render()
})
// A click on the backdrop; a drag that only ends there does not count
let pressedOutside = false
const isOutside = (event: MouseEvent) => {
  const box = dialogElement.getBoundingClientRect()
  return event.clientX < box.left || event.clientX > box.right || event.clientY < box.top || event.clientY > box.bottom
}
dialogElement.addEventListener('pointerdown', (event) => (pressedOutside = isOutside(event)))
dialogElement.addEventListener('pointerup', (event) => {
  if (pressedOutside && isOutside(event) && !app.dialog?.must && !worth) closeDialog()
})

/** Shows what waits as soon as there is a place for it. Only a click there joins. */
function offerGiven() {
  if (!app.given || !app.state || !on.given(app.given)) return
  app.given = null
  render()
}

/** Where the user last clicked, so that an answer can appear there. */
let clicked = { x: 0, y: 0, at: -Infinity }
document.addEventListener('pointerdown', ({ clientX: x, clientY: y, timeStamp: at }) => (clicked = { x, y, at }), true)

let toastTimer: ReturnType<typeof setTimeout> | undefined
export function toast(text: string, error = false, { near = false, undo }: { near?: boolean; undo?: () => unknown } = {}) {
  clearTimeout(toastTimer)
  // On top of an open dialog, too
  toastElement.setAttribute('popover', 'manual')
  if (toastElement.matches(':popover-open')) toastElement.hidePopover()
  toastElement.showPopover()
  const take = () => {
    toastElement.classList.remove('shown')
    void undo!()
  }
  toastElement.replaceChildren(text, ...(undo ? [h('button', { type: 'button', onclick: take }, t('undo'))] : []))
  placeToast(near)
  toastElement.classList.toggle('error', error)
  toastElement.classList.add('shown')
  toastTimer = setTimeout(() => toastElement.classList.remove('shown'), error || undo ? 8000 : near ? 1800 : 4000)
}

/** Above what was clicked, or at the bottom of the window. */
function placeToast(near: boolean) {
  const { style, offsetWidth: width, offsetHeight: height } = toastElement
  toastElement.classList.toggle('near', near)
  if (!near) {
    style.left = `${(innerWidth - width) / 2}px`
    style.top = `${innerHeight - height - 16}px`
    return
  }
  const box = document.activeElement?.getBoundingClientRect()
  const mouse = performance.now() - clicked.at < 1500
  const x = mouse || !box ? clicked.x : box.left + box.width / 2
  const y = mouse || !box ? clicked.y : box.top
  style.left = `${Math.max(6, Math.min(x - width / 2, innerWidth - width - 6))}px`
  style.top = `${y - height - 14 > 6 ? y - height - 14 : y + 22}px`
}

/** The others in a room. */
export const people = (room: Room) => room.members.filter((member) => !member.machine && member.id !== app.state?.me.id)
export const machines = (room: Room) => room.members.filter((member) => member.machine && member.id !== app.state?.me.id)
/** As far as the user's own rooms tell. */
export const isMachine = (id: string) => Boolean(app.state?.rooms.some((room) => room.members.some((member) => member.id === id && member.machine)))
export const nameOf = (room: Room, id: string) => clean(room.members.find((member) => member.id === id)?.name ?? '?')
