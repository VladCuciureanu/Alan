/** The pieces that all pages and dialogs are made of. A page that needs a new kind of piece adds it here; parts.test.ts watches. */
import { type Child, h, icon } from './dom.ts'
import { type Task, toast } from './app.ts'
import { t } from './text/index.ts'

export const icons = {
  power: 'M7.8 7.2a7 7 0 1 0 8.4 0M12 3.5v8',
  back: 'M15 5l-7 7 7 7',
  fold: 'M9 6l6 6-6 6',
  more: 'M5 12h.01M12 12h.01M19 12h.01',
  person: 'M12 11.5a4 4 0 1 0 0-8 4 4 0 0 0 0 8zM4 20.5c0-4 3.5-6 8-6s8 2 8 6z',
  machine: 'M5 3.5h14a2 2 0 0 1 2 2v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4a2 2 0 0 1 2-2zM5 12.500h14a2 2 0 0 1 2 2v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4a2 2 0 0 1 2-2zM7 7.500h.01M7 16.500h.01M11 7.500h6M11 16.500h6',
  join: 'M11 5h8v14h-8M3 12h11M10 8l4 4-4 4',
  out: 'M9 5H5v14h14v-4M13 5h6v6M19 5l-9 9',
  copy: 'M9 9h10v10H9zM5 15V5h10',
  detour: 'M4 17a8 8 0 0 1 15-3M20 7v7h-7',
  check: 'M5 12.500l4.500 4.500L19 7.500',
  warning: 'M12 4L2.8 20h18.400zM12 10v4.500M12 17.200h.01',
  plus: 'M12 5v14M5 12h14',
  minimize: 'M6 17h12',
  close: 'M6.5 6.500l11 11M17.5 6.500l-11 11',
}

/** A network socket, which is a face already: lights for eyes, and the opening for a mouth, cut out of it. */
const FACE = 'M12 5h40a8 8 0 0 1 8 8v38a8 8 0 0 1-8 8H12a8 8 0 0 1-8-8V13a8 8 0 0 1 8-8z'
const EYES = 'M14.5 19a5 5 0 1 0 10 0a5 5 0 1 0-10 0zM39.5 19a5 5 0 1 0 10 0a5 5 0 1 0-10 0z'
const MOUTH = 'M15 32h34a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2h-5v5a2 2 0 0 1-2 2H22a2 2 0 0 1-2-2v-5h-5a2 2 0 0 1-2-2V34a2 2 0 0 1 2-2z'
const TEETH = 'M23 32v6M32 32v6M41 32v6'

export function logo() {
  const part = (name: string, attributes: Record<string, string>, ...parts: Element[]) => {
    const element = document.createElementNS('http://www.w3.org/2000/svg', name)
    for (const [key, value] of Object.entries(attributes)) element.setAttribute(key, value)
    element.append(...parts)
    return element
  }
  const paint = 'url(#logo)'
  return part(
    'svg',
    { class: 'logo', viewBox: '0 0 64 64', 'aria-hidden': 'true' },
    part('linearGradient', { id: 'logo', gradientUnits: 'userSpaceOnUse', x2: '0', y2: '64' }, part('stop', {}), part('stop', { offset: '1' })),
    part('path', { fill: paint, 'fill-rule': 'evenodd', d: FACE + EYES + MOUTH }),
    part('path', { stroke: paint, 'stroke-width': '3.4', 'stroke-linecap': 'round', d: TEETH }),
  )
}

/** Alan himself, as on the desktop: his face on a tile of the window's color. */
export function face() {
  return h('div', { class: 'face', 'aria-hidden': 'true' }, logo())
}

/** Two texts in the same place: the second covers the first, and the place is as high as the higher one. */
export const stacked = (usual: HTMLElement, now: Child) => h('div', { class: 'stacked' }, h('div', { class: now ? 'covered' : '', 'aria-hidden': now ? 'true' : undefined }, usual), now && h('div', {}, now))

let fields = 0

/** A label with its field, a help text and an error that belong to it. */
export function field(label: Child, input: HTMLElement, help?: Child, error?: string | null) {
  const id = input.id || `field${fields++}`
  input.id = id
  const about = [help && `${id}-help`, error && `${id}-error`].filter(Boolean).join(' ')
  if (about) input.setAttribute('aria-describedby', about)
  if (error) input.setAttribute('aria-invalid', 'true')
  return h(
    'div',
    { class: 'field' },
    h('label', { for: id }, label),
    help && h('p', { class: 'help', id: `${id}-help` }, help),
    input,
    error && h('p', { class: 'error', id: `${id}-error`, role: 'alert' }, error),
  )
}

export function toggle(props: { id: string; label: string; on: boolean; change: (on: boolean) => void }) {
  return h('input', {
    type: 'checkbox',
    role: 'switch',
    class: 'toggle',
    id: props.id,
    checked: props.on,
    'aria-label': props.label,
    onchange: (event: Event) => props.change((event.target as HTMLInputElement).checked),
  })
}

export function radios<T extends string>(
  name: string,
  legend: string,
  options: { value: T; label: Child }[],
  current: T,
  choose: (value: T) => void,
) {
  return h(
    'fieldset',
    { class: 'radios' },
    h('legend', {}, legend),
    options.map(({ value, label }) =>
      h(
        'label',
        { 'data-key': value },
        h('input', { type: 'radio', name, value, checked: value === current, onchange: () => choose(value) }),
        h('span', {}, label),
      ),
    ),
  )
}

export function select<T extends string>(
  id: string,
  options: { value: T; label: string }[],
  current: T,
  choose: (value: T) => void,
) {
  return h(
    'select',
    { id, onchange: (event: Event) => choose((event.target as HTMLSelectElement).value as T) },
    options.map(({ value, label }) => h('option', { value, selected: value === current }, label)),
  )
}

export function problems(task: Task) {
  return task.error && h('p', { class: 'error', role: 'alert' }, task.error)
}

export function submit(task: Task, label: string) {
  return h('button', { class: 'primary', 'aria-disabled': task.busy && 'true' }, task.busy ? t('waking') : label)
}

export function form(run: () => void, ...children: Child[]) {
  return h(
    'form',
    {
      novalidate: true,
      onsubmit: (event: Event) => {
        event.preventDefault()
        const form = event.currentTarget as HTMLElement
        run()
        setTimeout(() => form.querySelector<HTMLElement>('[aria-invalid]')?.focus())
      },
    },
    children,
  )
}

export const button = (label: Child, click: () => void, props: Record<string, string | boolean | undefined> = {}) =>
  h('button', { type: 'button', ...props, onclick: click }, label)

/** A part of a page, with a line above it. */
export const part = (title: string | null, ...children: Child[]) => h('section', { class: 'part', 'data-key': title }, title && h('h2', {}, title), children)

/** A part that few people need, closed at first. */
export const foldedPart = (title: string, ...children: Child[]) => h('details', { class: 'part', 'data-key': title }, h('summary', {}, icon(icons.fold), title), children)

/** What a row in a list says: a name, and facts about it below. */
export const about = (title: Child, facts: Child) => h('span', { class: 'what' }, h('strong', {}, title), facts && h('span', { class: 'small' }, facts))

/** Adds something to the list above it. */
export const addButton = (label: string, click: () => void) => button([icon(icons.plus), label], click, { class: 'link add' })

/** The buttons at the end of a dialog or a part. */
export const actions = (...children: Child[]) => h('div', { class: 'actions' }, children)

/** Explains a field or a part. */
export const helpText = (...children: Child[]) => h('p', { class: 'help' }, children)

/** Says that something is empty, or what comes next. */
export const hintText = (...children: Child[]) => h('p', { class: 'hint' }, children)

export const textInput = (id: string, change: (value: string) => void, props: Record<string, string | number | boolean | undefined | ((event: Event) => unknown)> = {}) =>
  h('input', { id, autocomplete: 'off', ...props, oninput: (event: Event) => change((event.target as HTMLInputElement).value) })

/** Says whether it worked. */
async function write(text: string) {
  try {
    await navigator.clipboard.writeText(text)
    return true
  } catch {
    // Some web views have no clipboard for pages
    const area = h('textarea', { readonly: true, class: 'offscreen', value: text })
    const before = document.activeElement as HTMLElement | null
    ;(document.querySelector('dialog[open]') ?? document.body).append(area)
    area.select()
    const worked = document.execCommand('copy')
    area.remove()
    before?.focus()
    return worked
  }
}

export async function copy(text: string, quiet = false) {
  const worked = await write(text)
  if (!quiet) toast(t(worked ? 'copied' : 'copyFailed'), !worked, { near: worked })
  return worked
}

export function pageHead(title: Child, back: () => void) {
  return h(
    'header',
    { class: 'pageHead' },
    h('button', { type: 'button', class: 'back', title: t('back'), 'aria-label': t('back'), onclick: back }, icon(icons.back)),
    h('h1', { tabindex: -1 }, title),
  )
}
