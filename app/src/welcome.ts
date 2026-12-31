/** The first start: Alan says hello, asks for a name and an invitation, and switches himself on. */
import { app, ask, closeDialog, go, render, setNamed, Task } from './app.ts'
import { parseCode } from './code.ts'
import { type Child, clean, h, icon } from './dom.ts'
import { casing, pressPower } from './head.ts'
import { setCurrent, type Steps, stepChanged, steps } from './join.ts'
import { menuButton } from './menu.ts'
import { face, field, form, helpText, icons, stacked, submit, textInput } from './parts.ts'
import { changeLanguage, isName } from './settings-page.ts'
import { language, languageNames, t } from './text/index.ts'

const task = new Task()
let name = ''
let next: Steps | null = null

function start() {
  next = steps({
    // As typed: the service reports the new name only a moment later
    title: () => t('inviteTitle', { name: clean(name.trim()) }),
    lead: 'inviteHelp',
    leave: () => {
      app.welcoming = false
      go({ at: 'rooms' })
    },
    dismiss: 'noInvite',
    back: closeDialog,
    joined: () => app.state?.power === 'off' && pressPower(),
  })
  // Whatever came with a link or a file goes there now
  setCurrent(next, () => Boolean(app.welcoming) && !app.dialog)
}

function giveName() {
  if (!isName(name)) return task.fail(t('nameBad'))
  void task.run(async () => {
    await ask({ do: 'set_name', name: name.trim() })
    setNamed()
    const before = document.querySelector('.hello')?.getBoundingClientRect().top
    start()
    stepChanged()
    render()
    queueMicrotask(() => {
      document.getElementById('code')?.focus()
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

const askName = () =>
  form(
    giveName,
    field(t('nameTitle'), textInput('myName', (value) => (name = value), { maxlength: 32, autocomplete: 'nickname', value: name, autofocus: true })),
    // The place for an error is there from the start, so that nothing moves
    stacked(helpText(t('nameHelp')), task.error && h('p', { class: 'error', role: 'alert' }, task.error)),
    submit(task, t('next')),
  )

export function welcome(): Child {
  if (!app.state || !app.welcoming) return null
  const waiting = app.given && ['invite', 'pass'].includes(parseCode(app.given.text)?.kind ?? '')
  const languages = () => Object.entries(languageNames).map(([id, label]) => ({ label, strong: id === language, run: () => changeLanguage(id) }))
  const lead = next ? next.lead() : t(waiting ? 'welcomeInvited' : 'welcomeText')
  return [
    casing(menuButton([languageNames[language as keyof typeof languageNames], icon(icons.fold)], t('language'), languages, { class: 'language', 'aria-label': `${t('language')}: ${languageNames[language as keyof typeof languageNames]}` })),
    h(
      'section',
      { class: 'head greeting', 'data-key': 'greeting', 'aria-label': t('welcome') },
      h('div', { class: next ? 'hello small-face' : 'hello' }, face(), h('h1', { class: 'title', tabindex: -1 }, next ? next.title() : t('welcome')), lead && h('p', {}, lead)),
    ),
    h('main', { id: 'page', 'data-key': 'page', class: 'welcome' }, h('div', { 'data-key': next ? 'next' : 'name' }, next ? next.body() : askName())),
  ]
}
