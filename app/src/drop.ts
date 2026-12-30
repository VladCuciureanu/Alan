/** Files that are dropped on the window, or chosen. The page sees what is in them, and not where they are. */
import { app, render } from './app.ts'
import { type Given, readFiles } from './code.ts'
import { h, icon } from './dom.ts'
import { icons } from './parts.ts'
import { t } from './text/index.ts'

const place = document.getElementById('drop')!
let fail: (why: 'fileOne' | 'fileBad') => void = () => {}

async function take(files: File[]) {
  const given = await readFiles(files)
  if (typeof given === 'string') return fail(given)
  give(given)
}

export function give(given: Given) {
  app.given = given
  render()
}

/** Kept, because the browser forgets one that nobody holds. */
let picker: HTMLInputElement | null = null
export function chooseFile() {
  picker = h('input', { type: 'file', accept: '.alan', onchange: () => void take([...(picker?.files ?? [])]) })
  picker.click()
}

function show(on: boolean) {
  if (on === place.matches(':popover-open')) return
  if (on) {
    place.replaceChildren(icon(icons.file), h('strong', {}, t('dropNow')))
    place.showPopover()
  } else place.hidePopover()
}

export function startDrop(failed: typeof fail) {
  fail = failed
  const hasFiles = (event: DragEvent) => Boolean(event.dataTransfer?.types.includes('Files'))
  for (const name of ['dragenter', 'dragover'] as const) {
    document.addEventListener(name, (event) => {
      if (!hasFiles(event)) return
      // Else the browser would open the file in place of Alan
      event.preventDefault()
      event.dataTransfer!.dropEffect = 'copy'
      show(true)
    })
  }
  document.addEventListener('dragleave', (event) => !event.relatedTarget && show(false))
  document.addEventListener('drop', (event) => {
    show(false)
    if (!hasFiles(event)) return
    event.preventDefault()
    void take([...event.dataTransfer!.files])
  })
}
