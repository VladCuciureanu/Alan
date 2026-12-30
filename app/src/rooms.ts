import { act, app, go, openName, people, machines, render, wish, wished } from './app.ts'
import { type Child, clean, dotted, h, icon, name } from './dom.ts'
import { address } from './games.ts'
import { mayCreate } from './desks.ts'
import { createDialog, hostDialog, inviteDialog } from './dialogs.ts'
import { joinDialog } from './join.ts'
import { memberDialog, memberIcon, memberItems } from './member.ts'
import { type Items, moreButton, openMenu } from './menu.ts'
import type { Member, Room } from './model.ts'
import { addButton, button, copy, hintText, icons } from './parts.ts'
import { deleteRoom, leaveRoom } from './room-page.ts'
import { t } from './text/index.ts'

const FOLDED = 'folded'
const folded = new Set<string>((localStorage.getItem(FOLDED) ?? '').split(' '))

function fold(room: string) {
  if (!folded.delete(room)) folded.add(room)
  localStorage.setItem(FOLDED, [...folded].join(' ').trim())
  render()
}

export function roomsPage(): Child {
  const { state } = app
  if (!state) return h('p', { class: 'empty hint' }, t('roomsLater'))
  if (state.rooms.length === 0) {
    return h(
      'section',
      { class: 'empty' },
      h('h1', { tabindex: -1 }, t('noRooms')),
      hintText(t('noRoomsText')),
      button([icon(icons.join), t('joinRoom')], () => joinDialog('joinRoom'), { class: 'tall primary' }),
      mayCreate() && button([icon(icons.plus), t('createRoom')], () => createDialog(), { class: 'tall' }),
    )
  }
  return [h('h1', { class: 'hidden', tabindex: -1 }, t('rooms')), state.rooms.map(roomSection)]
}

const isOn = (room: Room) => wished(`room ${room.id}`, room.on)
const switchRoom = (room: Room, on: boolean) => void wish(`room ${room.id}`, on, { do: 'switch_room', room: room.id, on })

function roomItems(room: Room): Items {
  const on = isOn(room)
  const usable = on && !room.dead
  return [
    usable && room.may.invite && { label: `${t('inviteFriend')}…`, run: () => inviteDialog(room), strong: true },
    usable && app.state!.power === 'on' && { label: `${t('hostGame')}…`, run: () => hostDialog(room) },
    'line',
    { label: `${t('roomSettings')}…`, run: () => go({ at: 'room', id: room.id }) },
    !room.dead && { label: t(on ? 'roomOffAct' : 'roomOn'), run: () => switchRoom(room, !on) },
    'line',
    room.role === 'owner' ? { label: `${t('deleteRoom')}…`, run: () => deleteRoom(room), danger: true } : { label: `${t('leave')}…`, run: () => leaveRoom(room), danger: true },
  ]
}

function roomSection(room: Room) {
  const title = clean(room.name)
  const on = isOn(room)
  const open = on && !room.dead && app.state!.power === 'on'
  const shut = folded.has(room.id)
  const friends = people(room)
  // This device counts too: a room may hold nothing but the user's own
  const all = friends.length + 1
  const here = friends.filter((one) => one.online).length + 1
  const count = !on || room.dead ? t(room.dead ? 'asleep' : 'switchedOff') : open ? `${here}/${all}` : String(all)
  const spoken = !on || room.dead ? count : open ? t('peopleHere', { n: here, all }) : t('peopleCount', { n: all })
  const items = () => roomItems(room)
  const body = `body-${room.id}`
  return h(
    'section',
    { class: 'room', 'data-key': room.id, 'data-open': String(open), 'aria-label': title, oncontextmenu: (event: MouseEvent) => openMenu(event, title, items()) },
    h(
      'header',
      {},
      h(
        'h2',
        {},
        h('button', { type: 'button', class: 'fold', title: spoken, 'aria-expanded': String(!shut), 'aria-controls': body, onclick: () => fold(room.id) }, icon(icons.fold), h('span', { class: 'lamp' }), h('span', { class: 'name' }, title)),
      ),
      h('span', { class: 'count' }, h('span', { 'aria-hidden': 'true' }, count), h('span', { class: 'hidden' }, spoken)),
      moreButton(title, items),
    ),
    h('div', { class: 'body', id: body, hidden: shut }, !shut && content(room, on, open, friends)),
  )
}

function content(room: Room, on: boolean, open: boolean, friends: Member[]): Child {
  if (room.dead) return hintText(t('roomDead'))
  if (!on) return [hintText(t('roomOff')), button(t('roomOn'), () => switchRoom(room, true))]
  const servers = machines(room)
  // The user appears only as the host of something
  const hosts = room.members.filter((one) => one.id === app.state!.me.id && things(room, one, open).length > 0)
  return [
    group(room, t('machines'), [...hosts.filter((one) => one.machine), ...servers], open),
    group(room, t('people'), [...hosts.filter((one) => !one.machine), ...friends], open),
    friends.length === 0 && servers.length === 0 && hintText(t('onlyYou')),
    room.may.invite && addButton(t('inviteFriend'), () => inviteDialog(room)),
  ]
}

function group(room: Room, title: string, members: Member[], open: boolean) {
  if (members.length === 0) return null
  const me = app.state!.me.id
  const rank = (one: Member) => (one.id === me ? 0 : one.online ? 1 : 2)
  const sorted = [...members].sort((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name))
  const id = `${title}-${room.id}`
  return h('div', { class: 'group', 'data-key': title }, h('h3', { id, class: 'hidden' }, title), h('ul', { 'aria-labelledby': id }, sorted.map((one) => memberRow(room, one, open))))
}

function memberRow(room: Room, member: Member, open: boolean) {
  const who = clean(member.name)
  const mine = member.id === app.state!.me.id
  const relayed = member.path === 'relayed'
  const pages = room.sites.filter((site) => site.device === member.id)
  const visit = () => (pages[0] && open ? void openName(pages[0].full, pages[0].https) : memberDialog(room, member))
  const items = () => memberItems(room, member, open)
  return h(
    'li',
    { 'data-key': member.id, class: member.online ? 'member here' : 'member', oncontextmenu: (event: MouseEvent) => openMenu(event, who, items()) },
    h(
      'div',
      {
        class: 'row',
        ondblclick: (event: MouseEvent) => !(event.target as Element).closest('button') && visit(),
      },
      memberIcon(member),
      h('span', { class: 'name', title: who }, name(member.name), mine && ` (${t('you')})`),
      h('span', { class: 'hidden' }, t(member.online ? 'onlineNow' : 'offline')),
      member.path !== 'none' &&
        h(
          'span',
          { class: relayed ? 'path relayed' : 'path', title: t(relayed ? 'relayedHelp' : 'directHelp') },
          relayed ? [icon(icons.detour), h('span', { class: 'word' }, t('relayed'))] : h('span', { class: 'hidden' }, t('direct')),
          member.rtt_ms != null && ` ${Math.round(member.rtt_ms)} ms`,
        ),
      h('span', { class: 'ip' }, member.ip),
      moreButton(who, items),
    ),
    things(room, member, open),
  )
}

/** What a member offers: pages with a name, and games with an address. */
function things(room: Room, member: Member, open: boolean) {
  const mine = member.id === app.state!.me.id
  const pages = room.sites.filter((site) => site.device === member.id)
  const WEB = [80, 443]
  const games = room.hosted.filter((game) => game.by === member.id && !(pages.length > 0 && game.ports[0] && WEB.includes(game.ports[0].port)))
  return [
    ...pages.map((entry) =>
      h(
        'div',
        {
          class: 'thing',
          'data-key': `site ${entry.id}`,
          oncontextmenu: (event: MouseEvent) =>
            openMenu(event, clean(entry.full), [
              open && { label: t('openPage', { name: clean(entry.full) }), run: () => openName(entry.full, entry.https), strong: true },
              { label: t('copyLink'), run: () => copy(`${entry.https ? 'https' : 'http'}://${entry.full}/`) },
            ]),
        },
        h('button', { type: 'button', class: 'link', disabled: !open, 'aria-label': t('openName', { name: clean(entry.full) }), onclick: () => void openName(entry.full, entry.https) }, h('span', {}, dotted(clean(entry.full))), icon(icons.out)),
      ),
    ),
    ...games.map((game) => {
      const label = clean(game.label)
      const where = address(member.ip, game.ports)
      const stop = () => void act({ do: 'unhost', game: game.id }, t('stopped', { game: label }))
      return h(
        'div',
        {
          class: 'thing',
          'data-key': `game ${game.id}`,
          oncontextmenu: (event: MouseEvent) =>
            openMenu(event, label, [{ label: t('copyThis', { text: where }), run: () => copy(where), strong: true }, mine && { label: t('stopHosting', { game: label }), run: stop }]),
        },
        h('strong', {}, h('bdi', {}, label)),
        h('button', { type: 'button', class: 'link', title: t('copy'), 'aria-label': `${t('copyAddress', { name: label })}: ${where}`, onclick: () => void copy(where) }, where, icon(icons.copy)),
        mine && button(t('stop'), stop, { class: 'link', 'aria-label': t('stopHosting', { game: label }) }),
      )
    }),
  ]
}
