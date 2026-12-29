import { app, go, render, setNamed, start } from './app.ts'
import { adminPage } from './admin-page.ts'
import { joinDialog, joinForm } from './dialogs.ts'
import { type Child, clean, h } from './dom.ts'
import { head, menuBar } from './head.ts'
import { menuIsOpen } from './menu.ts'
import { button } from './parts.ts'
import { roomPage } from './room-page.ts'
import { roomsPage } from './rooms.ts'
import { languageChoice, nameForm, settingsPage } from './settings-page.ts'
import { t } from './text/index.ts'

let named: (() => HTMLElement) | null = null
let invited: (() => HTMLElement) | null = null
let wasNamed: boolean | null = null

function greeted() {
  setNamed()
  queueMicrotask(() => document.getElementById('invite')?.focus())
}

/** Whoever starts Alan for the first time gives a name and then an invite. */
function welcome(): Child {
  const { state } = app
  if (!state) return null
  wasNamed ??= app.named
  if (wasNamed || app.welcomed) return null
  let step: Child
  if (!app.named) {
    named ??= nameForm(t('next'), greeted, true)
    step = h('div', { 'data-key': 'name' }, h('h1', { tabindex: -1 }, t('nameTitle')), named(), languageChoice())
  } else {
    const skip = () => {
      app.welcomed = true
      go({ at: 'rooms' })
    }
    invited ??= joinForm('', button(t('noInvite'), skip, { class: 'quiet' }))
    step = h('div', { 'data-key': 'invite' }, h('h1', { tabindex: -1 }, t('inviteTitle', { name: clean(state.me.name) })), h('p', {}, t('inviteHelp')), invited())
  }
  return [
    h('header', { class: 'head greeting', 'data-key': 'greeting' }, h('p', { class: 'title' }, t('welcome')), h('p', { class: 'hint' }, t('welcomeText'))),
    h('main', { id: 'page', 'data-key': 'page' }, h('div', { class: 'sheet welcome' }, step)),
  ]
}

function page(): Child {
  const { page, state } = app
  if (!state || page.at === 'rooms') return h('div', { 'data-key': 'rooms', class: 'list' }, roomsPage())
  if (page.at === 'room') return roomPage(page.id)
  return page.at === 'admin' && app.admin ? adminPage() : settingsPage()
}

start(
  () => welcome() ?? [menuBar(), head(), h('main', { id: 'page', 'data-key': 'page' }, h('div', { class: app.state && app.page.at !== 'rooms' ? 'sheet' : '' }, page()))],
  (code) => joinDialog(code),
)

document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && !event.defaultPrevented && !app.dialog && !menuIsOpen() && app.page.at !== 'rooms') go({ at: 'rooms' })
})
window.addEventListener('languagechange', render)
