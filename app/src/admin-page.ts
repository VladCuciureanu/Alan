import { act, app, asFailure, ask, go, isMachine, render, toast } from './app.ts'
import { backend } from './backend.ts'
import { clean, h, name } from './dom.ts'
import { confirmDialog } from './dialogs.ts'
import { memberIcon } from './member.ts'
import { entry } from './menu.ts'
import type { AdminChange, Overview } from './model.ts'
import { copy, hintText, pageHead, part, textInput } from './parts.ts'
import { ago, explain, t } from './text/index.ts'

const EVERY = 10_000
let overview: Overview | null = null
let error: string | null = null
let filter = ''
/** Windows, or the program with admin rights, asks the user something. */
let asking = false
let watching: ReturnType<typeof setInterval> | undefined

async function load() {
  try {
    overview = await ask<Overview>({ do: 'admin_overview' })
    error = null
  } catch (reason) {
    error = explain(asFailure(reason).code)
  }
  render()
}

/** Loads now, and again and again while the page is open. */
function watch() {
  if (watching) return
  void load()
  watching = setInterval(() => {
    if (app.page.at === 'admin') return void load()
    clearInterval(watching)
    watching = undefined
  }, EVERY)
}

async function change(request: AdminChange) {
  if (asking) {
    render()
    return false
  }
  asking = true
  render()
  let worked = false
  try {
    await backend.adminChange(request)
    worked = true
    toast(t('saved'))
  } catch (reason) {
    const { code } = asFailure(reason)
    if (code === 'not_changed') toast(t('notChanged'))
    else toast(explain(code), true)
  }
  asking = false
  await load()
  return worked
}

async function deleteRoom(room: string) {
  await act({ do: 'delete_room', room }, t('saved'))
  await load()
}

export function adminPage() {
  watch()
  return h(
    'div',
    { 'data-key': 'admin' },
    pageHead(t('administration'), () => go({ at: 'rooms' })),
    h('p', { class: 'help lead', role: 'status' }, t(asking ? 'adminAsking' : 'adminHelp')),
    error && h('p', { class: 'error', role: 'alert' }, error),
    !overview && !error && hintText(t('loading')),
    overview && [roomsPart(overview), devicesPart(overview)],
  )
}

const short = (id: string) => `${id.slice(0, 8)}…`
const nameIn = ({ devices }: Overview, id: string) => clean(devices.find((device) => device.id === id)?.name ?? short(id))

function roomsPart(overview: Overview) {
  const line = (room: Overview['rooms'][number]) => {
    const title = clean(room.name ?? short(room.id))
    const remove = () => confirmDialog(t('deleteTitle', { room: title }), t('deleteText'), t('deleteRoom'), () => deleteRoom(room.id), title)
    const facts = t('roomFacts', { name: nameIn(overview, room.created_by), n: room.online, all: room.members })
    return entry(room.id, title, null, h('bdi', {}, title), facts, () => [{ label: `${t('deleteRoom')}…`, run: remove, danger: true }])
  }
  return part(t('allRooms'), h('ul', { class: 'rows' }, overview.rooms.map(line)))
}

function devicesPart(overview: Overview) {
  const wanted = filter.trim().toLowerCase()
  const devices = overview.devices.filter((device) => !wanted || `${device.name ?? ''} ${device.id} ${device.ip ?? ''}`.toLowerCase().includes(wanted))
  const search = (value: string) => {
    filter = value
    render()
  }
  return part(
    t('devices'),
    overview.devices.length > 5 && textInput('filter', search, { type: 'search', value: filter, placeholder: t('search'), 'aria-label': t('search') }),
    devices.length === 0 && hintText(t('noDevices')),
    h('ul', { class: 'rows' }, devices.map(deviceEntry)),
  )
}

function deviceEntry(device: Overview['devices'][number]) {
  const called = device.name ?? short(device.id)
  const who = clean(called)
  const ban = (banned: boolean) => change({ do: 'admin_ban', device: device.id, banned })
  const facts = [
    device.online ? t('now') : ago(device.last_seen),
    // Only a version that differs is worth a word
    device.version !== app.version && clean(device.version),
    device.creator && t('canCreate'),
  ]
  const sign = memberIcon({ name: called, online: device.online, path: 'none', rtt_ms: null, machine: isMachine(device.id) })
  return entry(device.id, who, sign, [name(called), device.banned && h('span', { class: 'tag' }, t('banned'))], facts.filter(Boolean).join(' · '), () => [
    device.ip !== null && { label: t('copyThis', { text: device.ip }), run: () => copy(device.ip!) },
    device.ip !== null && 'line',
    { label: t(device.creator ? 'stopCreate' : 'letCreate'), run: () => change({ do: 'admin_creators', device: device.id, allowed: !device.creator }) },
    device.id !== app.state?.me.id && 'line',
    device.id !== app.state?.me.id &&
      (device.banned
        ? { label: t('unban'), run: () => ban(false) }
        : { label: `${t('ban')}…`, run: () => confirmDialog(t('banTitle', { name: who }), t('banText'), t('ban'), () => ban(true)), danger: true }),
  ])
}
