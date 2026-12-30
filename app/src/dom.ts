/** Elements are only ever made from tags in this program; everything else becomes text. */

export type Child = Node | string | number | null | undefined | false | Child[]
type Handler = (event: never) => unknown
type Props = Record<string, string | number | boolean | null | undefined | Handler>

const EVENTS = ['onclick', 'onchange', 'oninput', 'onsubmit', 'onkeydown', 'ondblclick', 'oncontextmenu', 'onpointerdown'] as const
const SVG = 'http://www.w3.org/2000/svg'

export function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Props = {},
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const element = document.createElement(tag)
  add(element, children)
  for (const [name, value] of Object.entries(props)) {
    if (typeof value === 'function') Object.assign(element, { [name]: value })
    else if (name === 'value') Object.assign(element, { value: value ?? '' })
    else if (value === true) element.setAttribute(name, '')
    else if (value !== false && value != null) element.setAttribute(name, String(value))
  }
  return element
}

function add(parent: Node, children: Child[]) {
  for (const child of children) {
    if (Array.isArray(child)) add(parent, child)
    else if (child instanceof Node) parent.appendChild(child)
    else if (child || child === 0) parent.appendChild(document.createTextNode(String(child)))
  }
}

/** A part of a drawing. */
export function draw(name: string, attributes: Record<string, string>, ...parts: Element[]) {
  const element = document.createElementNS(SVG, name)
  for (const [key, value] of Object.entries(attributes)) element.setAttribute(key, value)
  element.append(...parts)
  return element
}

/** A drawing of lines, for the eye only. */
export function icon(path: string, box = 24) {
  return draw('svg', { viewBox: `0 0 ${box} ${box}`, class: 'icon', 'aria-hidden': 'true' }, draw('path', { d: path }))
}

/** Text that somebody else chose: on one line, without characters that turn or hide the text around it. */
export function clean(text: string) {
  return text.replace(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\p{Co}\p{Cn}]/gu, '').trim() || '?'
}

export function name(text: string) {
  return h('bdi', {}, clean(text))
}

/** A long address, which breaks only at its dots. */
export const dotted = (address: string) => address.split('.').flatMap((part, at) => (at ? [h('wbr'), `.${part}`] : [part]))

const key = (node: Node) => (node instanceof HTMLElement ? node.dataset.key : undefined)

/** Makes `old` look like `made`, and keeps what is the same: focus, typed text and running transitions survive. */
export function patch(old: Element, made: Element) {
  for (const { name } of [...old.attributes]) {
    if (!made.hasAttribute(name) && name !== 'open') old.removeAttribute(name)
  }
  for (const { name, value } of made.attributes) {
    if (old.getAttribute(name) !== value) old.setAttribute(name, value)
  }
  for (const event of EVENTS) Object.assign(old, { [event]: (made as HTMLElement)[event] })
  if (old instanceof HTMLInputElement && (old.type === 'checkbox' || old.type === 'radio')) {
    old.checked = made.hasAttribute('checked')
  }
  patchChildren(old, made)
  if (old instanceof HTMLOptionElement) old.selected = made.hasAttribute('selected')
}

export function patchChildren(old: Element, made: Element) {
  const wanted = [...made.childNodes]
  const keys = new Set(wanted.map(key))
  const byKey = new Map([...old.childNodes].flatMap((node) => (key(node) ? [[key(node), node] as const] : [])))
  let next = old.firstChild
  const skipGone = () => {
    while (next && key(next) && !keys.has(key(next))) {
      const gone: ChildNode = next
      next = next.nextSibling
      gone.remove()
    }
  }
  for (const node of wanted) {
    skipGone()
    const match = key(node) ? byKey.get(key(node)) : next && !key(next) ? next : undefined
    if (!match || match.nodeName !== node.nodeName) {
      old.insertBefore(node, next)
      continue
    }
    if (match === next) next = next.nextSibling
    else old.insertBefore(match, next)
    if (match instanceof Element) patch(match, node as Element)
    else if (match.nodeValue !== node.nodeValue) match.nodeValue = node.nodeValue
  }
  while (next) {
    const gone: ChildNode = next
    next = next.nextSibling
    gone.remove()
  }
}
