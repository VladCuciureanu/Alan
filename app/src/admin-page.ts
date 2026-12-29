import { act, app, asFailure, ask, go, isMachine, render, Task, toast } from './app.ts'
import { backend } from './backend.ts'
import { clean, h, name } from './dom.ts'
import { confirmDialog } from './dialogs.ts'
import { toSlug } from './games.ts'
import type { AdminChange, Overview } from './model.ts'
import { button, field, form, pageHead, problems, select, submit, toggle } from './parts.ts'
import { ago, explain, t } from './text/index.ts'

const EVERY = 10_000
let overview: Overview | null = null
let error: string | null = null
let filter = ''
/** Windows, or the program with admin rights, asks the user something. */
let asking = false
let watching: ReturnType<typeof setInterval> | undefined
const short = { name: '', target: '', round: 0, task: new Task() }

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
    !overview && !error && h('p', { class: 'hint' }, t('loading')),
    overview && [roomsPart(overview), devicesPart(overview), namesPart(overview)],
  )
}

function nameIn({ devices }: Overview, id: string) {
  return clean(devices.find((device) => device.id === id)?.name ?? `${id.slice(0, 8)}…`)
}

function roomsPart(overview: Overview) {
  return h(
    'section',
    { class: 'part' },
    h('h2', {}, t('allRooms')),
    h(
      'div',
      { class: 'scroll' },
      h(
        'table',
        {},
        h('thead', {}, h('tr', {}, [t('room'), t('createdBy'), t('online')].map((title) => h('th', { scope: 'col' }, title)), h('td', {}))),
        h(
          'tbody',
          {},
          overview.rooms.map((room) => {
            const title = clean(room.name)
            return h(
              'tr',
              { 'data-key': room.id },
              h('th', { scope: 'row' }, title),
              h('td', {}, nameIn(overview, room.created_by)),
              h('td', { class: 'number' }, `${room.online} / ${room.members}`),
              h(
                'td',
                {},
                button(
                  t('deleteShort'),
                  () => confirmDialog(t('deleteTitle', { room: title }), t('deleteText'), t('deleteRoom'), () => deleteRoom(room.id), title),
                  { class: 'danger quiet', 'aria-label': t('deleteRoomName', { room: title }) },
                ),
              ),
            )
          }),
        ),
      ),
    ),
  )
}

function devicesPart(overview: Overview) {
  const wanted = filter.trim().toLowerCase()
  const devices = overview.devices.filter((device) => !wanted || `${device.name} ${device.ip}`.toLowerCase().includes(wanted))
  return h(
    'section',
    { class: 'part' },
    h('h2', {}, t('devices')),
    overview.devices.length > 5 &&
      field(
        t('search'),
        h('input', {
          id: 'filter',
          type: 'search',
          autocomplete: 'off',
          value: filter,
          oninput: (event: Event) => {
            filter = (event.target as HTMLInputElement).value
            render()
          },
        }),
      ),
    devices.length === 0 && h('p', { class: 'hint' }, t('noDevices')),
    h(
      'ul',
      { class: 'rows' },
      devices.map((device) => {
        const who = clean(device.name)
        const own = device.id === app.state?.me.id
        return h(
          'li',
          { 'data-key': device.id },
          h(
            'span',
            { class: 'what' },
            h('strong', {}, name(device.name), isMachine(device.id) && h('span', { class: 'small' }, ` · ${t('machine')}`), device.banned && h('span', { class: 'tag' }, t('banned'))),
            h('span', { class: 'small' }, `${device.ip} · ${clean(device.version)} · ${device.online ? t('now') : ago(device.last_seen)}`),
          ),
          h(
            'label',
            { class: 'inline' },
            t('mayCreate'),
            toggle({
              id: `creator-${device.id}`,
              label: t('mayCreateName', { name: who }),
              on: device.creator,
              change: (allowed) => void change({ do: 'admin_creators', device: device.id, allowed }),
            }),
          ),
          !own &&
            (device.banned
              ? button(t('unban'), () => void change({ do: 'admin_ban', device: device.id, banned: false }), { class: 'quiet', 'aria-label': t('unbanName', { name: who }) })
              : button(
                  t('ban'),
                  () => confirmDialog(t('banTitle', { name: who }), t('banText'), t('ban'), () => change({ do: 'admin_ban', device: device.id, banned: true })),
                  { class: 'danger quiet', 'aria-label': t('banName', { name: who }) },
                )),
        )
      }),
    ),
  )
}

function namesPart(overview: Overview) {
  const { task } = short
  // A short name leads to a device in one of the admin's own rooms
  const targets = app.state!.rooms.flatMap((room) =>
    room.members.map((member) => ({ value: `${member.id} ${room.id}`, label: `${clean(member.name)} (${clean(room.name)})` })),
  )
  short.target ||= targets[0]?.value ?? ''
  const add = () => {
    const entry = toSlug(short.name)
    const [device, room] = short.target.split(' ')
    if (!entry || !device || !room) return task.fail(t('roomNameBad'))
    void task.run(async () => {
      if (await change({ do: 'admin_names', name: entry, device, room })) Object.assign(short, { name: '', round: short.round + 1 })
    })
  }
  return h(
    'section',
    { class: 'part' },
    h('h2', {}, t('shortNames')),
    h('p', { class: 'help' }, t('shortNamesHelp')),
    h(
      'ul',
      { class: 'rows' },
      overview.names.map((entry) => {
        const room = overview.rooms.find((one) => one.id === entry.room)
        const where = `${t(isMachine(entry.id) ? 'leadsToMachine' : 'leadsToPc', { name: nameIn(overview, entry.id) })} ${t('inRoom', { room: clean(room?.name ?? '?') })}`
        return h(
          'li',
          { 'data-key': entry.name },
          h('span', { class: 'what' }, h('strong', {}, `${clean(entry.name)}.alan`), h('span', { class: 'small' }, where)),
          button(t('remove'), () => void change({ do: 'admin_names', name: entry.name, device: null, room: null }), {
            class: 'danger quiet',
            'aria-label': t('deleteName', { name: clean(entry.name) }),
          }),
        )
      }),
    ),
    h(
      'div',
      { 'data-key': `new ${short.round}` },
      form(
        add,
        h(
          'div',
          { class: 'line' },
          field(t('newName'), h('input', { id: 'shortName', maxlength: 32, autocomplete: 'off', oninput: (event: Event) => (short.name = (event.target as HTMLInputElement).value) })),
          field(t('leadsTo'), select('shortTo', targets, short.target, (value) => (short.target = value))),
          submit(task, t('add')),
        ),
        problems(task),
      ),
    ),
  )
}
