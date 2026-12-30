import { app, go, render, start } from './app.ts'
import { deskPage } from './desk-page.ts'
import { type Child, h } from './dom.ts'
import { casing, closing, head, powerNow, pressPower, tellTray } from './head.ts'
import { startDrop } from './drop.ts'
import { tellEdges } from './edges.ts'
import { offer, refuse } from './join.ts'
import { startLook } from './look.ts'
import { menuIsOpen } from './menu.ts'
import { takeNote } from './resume.ts'
import { roomPage } from './room-page.ts'
import { roomsPage } from './rooms.ts'
import { settingsPage } from './settings-page.ts'
import { startUpdates, updateNote } from './update.ts'
import { welcome } from './welcome.ts'

function page(): Child {
  const { page, state } = app
  if (!state || page.at === 'rooms') return h('div', { 'data-key': 'rooms', class: 'list' }, roomsPage())
  if (page.at === 'room') return roomPage(page.id)
  return page.at === 'desk' ? deskPage(page.id) : settingsPage()
}

function whole(): Child {
  document.documentElement.dataset.power = powerNow()
  tellTray()
  // Once the new page is there
  requestAnimationFrame(tellEdges)
  return welcome() ?? [casing(), head(), updateNote(), h('main', { id: 'page', 'data-key': 'page' }, h('div', { class: app.state && app.page.at !== 'rooms' ? 'sheet' : '' }, page()))]
}

startLook(tellTray)
startUpdates()
startDrop(refuse)
start(whole, {
  given: offer,
  badFile: () => refuse('fileBad'),
  closing,
  press: pressPower,
  started: () => takeNote(app.version) && app.state?.power === 'off' && pressPower(),
})

document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && !event.defaultPrevented && !app.dialog && !menuIsOpen() && app.page.at !== 'rooms') go({ at: 'rooms' })
})
window.addEventListener('languagechange', render)
