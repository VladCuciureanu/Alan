import { act, app, asFailure, ask, go, isMachine, nameOf, roomOf, Task, toast, wish, wished } from './app.ts'
import { type Child, clean, dotted, h, name } from './dom.ts'
import { confirmDialog, inviteDialog, nameDialog } from './dialogs.ts'
import { toSlug } from './games.ts'
import { memberIcon, memberItems, rights } from './member.ts'
import { entry } from './menu.ts'
import type { Invite, Member, Room, Who } from './model.ts'
import { addButton, button, copy, field, form, hintText, pageHead, part, problems, select, submit, textInput } from './parts.ts'
import { shortDate, t } from './text/index.ts'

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
    pageHead(t('settingsOf', { room: title }), backToRooms),
    membersPart(room, t('people'), room.members.filter((one) => !one.machine), true),
    membersPart(room, t('machines'), room.members.filter((one) => one.machine), false),
    room.invites && room.invites.length > 0 && invitesPart(room, room.invites),
    (room.may.names || room.sites.length > 0) && sitesPart(room),
    room.may.rules && rulesPart(room),
    part(
      t('thisRoom'),
      room.may.rules && renamePart(room),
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
  return part(title,
    h('ul', { class: 'rows' }, members.map((member) => memberEntry(room, member))),
    last && room.may.invite && addButton(t('inviteFriend'), () => inviteDialog(room)),
  )
}

function memberEntry(room: Room, member: Member) {
  const may = rights(room, member)
  const facts = [member.ip, may.owns ? t('roleOwner') : member.admin && t('roleAdmin'), member.only && t('limited', { n: member.only.length })]
  return entry(member.id, clean(member.name), memberIcon(member), [name(member.name), may.mine && ` (${t('you')})`], facts.filter(Boolean).join(' · '), () => memberItems(room, member, false))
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
  const line = (invite: Invite) => {
    const label = invite.label ? clean(invite.label) : t('forAnyone')
    const until = t('goodUntil', { date: shortDate(new Date(invite.expires * 1000)) })
    const ask = () => confirmDialog(t('withdrawTitle', { name: label }), t(runs ? 'withdrawText' : 'withdrawTextMember'), t('withdraw'), () => withdraw(invite))
    return entry(invite.invite, label, null, h('bdi', {}, label), [until, !invite.mine && ` · ${t('notMine')}`], () => [(invite.mine || runs) && { label: `${t('withdraw')}…`, run: ask, danger: true }])
  }
  return part(t('invites'), h('ul', { class: 'rows' }, [...invites].sort((a, b) => a.expires - b.expires).map(line)))
}

/** At once, because it can be taken back. */
async function removeSite(room: Room, { id, name, full, device, short }: Room['sites'][number]) {
  const undo = () => act({ do: 'set_site', room: room.id, name, device, short })
  if (await act({ do: 'remove_site', room: room.id, site: id })) toast(t('nameRemoved', { name: clean(full) }), false, { undo })
}

function sitesPart(room: Room) {
  const add = async (name: string, device: string, short: boolean) => {
    await ask({ do: 'set_site', room: room.id, name, device, short })
  }
  const line = (site: Room['sites'][number]) => {
    const full = clean(site.full)
    const leads = room.members.some((member) => member.id === site.device) && t(isMachine(site.device) ? 'leadsToMachine' : 'leadsToPc', { name: nameOf(room, site.device) })
    return entry(site.id, full, null, dotted(full), leads, () => [
      { label: t('copyLink'), run: () => copy(`${site.https ? 'https' : 'http'}://${site.full}/`) },
      room.may.names && 'line',
      room.may.names && { label: t('remove'), run: () => removeSite(room, site), danger: true },
    ])
  }
  const members = room.members.map((member) => ({ value: member.id, label: clean(member.name) }))
  return part(
    t('names'),
    room.sites.length === 0 ? hintText(t('noNames', { room: clean(room.name) })) : h('ul', { class: 'rows' }, room.sites.map(line)),
    room.may.names && addButton(t('addName'), () => nameDialog(`.${clean(room.name)}.alan`, members, app.state!.me.id, add)),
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
  return part(t('rules'),
    choice('invite', t('mayInvite')),
    choice('remove', t('mayRemove')),
    choice('names_by', t('mayName')),
  )
}

/** What was typed belongs to one room only. */
let rename = { room: '', task: new Task(), typed: '' }

function renamePart(room: Room) {
  if (rename.room !== room.id) rename = { room: room.id, task: new Task(), typed: '' }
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
  const input = textInput('rename', (value) => (rename.typed = value), { maxlength: 32, value: rename.typed || room.name })
  return h(
    'div',
    { 'data-key': `rename ${room.name}` },
    form(save, h('div', { class: 'line' }, field(t('roomName'), input), submit(task, t('rename'))), problems(task)),
  )
}
