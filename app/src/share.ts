/** A link that somebody else gets, as text, as a file and as a QR code. */
import { asFailure, closeDialog, toast } from './app.ts'
import { backend } from './backend.ts'
import { draw, h, icon } from './dom.ts'
import { actions, button, copy, field, icons } from './parts.ts'
import { type Points, qr } from './qr.ts'
import { explain, t } from './text/index.ts'

/** Around the code there has to be this much light, in points of the code. */
const QUIET = 4
/** The dialog in a window of the usual width. Whole pixels for each point scan best. */
const WIDTH = 271

const shapes = (points: Points) => points.map((row, y) => row.map((dark, x) => (dark ? `M${x + QUIET} ${y + QUIET}h1v1h-1z` : '')).join('')).join('')
let last = { link: '', size: 0, path: '' }

/** Black on white in every look: many cameras do not read it the other way round. */
function picture(link: string) {
  if (last.link !== link) {
    const points = qr(link)
    last = { link, size: points.length + 2 * QUIET, path: shapes(points) }
  }
  const { size, path } = last
  const width = String(size * Math.max(2, Math.floor(WIDTH / size)))
  return draw(
    'svg',
    { class: 'qr', viewBox: `0 0 ${size} ${size}`, width, height: width, role: 'img', 'aria-label': t('qrCode'), 'shape-rendering': 'crispEdges' },
    draw('rect', { width: '100%', height: '100%', fill: '#ffffff' }),
    draw('path', { d: path, fill: '#000000' }),
  )
}

async function save(name: string, link: string) {
  try {
    toast(t('savedAs', { file: await backend.saveLink(name, link) }))
  } catch (error) {
    toast(explain(asFailure(error).code), true)
  }
}

/** `name`: what the file is called. */
export function handOut(link: string, label: string, name: string) {
  const input = h('input', { id: 'link', readonly: true, value: link, onclick: (event: Event) => (event.target as HTMLInputElement).select() })
  return [
    picture(link),
    field(label, input),
    actions(
      button([icon(icons.copy), t('copyLink')], () => void copy(link), { class: 'primary', id: 'copyLink' }),
      button([icon(icons.file), t('saveFile')], () => void save(name, link), { id: 'saveLink' }),
      button(t('done'), closeDialog),
    ),
  ]
}
