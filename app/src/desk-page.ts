/** The page of a front desk that this person runs: who may join it, and what is there. */
import { act, app, asFailure, ask, closeDialog, go, isMachine, keepDialog, openDialog, render, Task, toast } from './app.ts'
import { backend } from './backend.ts'
import { deskFacts, deskName, deskOf, ownDesks } from './desks.ts'
import { confirmDialog } from './dialogs.ts'
import { type Child, clean, h, name } from './dom.ts'
import { memberIcon } from './member.ts'
import { entry } from './menu.ts'
import type { AdminChange, Desk, Overview, Pass } from './model.ts'
import { actions, addButton, button, copy, field, form, helpText, hintText, pageHead, part, problems, radios, submit, textInput, toggle } from './parts.ts'
import { handOut } from './share.ts'
import { ago, dateTime, explain, shortDate, t } from './text/index.ts'

const EVERY = 10_000
const MOST_USES = 50

const nothing = (desk = '') => ({ desk, overview: null as Overview | null, passes: [] as Pass[], error: null as string | null, filter: '' })
/** Of the front desk that is shown now. */
let seen = nothing()
/** Windows, or the program with admin rights, asks the user something. */
let asking = false
let watching: ReturnType<typeof setInterval> | undefined

let latest = 0
async function load() {
  const of = seen
  const own = ++latest
  try {
    const { passes, ...overview } = await ask<Overview & { passes: Pass[] }>({ do: 'admin_overview', desk: of.desk })
    // An answer from before a change must not cover the newer one
    if (own !== latest) return
    Object.assign(of, { overview, passes, error: null })
  } catch (reason) {
    if (own !== latest) return
    of.error = explain(asFailure(reason).code)
  }
  render()
}

/** Loads now, and again and again while the page is open. */
function watch(desk: string) {
  if (seen.desk !== desk) {
    seen = nothing(desk)
    if (watching) void load()
  }
  if (watching) return
  void load()
  watching = setInterval(() => {
    if (app.page.at === 'desk') return void load()
    clearInterval(watching)
    watching = undefined
  }, EVERY)
}

/** One after the other: the list can show a change a moment before the program with admin rights has ended. */
let before: Promise<unknown> = Promise.resolve()
function change(request: AdminChange) {
  const own = before.then(() => changeNow(request))
  before = own
  return own
}

async function changeNow(request: AdminChange) {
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

export function deskPage(id: string): Child {
  const desk = deskOf(id)
  if (!desk?.owner) {
    queueMicrotask(() => go({ at: 'rooms' }))
    return null
  }
  watch(id)
  const { overview, error } = seen
  return h(
    'div',
    { 'data-key': `desk ${id}` },
    pageHead(ownDesks().length > 1 ? name(deskName(desk)) : t('frontDesk'), () => go({ at: 'rooms' })),
    h('p', { class: 'help lead', role: 'status' }, t(asking ? 'adminAsking' : 'adminHelp')),
    error && h('p', { class: 'error lead', role: 'alert' }, error),
    passesPart(desk),
    !overview && !error && hintText(t('loading')),
    overview && [roomsPart(overview), devicesPart(desk, overview)],
    part(t('details'), deskFacts(desk)),
  )
}

const isOpen = (pass: Pass) => pass.used < pass.uses && pass.expires > Date.now() / 1000

function passesPart(desk: Desk) {
  const line = (pass: Pass) => {
    const title = pass.note ? clean(pass.note) : t('noNote')
    const open = isOpen(pass)
    const state = open ? t('goodUntil', { date: shortDate(new Date(pass.expires * 1000)) }) : t(pass.used < pass.uses ? 'passOver' : 'passUsedUp')
    const withdraw = () =>
      confirmDialog(t('withdrawPassTitle', { name: title }), t('withdrawPassText'), t('withdraw'), async () => {
        await ask({ do: 'close_pass', desk: desk.id, pass: pass.pass })
        toast(t('passWithdrawn'))
        await load()
      })
    const facts = [t('passUsed', { n: pass.used, all: pass.uses }), state, pass.create && t('canCreate')]
    return entry(pass.pass, title, null, h('bdi', {}, title), facts.filter(Boolean).join(' · '), () => [open && { label: `${t('withdraw')}…`, run: withdraw, danger: true }])
  }
  const letIn = (on: boolean) => void change({ do: 'desk_rules', desk: desk.id, invites_let_in: on })
  const sorted = [...seen.passes].sort((a, b) => Number(isOpen(b)) - Number(isOpen(a)) || b.expires - a.expires)
  return part(
    t('newPeople'),
    sorted.length > 0 && h('ul', { class: 'rows' }, sorted.map(line)),
    addButton(t('invitePeople'), () => passDialog(desk)),
    h('label', { class: 'inline' }, toggle({ id: 'letIn', label: t('letIn'), on: desk.invites_let_in, change: letIn }), t('letIn')),
    helpText(t(desk.invites_let_in ? 'letInOn' : 'letInOff')),
  )
}

/** What the front desk is called in a pass, if nobody has said so yet. */
function usualName(desk: Desk) {
  const me = clean(app.state?.me.name ?? '')
  const usual = desk.name === null ? t('deskOf', { name: me }) : clean(desk.name)
  return [...usual].length <= 32 ? usual : me
}

export function passDialog(desk: Desk, dismiss: () => void = closeDialog) {
  const task = new Task()
  let called = usualName(desk)
  let uses = '1'
  let days = '7'
  let create = false
  let note = ''
  let link = ''
  let badName = false
  let badUses = false
  const make = () => {
    const count = /^\d+$/.test(uses.trim()) ? Number(uses) : 0
    badUses = count < 1 || count > MOST_USES
    badName = !called.trim() || [...called.trim()].length > 32
    if (badUses || badName) return task.fail(null)
    void task.run(async () => {
      link = (await ask<{ link: string }>({ do: 'make_pass', desk: desk.id, name: called.trim(), uses: count, days: Number(days), create, note: note.trim() })).link
      keepDialog()
      render()
      queueMicrotask(() => document.getElementById('copyLink')?.focus())
      if (app.page.at === 'desk') void load()
    })
  }
  const result = () => {
    const date = dateTime(new Date(Date.now() + Number(days) * 86_400_000))
    return [h('p', {}, h('strong', {}, t('whoeverHasThis')), ' ', t('passReady', { n: Number(uses), date })), handOut(link, t('passLink'), clean(called))]
  }
  const typed = (set: (value: string) => void) => (value: string) => {
    set(value)
    badName = badUses = false
    task.fail(null)
  }
  const questions = () =>
    form(
      make,
      field(t('howMany'), textInput('uses', typed((value) => (uses = value)), { inputmode: 'numeric', maxlength: 2, value: uses, autofocus: true, class: 'short' }), t('howManyHelp'), badUses ? t('howManyBad', { most: MOST_USES }) : null),
      radios('days', t('validFor'), ['1', '7', '30'].map((value) => ({ value, label: t('days', { n: Number(value) }) })), days, (value) => {
        days = value
        render()
      }),
      h('label', { class: 'inline' }, toggle({ id: 'mayCreate', label: t('mayCreate'), on: create, change: (on) => {
        create = on
        render()
      } }), t('mayCreate')),
      field(t('note'), textInput('note', (value) => (note = value), { maxlength: 64 }), t('noteHelp')),
      field(t('deskName'), textInput('deskName', typed((value) => (called = value)), { maxlength: 32, value: called }), t('deskNameHelp'), badName ? t('nameBad') : null),
      problems(task),
      actions(submit(task, t('makePass')), button(t('cancel'), dismiss)),
    )
  openDialog({ title: () => t('invitePeople'), body: () => h('div', { 'data-key': link ? 'link' : 'ask' }, link ? result() : questions()) })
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
  return part(t('allRooms'), overview.rooms.length === 0 ? hintText(t('noRooms')) : h('ul', { class: 'rows' }, overview.rooms.map(line)))
}

function devicesPart(desk: Desk, overview: Overview) {
  const wanted = seen.filter.trim().toLowerCase()
  const devices = overview.devices.filter((device) => !wanted || `${device.name ?? ''} ${device.id} ${device.ip ?? ''}`.toLowerCase().includes(wanted))
  const search = (value: string) => {
    seen.filter = value
    render()
  }
  return part(
    t('devices'),
    overview.devices.length > 5 && textInput('filter', search, { type: 'search', value: seen.filter, placeholder: t('search'), 'aria-label': t('search') }),
    devices.length === 0 && hintText(t('noDevices')),
    h('ul', { class: 'rows' }, devices.map((device) => deviceEntry(desk.id, device))),
  )
}

function deviceEntry(desk: string, device: Overview['devices'][number]) {
  const called = device.name ?? short(device.id)
  const who = clean(called)
  const ban = (banned: boolean) => change({ do: 'admin_ban', desk, device: device.id, banned })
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
    { label: t(device.creator ? 'stopCreate' : 'letCreate'), run: () => change({ do: 'admin_creators', desk, device: device.id, allowed: !device.creator }) },
    device.id !== app.state?.me.id && 'line',
    device.id !== app.state?.me.id &&
      (device.banned
        ? { label: t('unban'), run: () => ban(false) }
        : { label: `${t('ban')}…`, run: () => confirmDialog(t('banTitle', { name: who }), t('banText'), t('ban'), () => ban(true)), danger: true }),
  ])
}
