/** The first start: Alan says hello, asks for a name and an invite, and switches himself on. */
import { app, ask, go, render, setNamed, Task } from './app.ts'
import { joinForm } from './dialogs.ts'
import { type Child, clean, h, icon } from './dom.ts'
import { casing, pressPower } from './head.ts'
import { parseInvite } from './invite.ts'
import { menuButton } from './menu.ts'
import { button, face, field, form, helpText, icons, stacked, submit, textInput } from './parts.ts'
import { changeLanguage, isName } from './settings-page.ts'
import { language, languageNames, t } from './text/index.ts'

const task = new Task()
let name = ''
let step: 'name' | 'invite' = 'name'
let invite: ReturnType<typeof joinForm> | null = null
let invites = 0
let asked = 0

const switchOn = () => app.state?.power === 'off' && pressPower()

/** The form for an invite, with the one that came with a link if there is one. */
function takeInvite() {
  const given = app.invite ?? ''
  if (given || !invite) {
    app.invite = null
    invites++
    invite = joinForm(given, button(t('noInvite'), skip, { class: 'quiet' }), switchOn)
  }
  return invite
}

function skip() {
  // The button lies where "Next" was: the second half of a double click is not an answer
  if (performance.now() - asked < 600) return
  app.welcoming = false
  go({ at: 'rooms' })
}

/** With an invite from a link, the same button joins; the page says so. */
function next() {
  if (!isName(name)) return task.fail(t('nameBad'))
  void task.run(async () => {
    await ask({ do: 'set_name', name: name.trim() })
    setNamed()
    if (app.invite) await takeInvite().join()
    if (!app.welcoming) return
    const before = document.querySelector('.hello')?.getBoundingClientRect().top
    step = 'invite'
    asked = performance.now()
    render()
    queueMicrotask(() => {
      document.getElementById('invite')?.focus()
      glide(before)
    })
  })
}

/** Alan moves up to make room for the longer page. */
function glide(before = 0) {
  const hello = document.querySelector('.hello')
  if (!hello || matchMedia('(prefers-reduced-motion: reduce)').matches) return
  const way = before - hello.getBoundingClientRect().top
  hello.animate([{ transform: `translateY(${way}px)` }, { transform: 'none' }], { duration: 320, easing: 'cubic-bezier(0.23, 1, 0.32, 1)' })
}

function askName(): Child {
  const ready = Boolean(app.invite && parseInvite(app.invite))
  return form(
    next,
    field(t('nameTitle'), textInput('myName', (value) => (name = value), { maxlength: 32, autocomplete: 'nickname', value: name, autofocus: true })),
    // The place for an error is there from the start, so that nothing moves
    stacked(helpText(t(ready ? 'joinPrivacy' : 'nameHelp')), task.error && h('p', { class: 'error', role: 'alert' }, task.error)),
    submit(task, t(ready ? 'join' : 'next')),
  )
}

export function welcome(): Child {
  const { state } = app
  if (!state || !app.welcoming) return null
  const asksName = step === 'name'
  const ready = asksName && app.invite && parseInvite(app.invite)
  const languages = () => Object.entries(languageNames).map(([id, label]) => ({ label, strong: id === language, run: () => changeLanguage(id) }))
  const body = asksName ? askName() : takeInvite().body()
  return [
    casing(menuButton([languageNames[language as keyof typeof languageNames], icon(icons.fold)], t('language'), languages, { class: 'language', 'aria-label': `${t('language')}: ${languageNames[language as keyof typeof languageNames]}` })),
    h(
      'section',
      { class: 'head greeting', 'data-key': 'greeting', 'aria-label': t('welcome') },
      h(
        'div',
        { class: 'hello' },
        face(),
        h('h1', { class: 'title', tabindex: -1 }, asksName ? t('welcome') : t('inviteTitle', { name: clean(state.me.name) })),
        h('p', {}, asksName ? t(ready ? 'welcomeInvited' : 'welcomeText') : t('inviteHelp')),
      ),
    ),
    h('main', { id: 'page', 'data-key': 'page', class: 'welcome' }, h('div', { 'data-key': asksName ? 'name' : `invite ${invites}` }, body)),
  ]
}
