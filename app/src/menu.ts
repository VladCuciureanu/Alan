import { type Child, h, icon } from './dom.ts'
import { icons } from './parts.ts'

export interface Item {
  label: string
  run: () => unknown
  danger?: boolean
  /** Shown with a tick when it is on. */
  on?: boolean
  strong?: boolean
}
/** `null` and the like leave a place out; `'line'` separates groups. */
export type Items = (Item | 'line' | null | undefined | false)[]

const menu = document.getElementById('menu')!
let opener: Element | null = null
/** The button of the open menu, if the mouse went down on it: that press closes the menu, and must not open it again. */
let closing: Element | null = null

export const menuIsOpen = () => menu.matches(':popover-open')

/** At the mouse, or below the button that opened it. */
export function openMenu(event: MouseEvent, title: string, items: Items) {
  event.preventDefault()
  const from = event.currentTarget as HTMLElement
  const button = from instanceof HTMLButtonElement ? from : (from.querySelector<HTMLElement>('button[aria-haspopup]') ?? from)
  if (event.type === 'click' && event.detail > 0 && closing === button) return
  if (menuIsOpen()) menu.hidePopover()
  const real = items.filter((item) => item && typeof item === 'object')
  if (real.length === 0) return
  menu.setAttribute('aria-label', title)
  menu.replaceChildren(...items.flatMap((item, at) => (item ? [entry(item, items.slice(0, at).some(Boolean))] : [])).filter((node) => node !== null))
  menu.showPopover()
  opener = button

  const box = button.getBoundingClientRect()
  // The keyboard's menu key gives no useful place
  const atMouse = event.type === 'contextmenu' && (event.clientX > 0 || event.clientY > 0) && event.button === 2
  const right = button.dataset.menu === 'right'
  const x = atMouse ? event.clientX : right ? box.right - menu.offsetWidth : box.left
  const y = atMouse ? event.clientY : box.bottom
  const top = y + menu.offsetHeight > innerHeight - 4 ? (atMouse ? y : box.top) - menu.offsetHeight : y
  menu.style.left = `${Math.max(4, Math.min(x, innerWidth - menu.offsetWidth - 4))}px`
  menu.style.top = `${Math.max(4, top)}px`
  menu.querySelector('button')?.focus()
}

function entry(item: Item | 'line', notFirst: boolean) {
  if (item === 'line') return notFirst ? h('hr') : null
  const act = () => {
    menu.hidePopover()
    item.run()
  }
  const kind = item.on === undefined ? { role: 'menuitem' } : { role: 'menuitemcheckbox', 'aria-checked': String(item.on) }
  const look = [item.danger && 'danger', item.strong && 'strong'].filter(Boolean).join(' ')
  return h('button', { type: 'button', tabindex: -1, class: look, ...kind, onclick: act }, h('span', { class: 'tick' }, item.on && icon(icons.tick)), item.label)
}

document.addEventListener('pointerdown', (event) => (closing = menuIsOpen() && opener?.contains(event.target as Node) ? opener : null), true)
menu.addEventListener('contextmenu', (event) => event.preventDefault())
menu.addEventListener('keydown', (event) => {
  const all = [...menu.querySelectorAll('button')]
  const at = all.indexOf(document.activeElement as HTMLButtonElement)
  const to = { ArrowDown: at + 1, ArrowUp: at - 1 + all.length, Home: 0, End: all.length - 1 }[event.key]
  if (event.key === 'Tab') menu.hidePopover()
  if (to === undefined) return
  event.preventDefault()
  all[to % all.length]?.focus()
})
window.addEventListener('blur', () => menuIsOpen() && menu.hidePopover())

/** A button that opens a menu. */
export function menuButton(label: Child, title: string, items: () => Items, props: Record<string, string> = {}) {
  return h('button', { type: 'button', 'aria-haspopup': 'menu', ...props, onclick: (event: MouseEvent) => openMenu(event, title, items()) }, label)
}
