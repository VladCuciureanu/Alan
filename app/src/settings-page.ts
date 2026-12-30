import { choose, COLORS, look, type Look, MODES, STYLES } from './look.ts'
import { act, app, ask, go, Task, toast, render, wish, wished } from './app.ts'
import { clean, dotted, h, name } from './dom.ts'
import { confirmDialog } from './dialogs.ts'
import { deskName, deskOf } from './desks.ts'
import { joinDialog } from './join.ts'
import { entry } from './menu.ts'
import type { Desk } from './model.ts'
import { addButton, field, foldedPart, form, helpText, hintText, pageHead, part, radios, select, textInput, toggle } from './parts.ts'
import { language, languageNames, setLanguage, t } from './text/index.ts'

const LANGUAGE = 'language'
setLanguage(localStorage.getItem(LANGUAGE))

export const isName = (name: string) => name.trim().length > 0 && [...name.trim()].length <= 32

export function nameForm(after: () => void) {
  const task = new Task()
  let name = app.state?.me.name ?? ''
  const save = () => {
    if (!isName(name)) return task.fail(t('nameBad'))
    if (name.trim() === app.state?.me.name) return task.fail(null)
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
          textInput('myName', (value) => (name = value), { maxlength: 32, autocomplete: 'nickname', value: name, onchange: save }),
          null,
          task.error,
        ),
      ),
    )
}

export function changeLanguage(value: string) {
  localStorage.setItem(LANGUAGE, value)
  setLanguage(value)
  render()
}

export const languageChoice = () =>
  radios(
    'language',
    t('language'),
    Object.entries(languageNames).map(([value, label]) => ({ value, label: h('span', { lang: value }, label) })),
    language,
    changeLanguage,
  )

function lookPart() {
  const set = <K extends keyof Look>(name: K) => (value: Look[K]) => {
    choose(name, value)
    render()
  }
  const styles = { classic: t('styleClassic'), shell: t('styleShell'), display: t('styleDisplay') }
  const colors = { system: t('colorSystem'), blue: t('colorBlue'), pine: t('colorPine'), plum: t('colorPlum'), cherry: t('colorCherry'), copper: t('colorCopper'), graphite: t('colorGraphite') }
  const modes = { system: t('modeSystem'), light: t('modeLight'), dark: t('modeDark') }
  const mini = (style: string) => h('span', { class: 'mini', 'data-mini': style, 'aria-hidden': 'true' }, h('span', { class: 'top' }, h('i'), h('b')), h('span', { class: 'rows' }, h('i'), h('i'), h('i')))
  return part(t('look'),
    h('div', { class: 'styles' }, radios('style', t('style'), STYLES.map((value) => ({ value, label: [mini(value), styles[value]] })), look.style, set('style'))),
    h('div', { class: 'swatches' }, radios('color', t('color'), COLORS.map((value) => ({ value, label: h('span', { class: 'swatch', 'data-color': value, title: colors[value] }, h('span', { class: 'hidden' }, colors[value])) })), look.color, set('color')), h('p', { class: 'small', 'aria-hidden': 'true' }, colors[look.color])),
    h('div', { class: 'across' }, radios('mode', t('mode'), MODES.map((value) => ({ value, label: modes[value] })), look.mode, set('mode'))),
  )
}

const relay = { task: new Task(), url: null as string | null }

/** For everybody who owns a room: it serves all of them. */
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
  return foldedPart(
    t('advanced'),
    h('h3', {}, t('ownRelay')),
    helpText(t('relayText')),
    field(
      t('relayAddress'),
      textInput('relay', (value) => (relay.url = value), { type: 'url', placeholder: 'https://', value: now.url, disabled: now.on }),
      null,
      task.error,
    ),
    h('label', { class: 'inline' }, toggle({ id: 'relaySwitch', label: t('relaySwitch'), on: now.on, change }), t('relaySwitch')),
  )
}

function desksPart(desks: Desk[]) {
  const line = (desk: Desk) => {
    const who = deskName(desk)
    const remove = () =>
      confirmDialog(t('forgetTitle', { name: who }), t('forgetText'), t('remove'), async () => {
        await ask({ do: 'forget_desk', desk: desk.id })
        toast(t('nameRemoved', { name: who }))
      })
    const facts = [desk.name && [dotted(clean(desk.address)), ' · '], clean(desk.words), desk.owner && ` · ${t('yourDesk')}`]
    return entry(desk.id, who, null, desk.name ? name(desk.name) : dotted(who), facts, () => [
      desk.owner && { label: `${t('manage')}…`, run: () => deskOf(desk.id) && go({ at: 'desk', id: desk.id }), strong: true },
      'line',
      { label: `${t('remove')}…`, run: remove, danger: true },
    ])
  }
  return part(
    t('frontDesks'),
    desks.length === 0 ? hintText(t('noDesks')) : h('ul', { class: 'rows' }, desks.map(line)),
    addButton(t('addDesk'), () => joinDialog('addDesk')),
  )
}

let myName: (() => HTMLElement) | null = null

export function settingsPage() {
  const state = app.state!
  myName ??= nameForm(() => toast(t('saved')))
  const rooms = [{ value: '', label: t('lanOff') }, ...state.rooms.map((room) => ({ value: room.id, label: clean(room.name) }))]
  return h(
    'div',
    { 'data-key': 'settings' },
    pageHead(t('settings'), () => {
      myName = null
      go({ at: 'rooms' })
    }),
    part(
      t('general'),
      myName(),
      h('div', { class: 'across' }, languageChoice()),
      field(t('lanIn'), select('lanRoom', rooms, wished('lan', state.find_lan_games ? (state.lan_room ?? '') : ''), (room) => void findLan(room)), t('findLanHelp')),
    ),
    lookPart(),
    desksPart(state.desks),
    state.rooms.some((room) => room.role === 'owner') && relayPart(),
  )
}

/** Without a room, only the search ends: games that the user hosts go on. */
async function findLan(room: string) {
  if (room && !(await act({ do: 'lan_room', room }))) return
  await wish('lan', room, { do: 'find_lan_games', on: Boolean(room) })
}
