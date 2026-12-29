import { type Child, h, icon } from './dom.ts'
import { type Task, toast } from './app.ts'
import { t } from './text/index.ts'

export const icons = {
  power: 'M7.8 7.2a7 7 0 1 0 8.4 0M12 3.5v8',
  back: 'M15 5l-7 7 7 7',
  fold: 'M9 6l6 6-6 6',
  more: 'M5 12h.01M12 12h.01M19 12h.01',
  tick: 'M5 12.5l4.5 4.5L19 7.5',
  person: 'M12 11.5a4 4 0 1 0 0-8 4 4 0 0 0 0 8zM4 20.5c0-4 3.5-6 8-6s8 2 8 6z',
  machine: 'M3 4.5h18v11.5H3zM8 20.5h8M12 16v4.5',
  join: 'M11 5h8v14h-8M3 12h11M10 8l4 4-4 4',
  out: 'M9 5H5v14h14v-4M13 5h6v6M19 5l-9 9',
  copy: 'M9 9h10v10H9zM5 15V5h10',
  plus: 'M12 5v14M5 12h14',
}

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

export async function copy(text: string) {
  try {
    await navigator.clipboard.writeText(text)
  } catch {
    // Some web views have no clipboard for pages
    const area = h('textarea', { readonly: true, class: 'offscreen', value: text })
    const before = document.activeElement as HTMLElement | null
    ;(document.querySelector('dialog[open]') ?? document.body).append(area)
    area.select()
    const worked = document.execCommand('copy')
    area.remove()
    before?.focus()
    if (!worked) return toast(t('copyFailed'), true)
  }
  toast(t('copied'))
}

export function pageHead(title: Child, back: () => void) {
  return h(
    'header',
    { class: 'pageHead' },
    h('button', { type: 'button', class: 'quiet', onclick: back }, icon(icons.back), t('back')),
    h('h1', { tabindex: -1 }, title),
  )
}
