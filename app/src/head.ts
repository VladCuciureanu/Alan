import { app, connect, go, openDialog, people, wish, wished, closeDialog } from './app.ts'
import { createDialog, joinDialog } from './dialogs.ts'
import { clean, h, icon } from './dom.ts'
import { menuButton } from './menu.ts'
import type { Power } from './model.ts'
import { button, copy, icons } from './parts.ts'
import { explain, list, t } from './text/index.ts'

export function menuBar() {
  const power = app.state ? wished('power', app.state.power) : 'off'
  return h(
    'nav',
    { class: 'menuBar', 'data-key': 'menuBar', 'aria-label': t('menu') },
    menuButton(t('system'), t('system'), () => [
      app.state && { label: t(power === 'off' ? 'switchOn' : 'switchOff'), run: () => press(power), strong: true },
      'line',
      app.state && { label: `${t('settings')}…`, run: () => go({ at: 'settings' }) },
      app.admin && { label: `${t('administration')}…`, run: () => go({ at: 'admin' }) },
    ]),
    app.state &&
      menuButton(t('roomMenu'), t('roomMenu'), () => [
        { label: `${t('createRoom')}…`, run: createDialog },
        { label: `${t('joinRoom')}…`, run: () => joinDialog() },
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
  const look = problem && power !== 'on' ? 'problem' : power
  const { ip, name } = state?.me ?? {}

  return h(
    'header',
    { class: 'head', 'data-look': look, 'data-key': 'head' },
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
      ip && h('button', { type: 'button', class: 'address', title: t('copy'), 'aria-label': `${t('copyAddress', { name: clean(name ?? '') })}: ${ip}`, onclick: () => void copy(ip) }, ip),
      h('p', { class: 'me' }, name ? h('bdi', {}, clean(name)) : 'Alan'),
      h('div', { class: 'status', id: 'status', role: 'status' }, h('strong', {}, title), !problem && [' · ', h('span', { class: 'hint' }, hint)]),
    ),
    problem &&
      h(
        'div',
        { class: 'note', role: 'alert' },
        h('p', {}, h('strong', {}, t('problem')), ' ', explain(problem.code)),
        problem.message && h('details', {}, h('summary', {}, t('details')), h('p', { class: 'small' }, `${problem.code}: ${clean(problem.message)}`)),
        failure && button(t('tryAgain'), () => void connect(), { class: 'primary' }),
      ),
  )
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
      ? t('onNoRoom')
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
  openDialog({ title: () => t('pageHelp'), body: () => h('div', {}, h('p', {}, t('pageHelpText')), h('div', { class: 'actions' }, button(t('close'), closeDialog, { autofocus: true }))) })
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
        h('p', {}, t('aboutOff')),
        h(
          'dl',
          {},
          h('dt', {}, t('version')),
          h('dd', {}, app.version || t('none')),
          h('dt', {}, t('relayUsed')),
          h('dd', {}, relay ? `${clean(relay.host)}${relay.own ? ` (${t('relayOwn')})` : ''}` : t('none')),
        ),
        h('div', { class: 'actions' }, button(t('close'), closeDialog, { autofocus: true })),
      )
    },
  })
}
