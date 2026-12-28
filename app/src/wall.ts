import { app, connect, go, others, wish, wished } from './app.ts'
import { clean, h, icon } from './dom.ts'
import type { Power } from './model.ts'
import { icons } from './parts.ts'
import { explain, list, t } from './text/index.ts'

/** The wall with the switch: always there, and the first thing to look at. */
export function wall() {
  const { state, failure } = app
  const power = state ? wished('power', state.power) : 'off'
  const problem = failure ?? (power === 'starting' || power === 'stopping' ? null : state?.problem)
  const waking = !state && !failure
  const [title, hint] = waking ? [t('waking'), t('wakingHint')] : status(power)
  const look = problem && power !== 'on' ? 'problem' : power

  return h(
    'aside',
    { class: 'wall', 'data-look': look, 'data-key': 'wall', 'aria-label': t('power') },
    h('div', { class: 'light' }),
    h(
      'div',
      { class: 'middle' },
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
          onclick: () => press(power),
        },
        h('span', { class: 'ring' }),
        h('span', { class: 'cap' }, h('span', { class: 'sheen' }), icon(icons.power), h('span', { class: 'glow' }, icon(icons.power))),
      ),
      h(
        'div',
        { class: 'status', id: 'status', role: 'status' },
        h('p', { class: 'title' }, title),
        !problem && h('p', { class: 'hint' }, hint),
        problem &&
          h(
            'div',
            { class: 'note' },
            h('p', {}, h('strong', {}, t('problem')), ' ', explain(problem.code)),
            problem.message &&
              h('details', {}, h('summary', {}, t('details')), h('p', { class: 'small' }, `${problem.code}: ${clean(problem.message)}`)),
          ),
      ),
      failure && h('button', { type: 'button', class: 'primary', onclick: () => void connect() }, t('tryAgain')),
    ),
    h(
      'nav',
      { class: 'dado' },
      h('span', { class: 'me' }, state?.me.name ? h('bdi', {}, clean(state.me.name)) : 'Alan'),
      app.admin && tab('admin', t('administration')),
      state && tab('settings', t('settings')),
    ),
  )
}

function tab(at: 'admin' | 'settings', label: string) {
  const here = app.page.at === at
  return h('button', { type: 'button', 'aria-pressed': String(here), onclick: () => go({ at: here ? 'rooms' : at }) }, label)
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
  const here = new Map(
    rooms.flatMap((room) => others(room).flatMap((member) => (member.online ? [[member.id, clean(member.name)]] : []))) as [string, string][],
  )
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

export const switchRoom = (id: string, on: boolean) => wish(`room ${id}`, on, { do: 'switch_room', room: id, on })
