/** The offer of a new version. The program finds, checks and installs it; the page only asks whether there is one, and for the click. */
import { app, asFailure, render, toast, wished } from './app.ts'
import { backend } from './backend.ts'
import { type Child, h } from './dom.ts'
import { button } from './parts.ts'
import { forgetOn, noteOn } from './resume.ts'
import { t } from './text/index.ts'

let ready = false
let busy = false
/** Somebody said that this Alan is too old, and the program looks at once. */
let needed = false

export const startUpdates = () => void ask(false)

async function ask(now: boolean) {
  // Without an answer there is nothing to offer, and nothing to tell the user
  const version = await backend.updateReady(now).catch(() => null)
  if (!version || ready) return
  ready = true
  render()
}

async function install() {
  if (busy) return
  busy = true
  if (app.state && ['on', 'starting'].includes(wished('power', app.state.power))) noteOn(app.version)
  render()
  try {
    await backend.updateInstall()
    // Alan ends now
  } catch (error) {
    busy = ready = false
    forgetOn()
    render()
    if (asFailure(error).code !== 'not_changed') toast(t('updateFailed'), true)
    // The program has looked at the file again
    void ask(needed)
  }
}

const updateButton = () => button(t('update'), () => void install(), { class: 'primary', disabled: busy })

/**
 * The place for every error that means "too old", from the front desk, a friend or the service: call this with its code,
 * and show `text` and `button` instead of the usual sentence if it answers.
 */
export function updateOffer(code: string): { text: string; button: HTMLElement } | null {
  if (code !== 'update_needed') return null
  if (!needed) {
    needed = true
    void ask(true)
  }
  return ready ? { text: busy ? t('updateAsking') : t('updateNeeded'), button: updateButton() } : null
}

/** Below the head, while nothing else there offers it. */
export function updateNote(): Child {
  if (!ready || (app.failure ?? app.state?.problem)?.code === 'update_needed') return null
  return h(
    'section',
    { class: 'update', 'data-key': 'update', role: 'status' },
    h('p', {}, h('strong', {}, t('updateReady')), ' ', busy ? t('updateAsking') : t('updateHelp')),
    updateButton(),
  )
}
