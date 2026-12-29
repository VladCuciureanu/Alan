import { act, app, asFailure, ask, go, isMachine, nameOf, roomOf, Task, toast, wish, wished } from './app.ts'
import { type Child, clean, h, name } from './dom.ts'
import { confirmDialog, inviteDialog } from './dialogs.ts'
import { toSlug } from './games.ts'
import { makeAdmin, mark, memberIcon, onlyDialog, removeDialog, rights } from './member.ts'
import type { Invite, Member, Room, Who } from './model.ts'
import { button, field, form, pageHead, problems, select, submit, toggle } from './parts.ts'
import { dateTime, t } from './text/index.ts'

const backToRooms = () => go({ at: 'rooms' })

export function roomPage(id: string): Child {
  const room = roomOf(id)
  if (!room) {
    queueMicrotask(backToRooms)
    return null
  }
  const title = clean(room.name)
  return h(
    'div',
    { 'data-key': `settings ${id}` },
    pageHead(title, backToRooms),
    membersPart(room, t('people'), room.members.filter((one) => !one.machine), true),
    membersPart(room, t('machines'), room.members.filter((one) => one.machine), false),
    room.invites && room.invites.length > 0 && invitesPart(room, room.invites),
    (room.may.names || room.names.length > 0) && namesPart(room),
    room.may.rules && rulesPart(room),
    room.role === 'owner' && relayPart(),
    h(
      'section',
      { class: 'part' },
      room.role === 'owner'
        ? button(t('deleteRoom'), () => deleteRoom(room), { class: 'danger quiet' })
        : button(t('leave'), () => leaveRoom(room), { class: 'danger quiet' }),
    ),
  )
}

export function deleteRoom({ id, name: given }: Room) {
  const room = clean(given)
  confirmDialog(t('deleteTitle', { room }), t('deleteText'), t('deleteRoom'), async () => {
    await act({ do: 'delete_room', room: id }, t('deleted', { room }))
  }, room)
}

export function leaveRoom({ id, name: given }: Room) {
  const room = clean(given)
  confirmDialog(t('leaveTitle', { room }), t('leaveText'), t('leave'), async () => {
    await act({ do: 'leave', room: id }, t('left', { room }))
  })
}

function membersPart(room: Room, title: string, members: Member[], last: boolean) {
  if (members.length === 0 && !last) return null
  return h(
    'section',
    { class: 'part', 'data-key': title },
    h('h2', {}, title),
    h('ul', { class: 'rows stacked' }, members.map((member) => memberEntry(room, member))),
    last && room.may.invite && h('div', { class: 'actions' }, button(t('inviteFriend'), () => inviteDialog(room))),
  )
}

function memberEntry(room: Room, member: Member) {
  const who = clean(member.name)
  const may = rights(room, member)
  const { only } = member
  return h(
    'li',
    { 'data-key': member.id },
    h(
      'span',
      { class: 'who' },
      memberIcon(member),
      h('span', { class: 'what' }, h('strong', {}, name(member.name), may.mine && ` (${t('you')})`), h('span', { class: 'small' }, member.ip, (may.owns || member.admin) && ` · ${t(may.owns ? 'ownsRoom' : 'admin')}`)),
    ),
    h(
      'span',
      { class: 'tools' },
      may.mark &&
        !may.owns &&
        h('label', { class: 'inline' }, t('isMachine'), toggle({ id: `machine-${member.id}`, label: t('isMachineName', { name: who }), on: Boolean(member.machine), change: () => void mark(room, member) })),
      may.admin &&
        h('label', { class: 'inline' }, t('helpsRun'), toggle({ id: `admin-${member.id}`, label: t('makeAdmin', { name: who }), on: wished(`admin ${member.id}`, member.admin), change: (on) => makeAdmin(room, member, on) })),
      may.talk && button(`${t('talksTo')}: ${only ? t('talksToSome', { n: only.length }) : t('talksToAll')}`, () => onlyDialog(room, member), { class: 'quiet', 'aria-haspopup': 'dialog' }),
      may.remove && button(t('remove'), () => removeDialog(room, member), { class: 'danger quiet', 'aria-label': t('removeName', { name: who }) }),
    ),
  )
}

function invitesPart(room: Room, invites: Invite[]) {
  const runs = room.role !== 'member'
  const withdraw = async (invite: Invite) => {
    try {
      await ask({ do: 'cancel_invite', room: room.id, invite: invite.invite })
      toast(t('withdrawn'))
    } catch (error) {
      if (asFailure(error).code !== 'used') throw error
      toast(t('withdrawnTooLate'), true)
    }
  }
  return h(
    'section',
    { class: 'part' },
    h('h2', {}, t('invites')),
    h('p', { class: 'help' }, t('invitesHelp')),
    h(
      'ul',
      { class: 'rows' },
      [...invites]
        .sort((a, b) => a.expires - b.expires)
        .map((invite) => {
          const until = t('goodUntil', { date: dateTime(new Date(invite.expires * 1000)) })
          const label = invite.label ? clean(invite.label) : t('forAnyone')
          return h(
            'li',
            { 'data-key': invite.invite },
            h('span', { class: 'what' }, h('strong', {}, h('bdi', {}, label)), h('span', { class: 'small' }, until, !invite.mine && ` · ${t('notMine')}`)),
            (invite.mine || runs) &&
              button(t('withdraw'), () => confirmDialog(t('withdrawTitle', { name: label }), t(runs ? 'withdrawText' : 'withdrawTextMember'), t('withdraw'), () => withdraw(invite)), {
                class: 'danger quiet',
                'aria-label': t('withdrawName', { name: label }),
              }),
          )
        }),
    ),
  )
}

const newName = { room: '', name: '', id: '', round: 0, task: new Task() }

function namesPart(room: Room) {
  if (newName.room !== room.id) Object.assign(newName, { room: room.id, name: '', id: app.state!.me.id, round: newName.round + 1, task: new Task() })
  const { task } = newName
  const add = () => {
    const entry = toSlug(newName.name)
    if (!entry) return task.fail(t('roomNameBad'))
    void task.run(async () => {
      await ask({ do: 'set_name_entry', room: room.id, name: entry, device: newName.id })
      Object.assign(newName, { name: '', round: newName.round + 1 })
    })
  }
  return h(
    'section',
    { class: 'part' },
    h('h2', {}, t('names')),
    h('p', { class: 'help' }, t('namesHelp')),
    room.names.length === 0
      ? h('p', { class: 'hint' }, t('noNames'))
      : h(
          'ul',
          { class: 'rows' },
          room.names.map((entry) =>
            h(
              'li',
              { 'data-key': entry.full },
              h('span', { class: 'what' }, h('strong', {}, clean(entry.full)), room.members.some((member) => member.id === entry.id) &&
                  h('span', { class: 'small' }, t(isMachine(entry.id) ? 'leadsToMachine' : 'leadsToPc', { name: nameOf(room, entry.id) }))),
              // Short names such as mygame.alan come from Alan's owner, not from the room
              room.may.names &&
                entry.full === `${entry.name}.${room.name}.alan` &&
                button(t('remove'), () => void act({ do: 'set_name_entry', room: room.id, name: entry.name, device: null }, t('saved')), {
                  class: 'danger quiet',
                  'aria-label': t('deleteName', { name: clean(entry.name) }),
                }),
            ),
          ),
        ),
    room.may.names &&
      h(
        'div',
        { 'data-key': `new ${newName.round}` },
        form(
          add,
          h(
            'div',
            { class: 'line' },
            field(t('newName'), h('input', { id: 'newName', maxlength: 32, autocomplete: 'off', oninput: (event: Event) => (newName.name = (event.target as HTMLInputElement).value) })),
            field(
              t('leadsTo'),
              select('newNameTo', room.members.map((member) => ({ value: member.id, label: clean(member.name) })), newName.id, (id) => {
                newName.id = id
              }),
            ),
            submit(task, t('add')),
          ),
          problems(task),
        ),
      ),
  )
}

function rulesPart(room: Room) {
  const choice = (rule: 'invite' | 'remove' | 'names_by', label: string) => {
    const now = room.rules?.[rule]
    const options: { value: Who | ''; label: string }[] = [
      { value: 'owner', label: t('owner') },
      { value: 'admins', label: t('admins') },
    ]
    // The other two are changes to the member list, which only those who run the room can sign
    if (rule === 'invite') options.push({ value: 'members', label: t('members') })
    // A service that does not say what the rule is now
    if (!now) options.unshift({ value: '', label: t('chooseOne') })
    const key = `${rule} ${room.id}`
    return field(
      label,
      select(`rule-${rule}`, options, wished<Who | ''>(key, now ?? ''), (value) => value && void wish(key, value, { do: 'rules', room: room.id, [rule]: value })),
    )
  }
  return h(
    'section',
    { class: 'part' },
    h('h2', {}, t('rules')),
    choice('invite', t('mayInvite')),
    choice('remove', t('mayRemove')),
    choice('names_by', t('mayName')),
    renamePart(room),
  )
}

const rename = { task: new Task(), typed: '' }

function renamePart(room: Room) {
  const { task } = rename
  const save = () => {
    const slug = toSlug(rename.typed || room.name)
    if (!slug) return task.fail(t('roomNameBad'))
    void task.run(async () => {
      await ask({ do: 'rules', room: room.id, name: slug })
      rename.typed = ''
      toast(t('saved'))
    })
  }
  const input = h('input', { id: 'rename', maxlength: 32, autocomplete: 'off', value: room.name, oninput: (event: Event) => (rename.typed = (event.target as HTMLInputElement).value) })
  return h(
    'div',
    { 'data-key': `rename ${room.name}` },
    form(save, h('div', { class: 'line' }, field(t('roomName'), input), submit(task, t('save'))), problems(task)),
  )
}

const relay = { task: new Task(), url: null as string | null }

function relayPart() {
  const now = app.state!.relay_host ?? { on: false, url: '' }
  const { task } = relay
  const change = (on: boolean) => {
    const url = (relay.url ?? now.url).trim()
    if (on && !/^https?:\/\/[^\s/]+/.test(url)) return task.fail(t('relayBad'))
    void task.run(async () => {
      await ask({ do: 'relay_host', on, url })
    })
  }
  return h(
    'section',
    { class: 'part' },
    h('h2', {}, t('ownRelay')),
    h('p', { class: 'help' }, t('relayText')),
    h('p', { class: 'help' }, t('relayNeeds')),
    field(
      t('relayAddress'),
      h('input', { id: 'relay', type: 'url', autocomplete: 'off', placeholder: 'https://', value: now.url, disabled: now.on, oninput: (event: Event) => (relay.url = (event.target as HTMLInputElement).value) }),
      null,
      task.error,
    ),
    h('label', { class: 'inline' }, toggle({ id: 'relaySwitch', label: t('relaySwitch'), on: now.on, change }), t('relaySwitch')),
  )
}
