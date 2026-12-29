/** What the list and the room's settings both show of a member, and what can be done with it. */
import { act, app, ask, closeDialog, openDialog, openName, render, Task, toast, wish, wished } from './app.ts'
import { confirmDialog } from './dialogs.ts'
import { clean, h, icon, name } from './dom.ts'
import type { Items } from './menu.ts'
import type { Member, Room } from './model.ts'
import { button, copy, form, icons, problems, radios, submit } from './parts.ts'
import { t } from './text/index.ts'

/** A person or a computer; its color says how it is reached. */
export function memberIcon(member: Member) {
  const state = !member.online ? 'away' : member.path === 'relayed' ? 'relayed' : 'here'
  return h('span', { class: `kind ${state}`, title: t(member.machine ? 'machine' : 'person') }, icon(member.machine ? icons.machine : icons.person), h('span', { class: 'hidden' }, t(member.machine ? 'machine' : 'person')))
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

export function memberItems(room: Room, member: Member, open: boolean): Items {
  const may = rights(room, member)
  const pages = open ? room.names.filter((entry) => entry.id === member.id) : []
  return [
    ...pages.map((entry) => ({ label: t('openPage', { name: clean(entry.full) }), run: () => openName(entry.full, entry.https), strong: true })),
    { label: t('copyIp'), run: () => copy(member.ip) },
    'line',
    may.mark && { label: t('isMachine'), on: Boolean(member.machine), run: () => mark(room, member) },
    may.admin && { label: t('helpsRun'), on: wished(`admin ${member.id}`, member.admin), run: () => makeAdmin(room, member, !member.admin) },
    may.talk && { label: `${t('talksTo')}…`, run: () => onlyDialog(room, member) },
    may.remove && 'line',
    may.remove && { label: `${t('remove')}…`, run: () => removeDialog(room, member), danger: true },
  ]
}

export const mark = (room: Room, member: Member) => act({ do: 'set_machine', room: room.id, device: member.id, machine: !member.machine }, t('saved'))

export function makeAdmin(room: Room, member: Member, on: boolean) {
  const admins = room.members.filter((one) => (one.id === member.id ? on : one.admin)).map((one) => one.id)
  void wish(`admin ${member.id}`, on, { do: 'rules', room: room.id, admins })
}

export function removeDialog(room: Room, member: Member) {
  const who = clean(member.name)
  confirmDialog(t('removeTitle', { name: who }), t('removeText', { name: who, room: clean(room.name) }), t('remove'), async () => {
    await ask({ do: 'remove_member', room: room.id, device: member.id })
    toast(t('removed', { name: who }))
  })
}

export function onlyDialog(room: Room, member: Member) {
  const task = new Task()
  const chosen = new Set(member.only ?? [])
  let mode: 'all' | 'some' = member.only ? 'some' : 'all'
  const rest = room.members.filter((one) => one.id !== member.id)
  openDialog({
    title: () => t('onlyTitle', { name: clean(member.name) }),
    body: () =>
      form(
        () =>
          void task.run(async () => {
            await ask({ do: 'set_only', room: room.id, device: member.id, only: mode === 'all' ? null : [...chosen] })
            closeDialog()
            toast(t('saved'))
          }),
        radios('only', t('talksTo'), [{ value: 'all', label: t('onlyAll') }, { value: 'some', label: t('onlySome') }], mode, (value) => {
          mode = value
          render()
        }),
        mode === 'some' &&
          h(
            'div',
            { class: 'checks', 'data-key': 'checks' },
            rest.map((one) =>
              h(
                'label',
                { 'data-key': one.id },
                h('input', {
                  type: 'checkbox',
                  checked: chosen.has(one.id),
                  onchange: () => {
                    if (!chosen.delete(one.id)) chosen.add(one.id)
                    render()
                  },
                }),
                name(one.name),
              ),
            ),
          ),
        problems(task),
        h('div', { class: 'actions' }, submit(task, t('save')), button(t('cancel'), closeDialog)),
      ),
  })
}
