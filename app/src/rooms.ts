import { act, app, go, nameOf, openName, others, render, wished } from './app.ts'
import { type Child, clean, h, icon, name } from './dom.ts'
import { address } from './games.ts'
import { createDialog, hostDialog, inviteDialog, joinDialog } from './dialogs.ts'
import type { Member, Room } from './model.ts'
import { button, copy, icons, toggle } from './parts.ts'
import { t } from './text/index.ts'
import { switchRoom } from './wall.ts'

const AT_FIRST = 12
const unfolded = new Set<string>()

export function roomsPage(): Child {
  const { state } = app
  if (!state) return h('p', { class: 'empty' }, t('roomsLater'))
  if (state.rooms.length === 0) {
    return h(
      'section',
      { class: 'empty' },
      h('h1', { tabindex: -1 }, t('noRooms')),
      h('p', {}, t('noRoomsText')),
      h('div', { class: 'actions' }, button(t('pasteInvite'), () => joinDialog(), { class: 'primary' }), button(t('createRoom'), createDialog)),
    )
  }
  return [
    h('h1', { class: 'hidden', tabindex: -1 }, t('rooms')),
    state.rooms.map(roomSection),
    h(
      'div',
      { class: 'actions more', 'data-key': 'more' },
      button([icon(icons.plus), t('pasteInvite')], () => joinDialog(), { class: 'quiet' }),
      button([icon(icons.plus), t('createRoom')], createDialog, { class: 'quiet' }),
    ),
  ]
}

function roomSection(room: Room) {
  const on = wished(`room ${room.id}`, room.on)
  const open = on && !room.dead && app.state!.power === 'on'
  const rest = others(room)
  const here = rest.filter((member) => member.online)
  // This device counts too: a room may hold nothing but the user's own
  const all = rest.length + 1
  const count = rest.length === 0 ? t('justYou') : open ? t('membersHere', { n: here.length + 1, all }) : t('memberCount', { n: all })
  return h(
    'section',
    { class: 'room', 'data-key': room.id, 'data-open': String(open), 'aria-label': clean(room.name) },
    h(
      'header',
      {},
      h('h2', { class: 'plate' }, clean(room.name)),
      h('span', { class: 'count' }, count),
      button(icon(icons.gear), () => go({ at: 'room', id: room.id }), { class: 'quiet round', 'aria-label': t('settingsOf', { room: clean(room.name) }), title: t('roomSettings') }),
      !room.dead &&
        toggle({ id: `room-${room.id}`, label: t('roomSwitch', { room: clean(room.name) }), on, change: (value) => void switchRoom(room.id, value) }),
    ),
    room.dead ? h('p', { class: 'hint' }, t('roomDead')) : !on ? h('p', { class: 'hint' }, t('roomOff')) : [
      games(room, open),
      open ? people(room, here, rest) : rest.length > 0 && absent(rest, t('otherMembers', { n: rest.length })),
      rest.length === 0 && h('p', { class: 'hint' }, t('onlyYou')),
      h(
        'div',
        { class: 'actions' },
        room.may.invite && button(t('inviteFriend'), () => inviteDialog(room), { class: open && here.length === 0 ? 'primary' : '' }),
        open && button(t('hostGame'), () => hostDialog(room)),
      ),
    ],
  )
}

function games(room: Room, open: boolean) {
  if (room.names.length + room.hosted.length === 0) return null
  const me = app.state!.me.id
  const list = h(
    'ul',
    { class: 'games', 'aria-label': t('games') },
    room.names.map((entry) =>
      h(
        'li',
        { 'data-key': `name ${entry.full}` },
        h('span', { class: 'what' }, h('strong', {}, clean(entry.name)), h('span', { class: 'small' }, clean(entry.full))),
        button([t('open'), icon(icons.out)], () => void openName(entry.full, entry.https), {
          class: open ? 'open' : '',
          disabled: !open,
          'aria-label': t('openName', { name: clean(entry.name) }),
        }),
      ),
    ),
    room.hosted.map((game) => {
      const own = game.by === me
      const label = clean(game.label)
      const host = room.members.find((member) => member.id === game.by)
      const where = address(host?.ip ?? (own ? app.state!.me.ip : null) ?? '?', game.ports)
      return h(
        'li',
        { 'data-key': `game ${game.by} ${game.label}` },
        h(
          'span',
          { class: 'what' },
          h('strong', {}, h('bdi', {}, label)),
          h('span', { class: 'small' }, own ? t('hostedByYou') : t('hostedBy', { name: nameOf(room, game.by) }), ' · ', h('code', { 'aria-label': `${t('joinAt')} ${where}` }, where)),
        ),
        button(icon(icons.copy), () => void copy(where), { class: 'quiet round', 'aria-label': t('copyAddress', { name: label }), title: t('copy') }),
        own && button(t('stop'), () => void act({ do: 'unhost', label: game.label }, t('stopped', { game: label })), { 'aria-label': t('stopHosting', { game: label }) }),
      )
    }),
  )
  // The service cannot see whether a browser asks a name server of its own
  const help = room.names.length > 0 && h('details', { class: 'away' }, h('summary', {}, t('pageHelp')), h('p', { class: 'hint' }, t('pageHelpText')))
  return [list, help]
}

function people(room: Room, here: Member[], rest: Member[]) {
  const all = unfolded.has(room.id)
  const shown = all ? here : here.slice(0, AT_FIRST)
  const away = rest.filter((member) => !member.online)
  return [
    here.length > 0 && h('ul', { class: 'people', 'aria-label': t('people') }, shown.map(person)),
    here.length > AT_FIRST &&
      button(all ? t('showFewer') : t('showAll', { n: here.length }), () => {
        if (!unfolded.delete(room.id)) unfolded.add(room.id)
        render()
      }, { class: 'quiet fold', 'aria-expanded': String(all) }),
    away.length > 0 && absent(away, t('notHere', { n: away.length })),
  ]
}

function person(member: Member) {
  const relayed = member.path === 'relayed'
  return h(
    'li',
    { 'data-key': member.id },
    h('span', { class: 'lamp' }),
    h('span', { class: 'name' }, name(member.name)),
    h('span', { class: 'hidden' }, t('onlineNow')),
    member.path !== 'none' &&
      h(
        'span',
        { class: relayed ? 'path relayed' : 'path', title: t(relayed ? 'relayedHelp' : 'directHelp') },
        icon(relayed ? icons.relayed : icons.direct),
        t(relayed ? 'relayed' : 'direct'),
        member.rtt_ms != null && h('span', { class: 'ms' }, `${Math.round(member.rtt_ms)} ms`),
      ),
  )
}

const absent = (members: Member[], title: string) =>
  h(
    'details',
    { class: 'away' },
    h('summary', {}, title),
    h('ul', { class: 'people' }, members.map((member) => h('li', { 'data-key': member.id }, h('span', { class: 'lamp out' }), h('span', { class: 'name' }, name(member.name))))),
  )
