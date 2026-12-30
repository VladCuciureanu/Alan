/** One place for everything that friends hand out: Alan finds out what it is, asks, and only then contacts anybody. */
import { app, ask, closeDialog, go, openDialog, render, roomOf, Task, toast } from './app.ts'
import { bareCode, type Given, type Kind, LONGEST, parseCode } from './code.ts'
import { deskFacts, deskName, deskOf } from './desks.ts'
import { passDialog } from './desk-page.ts'
import { backupDialog, createDialog } from './dialogs.ts'
import { clean, h, icon } from './dom.ts'
import { chooseFile } from './drop.ts'
import type { Found } from './model.ts'
import { actions, button, field, form, helpText, icons, problems, stacked, submit } from './parts.ts'
import type { Key } from './text/en.ts'
import { t } from './text/index.ts'

type Step = 'code' | 'confirm' | 'host' | 'done'

interface Place {
  /** Over the field for the code. */
  title: () => string
  lead: Key
  /** The way out, and what it is called. */
  leave: () => void
  dismiss: Key
  /** Shows the steps again after another dialog. */
  back: () => void
  /** After joining a room. */
  joined?: () => unknown
}

const QUESTIONS: Record<Kind, { title: Key; yes: Key }> = {
  invite: { title: 'askInvite', yes: 'join' },
  pass: { title: 'askPass', yes: 'join' },
  setup: { title: 'askSetup', yes: 'setUp' },
  room_backup: { title: 'askRoomBackup', yes: 'bringBack' },
  owner_backup: { title: 'askOwnerBackup', yes: 'bringBack' },
}

const AWAY = ['desk_down', 'no_internet', 'timeout']

// The second half of a double click is no answer to the next question
let [stepped, clicked] = [0, 0]
export const stepChanged = () => (stepped = performance.now())
document.addEventListener(
  'click',
  (event) => {
    if (event.detail <= 1) clicked = performance.now()
    else if (stepped > clicked) {
      event.preventDefault()
      event.stopPropagation()
    }
  },
  true,
)

/** News from the service may come after its answer. */
async function until(ready: () => unknown) {
  for (let i = 0; i < 20 && !ready(); i++) await new Promise((done) => setTimeout(done, 100))
}

export type Steps = ReturnType<typeof steps>

export function steps(place: Place) {
  const task = new Task()
  let step: Step = 'code'
  let typed = ''
  let code = ''
  let found: Found | null = null
  let desk = ''
  /** It came by a click on a link or a file, so there is no field to go back to. */
  let opened = false

  const go_ = (to: Step) => {
    step = to
    task.error = null
    stepChanged()
    render()
    queueMicrotask(() => {
      const title = document.querySelector<HTMLElement>('dialog[open] h1, .hello h1')
      ;(to === 'code' ? document.getElementById('code') : title)?.focus()
    })
  }

  async function read({ text, file }: Given) {
    // What is in a wrong file is nobody's business
    typed = file ? '' : text
    if (text.length > LONGEST) return task.fail(t(file ? 'fileBad' : 'codeBad'))
    await task.run(
      async () => {
        found = await ask<Found>({ do: 'read_code', text: file ? text : text.trim() })
        code = bareCode(text)
        go_('confirm')
      },
      { bad_code: t(file ? 'fileBad' : 'codeBad') },
    )
    if (task.error) {
      step = 'code'
      render()
    }
  }

  async function accept() {
    const { kind } = found!
    const says: Record<string, string> = Object.fromEntries(AWAY.map((one) => [one, t('deskAway')]))
    // What a device without a room hears about any invite that is used up, withdrawn or too old
    if (kind === 'invite') says.not_allowed = says.used = says.expired = t('inviteDead')
    await task.run(async () => {
      if (kind === 'invite' || kind === 'room_backup') {
        const { room = '' } = await ask<{ room?: string }>({ do: kind === 'invite' ? 'join' : 'restore_room', code })
        place.leave()
        go({ at: 'rooms' })
        place.joined?.()
        await until(() => roomOf(room))
        toast(t(place.joined || app.state?.power === 'on' ? 'joined' : 'joinedOff', { room: clean(roomOf(room)?.name || '…') }))
        return
      }
      const answer = await ask<{ desk: string; backup?: string }>({ do: 'add_desk', code })
      desk = answer.desk
      // Until then, the same link shows it again
      const kept = () => void ask({ do: 'backup_kept', desk }).catch(() => {})
      if (answer.backup) backupDialog(t('backupOwner'), answer.backup, () => (kept(), place.back()))
      await until(() => deskOf(desk))
      go_('done')
    }, says)
  }

  /** The one who runs it typed the name, or this PC has it already. */
  const nameOf = ({ name, address, words }: Found) => name ?? app.state?.desks.find((one) => one.address === address && one.words === words)?.name

  function codeStep() {
    const whole = parseCode(typed)
    const input = h('input', {
      id: 'code',
      'aria-invalid': task.error && 'true',
      'aria-describedby': 'codeHelp',
      spellcheck: 'false',
      autocomplete: 'off',
      autofocus: true,
      value: typed,
      oninput: (event: Event) => {
        typed = (event.target as HTMLInputElement).value
        task.fail(null)
        // The start of a pasted link says more than its end
        if (parseCode(typed)) requestAnimationFrame(() => document.getElementById('code')?.scrollTo(0, 0))
      },
    })
    return form(
      () => void read({ text: typed, file: false }),
      h('div', { class: 'dropHere' }, icon(icons.file), h('p', {}, t('dropHere')), button(t('chooseFile'), chooseFile)),
      h('div', { class: whole && !task.error ? 'invite checked' : 'invite' }, field(t('codeLabel'), input), icon(icons.check)),
      // One place for both, as high as the higher one, so that the buttons stay where they are
      h('div', { id: 'codeHelp' }, stacked(helpText(t('codeHelp')), task.error && h('p', { class: 'error', role: 'alert' }, task.error))),
      button(t('hostOne'), () => go_('host'), { class: 'link' }),
      actions(submit(task, t('next')), button(t(place.dismiss), place.leave, { class: 'quiet' })),
    )
  }

  function confirmStep() {
    const { kind, address, words, known } = found!
    const room = kind === 'invite' && roomOf(parseCode(code)?.room ?? '')
    const about = room ? t('joinKnown', { room: clean(room.name) }) : kind === 'invite' ? t(known ? 'aboutInviteKnown' : 'aboutInvite') : kind === 'pass' ? t(known ? 'aboutPassKnown' : 'aboutPass') : t(kind === 'setup' ? 'aboutSetup' : kind === 'room_backup' ? 'aboutRoomBackup' : 'aboutOwnerBackup')
    return form(
      () => void accept(),
      h('p', {}, about),
      deskFacts({ name: nameOf(found!), address, words }),
      (kind === 'invite' || kind === 'pass') && helpText(t('wordsHelp'), kind === 'invite' && [' ', t('joinPrivacy')]),
      problems(task),
      actions(submit(task, t(QUESTIONS[kind].yes)), button(t(opened ? 'cancel' : 'back'), opened ? place.leave : () => go_('code'), { class: 'quiet' })),
    )
  }

  function doneStep() {
    const here = deskOf(desk)
    const create = here?.create || here?.owner
    return h(
      'div',
      { class: 'fields' },
      h('p', {}, t(create ? 'nextCreate' : 'nextInvite')),
      actions(
        create && button([icon(icons.plus), t('createRoom')], () => createDialog(desk, place.back), { class: 'primary' }),
        here?.owner && button([icon(icons.person), t('invitePeople')], () => passDialog(here, place.back)),
        button(t(create ? 'later' : 'done'), place.leave, { class: create ? 'quiet' : 'primary' }),
      ),
    )
  }

  const hostStep = () =>
    h(
      'div',
      { class: 'fields' },
      h('p', {}, t('hostText')),
      h('p', {}, t('hostGuide')),
      actions(button(t('back'), () => go_('code'), { class: 'primary' })),
    )

  const bodies = { code: codeStep, confirm: confirmStep, host: hostStep, done: doneStep }
  return {
    title(): string {
      if (step === 'code') return place.title()
      if (step === 'host') return t('hostDesk')
      if (step === 'done') return t('deskIn', { name: deskName(deskOf(desk) ?? { name: nameOf(found!) ?? null, address: found!.address }) })
      return t(QUESTIONS[found!.kind].title, { name: clean(nameOf(found!) ?? found!.address) })
    },
    lead: () => step === 'code' && t(place.lead),
    body: () => h('div', { 'data-key': step }, bodies[step]()),
    /** Whether something new may take the place of what is there. */
    ready: () => !task.busy && step !== 'done',
    asks: () => step === 'confirm',
    take(given: Given, byClick = false) {
      opened = byClick
      return read(given)
    },
    fail(error: string) {
      step = 'code'
      task.fail(error)
    },
  }
}

/** The steps that the user sees at this moment. */
let current: { shown: () => boolean; steps: Steps } | null = null
export const setCurrent = (steps: Steps, shown: () => boolean) => (current = { steps, shown })
const shown = () => (current?.shown() ? current.steps : null)

export function joinDialog(title: 'joinRoom' | 'addDesk', given?: Given) {
  const dialog = {
    title: () => own.title(),
    body: () => {
      const lead = own.lead()
      return h('div', {}, lead && h('p', {}, lead), own.body())
    },
  }
  const own = steps({
    title: () => t(title),
    lead: title === 'joinRoom' ? 'joinLead' : 'deskLead',
    leave: closeDialog,
    dismiss: 'cancel',
    back: () => openDialog(dialog),
  })
  const open = () => {
    openDialog(dialog)
    setCurrent(own, () => app.dialog === dialog)
  }
  if (!given) return open()
  starting = true
  // First it finds out what it is, so that the question is the first thing to see
  void own.take(given, true).then(() => {
    starting = false
    if (app.dialog) app.given = given
    else open()
    render()
  })
}

let starting = false
/** What came with a link or a file, as soon as nothing else is open. Says whether it was taken. */
export function offer(given: Given) {
  const open = shown()
  // Any web page can open a link, also while the click on "Join" is on its way: it waits until this question is answered
  if (open?.ready() && (given.file || !open.asks())) {
    void open.take(given)
    return true
  }
  if (open || starting || app.dialog || app.welcoming) return false
  joinDialog('joinRoom', given)
  return true
}

/** A file that was none of ours. */
export function refuse(why: Key) {
  const open = shown()
  if (open?.ready()) open.fail(t(why))
  else toast(t(why), true)
}
