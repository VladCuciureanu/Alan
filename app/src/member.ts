/** What the list and the room's settings both show of a member, and what can be done with it. */
import { app, ask, closeDialog, openDialog, openName, render, roomOf, Task, toast } from './app.ts'
import { confirmDialog } from './dialogs.ts'
import { clean, dotted, h, icon, name } from './dom.ts'
import type { Items } from './menu.ts'
import type { Member, Room } from './model.ts'
import { actions, button, copy, field, form, helpText, icons, problems, radios, select, submit } from './parts.ts'
import { t } from './text/index.ts'

/** How the member is reached, in a few words. */
function connection({ online, path, rtt_ms }: Pick<Member, 'online' | 'path' | 'rtt_ms'>) {
  if (!online) return t('offline')
  const way = path === 'none' ? t('onlineNow') : t(path === 'relayed' ? 'relayed' : 'direct')
  return rtt_ms == null ? way : `${way}, ${Math.round(rtt_ms)} ms`
}

/** A person or a server; its color says how it is reached. */
export function memberIcon(member: Pick<Member, 'name' | 'online' | 'path' | 'rtt_ms' | 'machine'>) {
  const state = !member.online ? 'away' : member.path === 'relayed' ? 'relayed' : 'here'
  const kind = t(member.machine ? 'machine' : 'person')
  const way = [connection(member), member.online && member.path !== 'none' && t(member.path === 'relayed' ? 'relayedHelp' : 'directHelp')].filter(Boolean).join('. ')
  return h('span', { class: `kind ${state}${member.machine ? ' device' : ''}`, title: way }, member.machine ? icon(icons.machine) : [icon(icons.person), h('span', { class: 'initial', 'aria-hidden': 'true' }, [...clean(member.name)][0]!.toUpperCase())], h('span', { class: 'hidden' }, kind))
}

/** What this device may do with a member. */
export function rights(room: Room, member: Member) {
  const owner = room.role === 'owner'
  const mine = member.id === app.state!.me.id
  const owns = member.owner ?? (mine && owner)
  const runs = room.role !== 'member'
  return {
    mine,
    owns,
    /** The marks in the member list: only somebody who runs the room signs it. */
    mark: runs && (owner || !owns),
    talk: runs && !mine,
    admin: owner && !mine && !owns,
    // Only the owner's key may remove somebody who helps run the room, and nobody removes the owner
    remove: room.may.remove && !mine && !owns && (owner || !member.admin),
  }
}

/** The web pages of a member: under the names given to it, or else under its own if it has a web server. */
export function pagesOf(room: Room, member: Member) {
  const given = room.sites.filter((site) => site.device === member.id)
  if (given.length > 0 || !member.full) return given
  const ports = room.hosted.filter((game) => game.by === member.id).flatMap((game) => game.ports.filter((port) => port.proto === 'tcp').map((port) => port.port))
  const https = ports.includes(443)
  return https || ports.includes(80) ? [{ id: `own ${member.id}`, full: member.full, https }] : []
}

export function memberItems(room: Room, member: Member, open: boolean): Items {
  const may = rights(room, member)
  const pages = open ? pagesOf(room, member) : []
  return [
    ...pages.map((entry) => ({ label: t('openPage', { name: clean(entry.full) }), run: () => openName(entry.full, entry.https), strong: true })),
    !!member.full && { label: t('copyThis', { text: clean(member.full) }), run: () => copy(member.full!) },
    { label: t('copyThis', { text: member.ip }), run: () => copy(member.ip) },
    'line',
    { label: t('memberDetails'), run: () => memberDialog(room, member) },
    'line',
    may.remove && { label: t('removeFrom'), run: () => removeDialog(room, member), danger: true },
  ]
}

export function removeDialog(room: Room, member: Member) {
  const who = clean(member.name)
  confirmDialog(t('removeTitle', { name: who }), t('removeText', { name: who, room: clean(room.name) }), t('remove'), async () => {
    await ask({ do: 'remove_member', room: room.id, device: member.id })
    toast(t('removed', { name: who }))
  })
}

type Reach = 'all' | 'some'

/** Who and where a member is, and for those who run the room, what the member is and may do. */
export function memberDialog({ id: at }: Room, { id }: Member) {
  const task = new Task()
  const now = () => {
    const room = roomOf(at)
    const member = room?.members.find((one) => one.id === id)
    return room && member && { room, member }
  }
  const first = now()
  if (!first) return
  const who = clean(first.member.name)
  let machine = Boolean(first.member.machine)
  let admin = first.member.admin
  let reach: Reach = first.member.only ? 'some' : 'all'
  const chosen = new Set(first.member.only ?? [])

  /** Only what differs, so that a second try does the rest. */
  const save = async () => {
    const found = now()
    if (!found) return
    const { room, member } = found
    const may = rights(room, member)
    if (may.mark && machine !== Boolean(member.machine)) await ask({ do: 'set_machine', room: at, device: id, machine })
    const only = reach === 'all' ? null : [...chosen].sort()
    if (may.talk && JSON.stringify(only) !== JSON.stringify(member.only ? [...member.only].sort() : null)) await ask({ do: 'set_only', room: at, device: id, only })
    if (may.admin && admin !== member.admin) {
      await ask({ do: 'rules', room: at, admins: room.members.filter((one) => (one.id === id ? admin : one.admin)).map((one) => one.id) })
    }
  }

  openDialog({
    title: () => who,
    body: () => {
      const found = now()
      if (!found) return h('div', {}, h('p', {}, t('not_found')), actions(button(t('close'), closeDialog)))
      const { room, member } = found
      const may = rights(room, member)
      const change = may.mark || may.talk || may.admin
      return form(
        () =>
          void task.run(async () => {
            await save()
            closeDialog()
            toast(t('saved'))
          }),
        h(
          'dl',
          {},
          h('dt', {}, t('address')),
          h('dd', {}, h('div', {},
            member.full && h('div', {}, button([dotted(clean(member.full)), icon(icons.copy)], () => void copy(member.full!), { class: 'link', 'aria-label': `${t('copyAddress', { name: who })}: ${clean(member.full)}` })),
            h('div', {}, button([member.ip, icon(icons.copy)], () => void copy(member.ip), { class: 'link', 'aria-label': `${t('copyAddress', { name: who })}: ${member.ip}` })),
          )),
          !may.mine && [h('dt', {}, t('connection')), h('dd', {}, connection(member))],
          !may.admin && [h('dt', {}, t('role')), h('dd', {}, t(may.owns ? 'roleOwner' : member.admin ? 'roleAdmin' : 'roleMember'))],
        ),
        member.online && member.path === 'relayed' && helpText(t('relayedHelp')),
        may.mark && field(t('kind'), select('kind', [{ value: 'person', label: t('kindPerson') }, { value: 'machine', label: t('kindMachine') }], machine ? 'machine' : 'person', (value) => (machine = value === 'machine'))),
        may.admin && field(t('role'), select('role', [{ value: 'member', label: t('roleMember') }, { value: 'admin', label: t('roleAdminLong') }], admin ? 'admin' : 'member', (value) => (admin = value === 'admin'))),
        may.talk && reachPart(room, member, () => reach, (value) => (reach = value), chosen),
        problems(task),
        actions(change && submit(task, t('save')), button(t(change ? 'cancel' : 'close'), closeDialog, { autofocus: !change })),
      )
    },
  })
}

function reachPart(room: Room, member: Member, reach: () => Reach, set: (value: Reach) => void, chosen: Set<string>) {
  const pick = (id: string) => () => {
    if (!chosen.delete(id)) chosen.add(id)
    render()
  }
  return h(
    'div',
    { class: 'fields tight', 'data-key': 'reach' },
    radios('reach', t('reach'), [{ value: 'all', label: t('onlyAll') }, { value: 'some', label: t('onlySome') }], reach(), (value) => {
      set(value)
      render()
    }),
    reach() === 'some' && [
      h(
        'div',
        { class: 'checks', 'data-key': 'checks' },
        room.members
          .filter((one) => one.id !== member.id)
          .map((one) => h('label', { 'data-key': one.id }, h('input', { type: 'checkbox', checked: chosen.has(one.id), onchange: pick(one.id) }), name(one.name))),
      ),
      helpText(t('reachHelp', { name: clean(member.name) })),
    ],
  )
}
