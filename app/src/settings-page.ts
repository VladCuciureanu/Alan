import { app, ask, go, Task, toast, render, wish, wished } from './app.ts'
import { clean, h, icon } from './dom.ts'
import { button, copy, field, form, icons, pageHead, radios, select, submit, toggle } from './parts.ts'
import { language, languageNames, setLanguage, t } from './text/index.ts'

const LANGUAGE = 'language'
setLanguage(localStorage.getItem(LANGUAGE))

const isName = (name: string) => name.trim().length > 0 && [...name.trim()].length <= 32

/** `first`: nobody has chosen a name yet, and the one that the service has is only the computer's. */
export function nameForm(label: string, after: () => void, first = false) {
  const task = new Task()
  let name = first ? '' : (app.state?.me.name ?? '')
  const given = name
  const save = () => {
    if (!isName(name)) return task.fail(t('nameBad'))
    void task.run(async () => {
      await ask({ do: 'set_name', name: name.trim() })
      after()
    })
  }
  return () =>
    form(
      save,
      h(
        'div',
        { class: 'line' },
        field(
          t('yourName'),
          h('input', { id: 'myName', maxlength: 32, autocomplete: 'nickname', value: given, autofocus: first, oninput: (event: Event) => (name = (event.target as HTMLInputElement).value) }),
          t('nameHelp'),
          task.error,
        ),
        submit(task, label),
      ),
    )
}

export const languageChoice = () =>
  radios(
    'language',
    t('language'),
    Object.entries(languageNames).map(([value, label]) => ({ value, label: h('span', { lang: value }, label) })),
    language,
    (value) => {
      localStorage.setItem(LANGUAGE, value)
      setLanguage(value)
      render()
    },
  )

const ownAddress = (ip: string, me: string) => [
  h('code', {}, ip),
  button(icon(icons.copy), () => void copy(ip), { class: 'quiet round', 'aria-label': t('copyAddress', { name: me }) }),
]

let myName: (() => HTMLElement) | null = null

export function settingsPage() {
  const state = app.state!
  myName ??= nameForm(t('save'), () => toast(t('saved')))
  const rooms = [{ value: '', label: t('nowhere') }, ...state.rooms.map((room) => ({ value: room.id, label: clean(room.name) }))]
  return h(
    'div',
    { 'data-key': 'settings' },
    pageHead(t('settings'), () => {
      myName = null
      go({ at: 'rooms' })
    }),
    h('section', { class: 'part' }, languageChoice()),
    h('section', { class: 'part' }, myName()),
    h(
      'section',
      { class: 'part' },
      h('h2', {}, t('lanGames')),
      h(
        'label',
        { class: 'inline' },
        toggle({ id: 'findLan', label: t('findLan'), on: wished('lan', state.find_lan_games), change: (on) => void wish('lan', on, { do: 'find_lan_games', on }) }),
        t('findLan'),
      ),
      h('p', { class: 'help' }, t('findLanHelp')),
      field(
        t('lanRoom'),
        select('lanRoom', rooms, wished('lanRoom', state.lan_room ?? ''), (room) => void wish('lanRoom', room, { do: 'lan_room', room: room || null })),
      ),
    ),
    h(
      'section',
      { class: 'part' },
      h('h2', {}, t('about')),
      h('p', {}, t('aboutText')),
      h('p', {}, t('aboutOff')),
      h(
        'dl',
        {},
        h('dt', {}, t('version')),
        h('dd', {}, app.version),
        state.me.ip && [h('dt', {}, t('yourAddress')), h('dd', {}, ownAddress(state.me.ip, clean(state.me.name)))],
        h('dt', {}, t('relayUsed')),
        h('dd', {}, state.relay ? `${clean(state.relay.host)}${state.relay.own ? ` (${t('relayOwn')})` : ''}` : t('none')),
      ),
    ),
  )
}
