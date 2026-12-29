import { type Child, h, icon } from './dom.ts'
import { about, icons } from './parts.ts'
import { t } from './text/index.ts'

export interface Item {
  label: string
  run: () => unknown
  danger?: boolean
  strong?: boolean
}
/** `null` and the like leave a place out; `'line'` separates groups. */
export type Items = (Item | 'line' | null | undefined | false)[]

const menu = document.getElementById('menu')!
let opener: Element | null = null
/** The button of the open menu, if the mouse went down on it: that press closes the menu, and must not open it again. */
let closing: Element | null = null

export const menuIsOpen = () => menu.matches(':popover-open')

/** The button of a closed menu no longer looks pressed. */
const release = () => document.querySelectorAll('[aria-haspopup=menu][aria-expanded]').forEach((one) => one.removeAttribute('aria-expanded'))

/** At the mouse, or below the button that opened it. */
export function openMenu(event: MouseEvent, title: string, items: Items) {
  event.preventDefault()
  event.stopPropagation()
  const from = event.currentTarget as HTMLElement
  const button = from instanceof HTMLButtonElement ? from : (from.querySelector<HTMLElement>('button[aria-haspopup]') ?? from)
  if (event.type === 'click' && event.detail > 0 && closing === button) return
  if (menuIsOpen()) menu.hidePopover()
  const real = items.filter((item) => item && typeof item === 'object')
  if (real.length === 0) return
  menu.setAttribute('aria-label', title)
  menu.replaceChildren(...items.flatMap((item, at) => (item ? [choice(item, items.slice(0, at).some(Boolean))] : [])).filter((node) => node !== null))
  menu.showPopover()
  release()
  opener = button
  if (button instanceof HTMLButtonElement) button.setAttribute('aria-expanded', 'true')

  const box = button.getBoundingClientRect()
  // The keyboard's menu key gives no useful place
  const atMouse = event.type === 'contextmenu' && (event.clientX > 0 || event.clientY > 0) && event.button === 2
  const right = button.dataset.menu === 'right'
  const x = atMouse ? event.clientX : right ? box.right - menu.offsetWidth : box.left
  const y = atMouse ? event.clientY : box.bottom
  const top = y + menu.offsetHeight > innerHeight - 4 ? (atMouse ? y : box.top) - menu.offsetHeight : y
  menu.style.left = `${Math.max(4, Math.min(x, innerWidth - menu.offsetWidth - 4))}px`
  menu.style.top = `${Math.max(4, top)}px`
  // The mouse points for itself; only the keyboard starts at the first one
  if (event.detail > 0 || atMouse) menu.focus()
  else menu.querySelector('button')?.focus()
}

function choice(item: Item | 'line', notFirst: boolean) {
  if (item === 'line') return notFirst ? h('hr') : null
  const act = () => {
    menu.hidePopover()
    item.run()
  }
  const look = [item.danger && 'danger', item.strong && 'strong'].filter(Boolean).join(' ')
  return h('button', { type: 'button', tabindex: -1, class: look, role: 'menuitem', onclick: act }, item.label)
}

document.addEventListener('pointerdown', (event) => (closing = menuIsOpen() && opener?.contains(event.target as Node) ? opener : null), true)
menu.addEventListener('toggle', (event) => {
  if ((event as ToggleEvent).newState === 'closed' && !menuIsOpen()) release()
})
// One thing is marked at a time, by the mouse or by the keyboard
menu.addEventListener('pointermove', (event) => (event.target as Element).closest<HTMLElement>('#menu button')?.focus())
menu.addEventListener('pointerleave', () => menuIsOpen() && menu.focus())

/** The menus in the bar belong together: with one open, the mouse or an arrow key goes on to the next. */
const bar = () => [...document.querySelectorAll<HTMLButtonElement>('.menuBar button')]
document.addEventListener('pointerover', (event) => {
  const to = (event.target as Element).closest<HTMLButtonElement>('.menuBar button')
  if (to && to !== opener && menuIsOpen() && opener?.closest('.menuBar')) to.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, detail: 1 }))
})

// The browser's own menu (reload, print) helps nobody here, except where text is typed. The same goes for its keys.
document.addEventListener('contextmenu', (event) => {
  if (!(event.target as Element).closest('textarea, input:not([type=checkbox], [type=radio])')) event.preventDefault()
})
document.addEventListener('keydown', (event) => {
  const letter = event.ctrlKey && !event.altKey && 'rpfgjuos'.includes(event.key.toLowerCase())
  if (letter || ['F3', 'F5', 'F7'].includes(event.key)) event.preventDefault()
})
menu.addEventListener('keydown', (event) => {
  const all = [...menu.querySelectorAll('button')]
  const at = all.indexOf(document.activeElement as HTMLButtonElement)
  const across = { ArrowRight: 1, ArrowLeft: -1 }[event.key]
  if (across && opener?.closest('.menuBar')) {
    event.preventDefault()
    const buttons = bar()
    return buttons[(buttons.indexOf(opener as HTMLButtonElement) + across + buttons.length) % buttons.length]!.click()
  }
  const to = { ArrowDown: at + 1, ArrowUp: (at < 0 ? 0 : at) - 1 + all.length, Home: 0, End: all.length - 1 }[event.key]
  if (event.key === 'Tab') menu.hidePopover()
  if (to === undefined) return
  event.preventDefault()
  all[to % all.length]?.focus()
})
window.addEventListener('blur', () => menuIsOpen() && menu.hidePopover())

/** A button that opens a menu. */
export function menuButton(label: Child, title: string, items: () => Items, props: Record<string, string> = {}) {
  const name = props['aria-label'] ?? title
  const open = menuIsOpen() && opener?.isConnected && (opener.getAttribute('aria-label') ?? opener.textContent) === name
  return h('button', { type: 'button', 'aria-haspopup': 'menu', 'aria-expanded': open && 'true', ...props, onclick: (event: MouseEvent) => openMenu(event, title, items()) }, label)
}

/** The three dots at the end of a row. */
export const moreButton = (name: string, items: () => Items) => menuButton(icon(icons.more), name, items, { class: 'more', 'data-menu': 'right', 'aria-label': t('menuOf', { name }) })

/** A line in a list: what it is, facts about it, and a menu with what can be done. */
export function entry(key: string, who: string, sign: Child, title: Child, facts: Child, items: () => Items) {
  const some = items().some((item) => item && item !== 'line')
  return h(
    'li',
    { 'data-key': key, class: 'entry', oncontextmenu: (event: MouseEvent) => openMenu(event, who, items()) },
    sign,
    about(title, facts),
    some && moreButton(who, items),
  )
}
