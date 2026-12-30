import { iconColors } from './look.ts'
import { backend } from './backend.ts'
import { app, connect, go, openDialog, people, wish, wished, closeDialog } from './app.ts'
import { deskName, mayCreate, ownDesks } from './desks.ts'
import { createDialog, hostDialog, hostRooms } from './dialogs.ts'
import { type Child, clean, h, icon } from './dom.ts'
import { joinDialog } from './join.ts'
import { menuButton, openMenu } from './menu.ts'
import type { Power } from './model.ts'
import { actions, button, copy, icons, logo } from './parts.ts'
import { explain, list, t } from './text/index.ts'
import { updateOffer } from './update.ts'

/** Alan's name, which moves the window, and the menus. `instead`: what the first start has in their place. */
export function casing(instead?: Child) {
  const move = (event: PointerEvent) => event.button === 0 && !(event.target as Element).closest('button') && void backend.titleBar('drag')
  const control = (act: 'minimize' | 'close', label: string) => h('button', { type: 'button', 'aria-label': label, title: label, onclick: () => void backend.titleBar(act) }, icon(icons[act]))
  return h(
    'header',
    { class: 'casing', 'data-key': 'casing', onpointerdown: move },
    h('div', { class: 'mark' }, instead ?? [logo(), h('span', { class: 'wordmark' }, 'Alan')], h('span', { class: 'controls' }, control('minimize', t('minimize')), control('close', t('closeAlan')))),
    !instead && menuBar(),
  )
}

/** What the whole window shows: gray while it is off, its color while it is on. */
export const powerNow = () => (app.state && !app.failure ? wished('power', app.state.power) : 'off')

function menuBar() {
  const power = app.state ? wished('power', app.state.power) : 'off'
  return h(
    'nav',
    { class: 'menuBar', 'data-key': 'menuBar', 'aria-label': t('menu') },
    menuButton(t('system'), t('system'), () => [
      app.state && { label: t(power === 'off' ? 'switchOn' : 'switchOff'), run: () => press(power), strong: true },
      'line',
      app.state && { label: `${t('settings')}…`, run: () => go({ at: 'settings' }) },
      // Its name only where there are several
      ...ownDesks().map((desk, _, { length }) => ({ label: `${length > 1 ? t('frontDeskOf', { name: deskName(desk) }) : t('frontDesk')}…`, run: () => go({ at: 'desk', id: desk.id }) })),
      'line',
      { label: t('quit'), run: quit },
    ]),
    app.state &&
      menuButton(t('roomMenu'), t('roomMenu'), () => [
        { label: `${t('joinRoom')}…`, run: () => joinDialog('joinRoom') },
        mayCreate() && { label: `${t('createRoom')}…`, run: () => createDialog() },
        'line',
        power === 'on' && hostRooms().length > 0 && { label: `${t('hostGame')}…`, run: () => hostDialog() },
      ]),
    menuButton(t('help'), t('help'), () => [
      { label: t('pageHelp'), run: pageHelp },
      { label: t('aboutAlan'), run: about },
    ]),
  )
}

/** The power button, this device's address and name, and what is going on. */
export function head() {
  const { state, failure } = app
  const power = state ? wished('power', state.power) : 'off'
  const problem = failure ?? (power === 'starting' || power === 'stopping' ? null : state?.problem)
  const waking = !state && !failure
  const [title, hint] = waking ? [t('waking'), t('wakingHint')] : status(power)
  const offer = problem && updateOffer(problem.code)
  const look = problem && power !== 'on' ? 'problem' : power
  const { ip, name } = state?.me ?? {}

  return h(
    'section',
    { class: 'head', 'data-look': look, 'data-key': 'head', 'aria-label': t('thisPc') },
    h(
      'button',
      {
        type: 'button',
        id: 'power',
        class: 'power',
        role: 'switch',
        'aria-checked': power === 'on' || power === 'starting' ? 'true' : 'false',
        'aria-label': t('power'),
        'aria-describedby': 'status',
        'aria-disabled': (waking || power === 'stopping') && 'true',
        title: t(power === 'off' ? 'switchOn' : 'switchOff'),
        onclick: () => press(power),
      },
      h('span', { class: 'lit' }),
      icon(icons.power),
    ),
    h(
      'div',
      { class: 'self' },
      ip && h('button', { type: 'button', class: 'address', title: t('copy'), 'aria-label': `${t('copyAddress', { name: clean(name ?? '') })}: ${ip}`, onclick: () => void copy(ip), oncontextmenu: (event: MouseEvent) => openMenu(event, ip, [{ label: t('copyThis', { text: ip }), run: () => copy(ip), strong: true }]) }, ip, icon(icons.copy)),
      h(
        'div',
        { class: 'status' },
        h('strong', { class: 'me' }, name ? h('bdi', {}, clean(name)) : 'Alan'),
        ' · ',
        // The button's light says that it is on; what is new is who is here
        h('span', { id: 'status', role: 'status' }, (problem || title !== hint) && h('span', { class: power === 'on' && !problem && 'hidden' }, title, !problem && (title.endsWith('…') ? ' ' : '. ')), !problem && hint),
      ),
    ),
    problem &&
      h(
        'div',
        { class: 'note', role: 'alert' },
        icon(icons.warning),
        h('p', {}, h('strong', { class: 'hidden' }, t('problem'), ' '), offer ? offer.text : explain(problem.code)),
        problem.message && h('details', {}, h('summary', {}, t('details')), h('p', { class: 'small' }, `${problem.code}: ${clean(problem.message)}`)),
        offer && offer.button,
        failure && button(t('tryAgain'), () => void connect(), { class: 'primary' }),
      ),
  )
}

const quit = () => void backend.titleBar('quit')

/** The same switch in the menu next to the clock. */
export const pressPower = () => press(app.state ? wished('power', app.state.power) : 'off')

let told = ''
/** The menu next to the clock speaks the language of the window and knows whether Alan is on. The icons have its color. */
export function tellTray() {
  const power = powerNow()
  const texts = {
    tip: `Alan: ${t(power)}`,
    open: t('openAlan'),
    power: app.state && !app.failure && power !== 'stopping' ? t(power === 'off' ? 'switchOn' : 'switchOff') : null,
    quit: t('quit'),
    on: power === 'on',
    colors: iconColors(),
  }
  if (told === JSON.stringify(texts)) return
  told = JSON.stringify(texts)
  void backend.tray(texts)
}

const EXPLAINED = 'explained-closing'
/** The window goes, Alan stays. The first time he says so, unless he would talk over something else. */
export function closing() {
  const hide = () => void backend.titleBar('hide')
  if (app.dialog || localStorage.getItem(EXPLAINED)) return hide()
  const done = (act: () => void) => () => {
    localStorage.setItem(EXPLAINED, 'yes')
    closeDialog()
    act()
  }
  openDialog({
    title: () => t('closingTitle'),
    body: () => h('div', {}, h('p', {}, t('closingText')), h('p', {}, t('closingQuit')), actions(button(t('closingOk'), done(hide), { class: 'primary', autofocus: true }), button(t('quit'), done(quit)))),
  })
}

function press(power: Power) {
  if (app.failure) return void connect()
  if (!app.state || power === 'stopping') return
  const on = power === 'off'
  void wish('power', on ? 'starting' : 'stopping', { do: on ? 'on' : 'off' })
}

function status(power: Power): [string, string] {
  if (power !== 'on') return [t(power), t(`${power}Hint`)]
  const rooms = app.state!.rooms.filter((room) => !room.dead)
  // Machines are always there; the news is which friends are
  const here = new Map(rooms.flatMap((room) => people(room).flatMap((one) => (one.online ? [[one.id, clean(one.name)] as const] : []))))
  const names = [...here.values()]
  const hint =
    rooms.length === 0
      ? t('on')
      : !rooms.some((room) => room.on)
        ? t('onAllOff')
        : names.length === 0
          ? t('onAlone')
          : names.length <= 2
            ? t(names.length === 1 ? 'here' : 'hereTwo', { names: list(names) })
            : t('hereMany', { n: names.length })
  return [t('on'), hint]
}

/** The service cannot see whether a browser asks a name server of its own. */
function pageHelp() {
  openDialog({ title: () => t('pageHelp'), body: () => h('div', {}, h('p', {}, t('pageHelpText')), actions(button(t('close'), closeDialog, { autofocus: true }))) })
}

function about() {
  openDialog({
    title: () => t('aboutAlan'),
    body: () => {
      const relay = app.state?.relay
      return h(
        'div',
        {},
        h('p', {}, t('aboutText')),
        h(
          'dl',
          {},
          h('dt', {}, t('version')),
          h('dd', {}, app.version || t('none')),
          h('dt', {}, t('relayUsed')),
          h('dd', {}, relay ? `${clean(relay.host)}${relay.own ? ` (${t('relayOwn')})` : ''}` : t('none')),
        ),
        actions(button(t('close'), closeDialog, { autofocus: true })),
      )
    },
  })
}
