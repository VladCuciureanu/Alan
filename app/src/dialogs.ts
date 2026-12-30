import { app, ask, closeDialog, go, keepDialog, openDialog, render, roomOf, Task, toast } from './app.ts'
import { type Child, clean, h, icon } from './dom.ts'
import { type Game, games, parsePorts, toSlug } from './games.ts'
import { parseInvite } from './invite.ts'
import type { Port, Room } from './model.ts'
import { actions, button, copy, field, form, helpText, icons, problems, radios, select, stacked, submit, textInput } from './parts.ts'
import { dateTime, t } from './text/index.ts'

const cancel = (label = t('cancel')) => button(label, closeDialog)

/** The part of joining that the first start and the dialog share. Only the button joins. `joined`: what happens next. */
export function joinForm(given = '', dismiss: Child = null, joined?: () => unknown) {
  let text = given
  let wrong = Boolean(given) && !parseInvite(given)
  const task = new Task()
  const join = async () => {
    const invite = parseInvite(text)
    wrong = !invite
    if (!invite) return task.fail(null)
    await task.run(async () => {
      const { room } = await ask<{ room?: string }>({ do: 'join', code: invite.code })
      app.welcoming = false
      closeDialog()
      go({ at: 'rooms' })
      joined?.()
      // The new state may come after the answer
      for (let i = 0; i < 20 && room && !roomOf(room); i++) await new Promise((done) => setTimeout(done, 100))
      toast(t(joined || app.state?.power === 'on' ? 'joined' : 'joinedOff', { room: clean((room && roomOf(room)?.name) || '…') }))
      // What a device without a room hears about any invite that is used up, withdrawn or too old
    }, { not_allowed: t('inviteDead') })
  }
  const body = () => {
    const invite = parseInvite(text)
    const known = invite && roomOf(invite.room)
    const error = wrong ? t('inviteBad') : task.error
    const input = h('input', {
      id: 'invite',
      'aria-invalid': error && 'true',
      'aria-describedby': error && 'invite-error',
      spellcheck: 'false',
      autocomplete: 'off',
      autofocus: !given,
      value: given,
      oninput: (event: Event) => {
        text = (event.target as HTMLInputElement).value
        wrong = false
        task.fail(null)
        // The start of a pasted link says more than its end
        if (parseInvite(text)) requestAnimationFrame(() => document.getElementById('invite')?.scrollTo(0, 0))
      },
    })
    return form(
      () => void join(),
      h('div', { class: invite && !error ? 'invite checked' : 'invite' }, field(t('inviteLabel'), input), icon(icons.check)),
      h('p', { class: 'hidden', role: 'status' }, invite && !known && t('joinUnknown')),
      // One place for all three, as high as the highest, so that the buttons stay where they are
      stacked(helpText(t('joinPrivacy')), error ? h('p', { class: 'error', id: 'invite-error', role: 'alert' }, error) : known && h('p', {}, t('joinKnown', { room: clean(known.name) }))),
      actions(submit(task, t('join')), dismiss),
    )
  }
  return { body, join }
}

export function joinDialog(code = '') {
  openDialog({ title: () => t('joinTitle'), body: joinForm(code, cancel()).body })
}

export function inviteDialog(room: Room) {
  const task = new Task()
  let label = ''
  let hours = '72'
  let link = ''
  let copied = false
  let expires = 0
  const spans = [
    { value: '24', label: t('days', { n: 1 }) },
    { value: '72', label: t('days', { n: 3 }) },
    // A plain member's invite cannot be closed for everybody, so it ends after 72 hours at most
    ...(room.role === 'member' ? [] : [{ value: '168', label: t('days', { n: 7 }) }]),
  ]
  const make = () =>
    void task.run(async () => {
      const made = await ask<{ link: string; expires?: number }>({ do: 'invite', room: room.id, label: label.trim(), hours: Number(hours) })
      link = made.link
      // The service may have shortened it
      expires = made.expires ?? Date.now() / 1000 + Number(hours) * 3600
      keepDialog()
      copied = await copy(link, true)
      queueMicrotask(() => document.getElementById('copyLink')?.focus())
    })
  const result = () => {
    const values = { name: clean(label), date: dateTime(new Date(expires * 1000)) }
    const input = h('input', { id: 'link', readonly: true, value: link, onclick: (event: Event) => (event.target as HTMLInputElement).select() })
    return [
      h('p', {}, t(label.trim() ? 'linkReady' : 'linkReadyAnyone', values), copied && ` ${t('linkCopied')}`),
      field(t('link'), input),
      actions(button([icon(icons.copy), t('copy')], () => void copy(link), { class: 'primary', id: 'copyLink' }), cancel(t('done'))),
    ]
  }
  const ask_ = () =>
    form(
      make,
      field(
        t('inviteFor'),
        textInput('for', (value) => (label = value), { maxlength: 32, autofocus: true }),
        t('inviteForHelp'),
      ),
      radios('hours', t('validFor'), spans, hours, (value) => {
        hours = value
        render()
      }),
      problems(task),
      actions(submit(task, t('makeLink')), cancel()),
    )
  openDialog({ title: () => t('inviteTo', { room: clean(room.name) }), body: () => h('div', { 'data-key': link ? 'link' : 'ask' }, link ? result() : ask_()) })
}

/** The rooms that a game can be hosted for. */
export const hostRooms = () => app.state!.rooms.filter((one) => one.on && !one.dead)

export function hostDialog(at = hostRooms()[0]!) {
  const task = new Task()
  const other: Game = { id: 'other', name: t('otherGame') }
  let game = games[0]!
  let room = at.id
  let name = ''
  let ports = ''
  let badName: string | null = null
  let badPorts: string | null = null

  const readPorts = (): Port[] | null => {
    if (game.ports) return game.ports
    const numbers = parsePorts(ports)
    if (typeof numbers === 'string') {
      badPorts = t(numbers === 'never' ? 'portsNever' : 'portsBad')
      return null
    }
    const kinds = game === other ? (['tcp', 'udp'] as const) : (['tcp'] as const)
    return numbers.flatMap((port) => kinds.map((proto) => ({ proto, port })))
  }
  const host = () => {
    const label = game === other ? name.trim() : game.name
    badName = label && label.length <= 32 ? null : t('hostNameBad')
    badPorts = null
    const wanted = readPorts()
    if (badName || !wanted) return task.fail(null)
    if (app.state?.hosting.some((one) => one.label === label)) return task.fail(t('hostTwice'))
    void task.run(async () => {
      await ask({ do: 'host', room, ports: wanted, label })
      // So that the game's own announcements reach this room
      if (app.state?.lan_room !== room) await ask({ do: 'lan_room', room })
      closeDialog()
      toast(t('hosting', { game: label, room: clean(roomOf(room)?.name ?? '') }))
    })
  }
  const redraw = <T>(set: (value: T) => void) => (value: T) => {
    set(value)
    badName = badPorts = null
    task.fail(null)
  }
  const label = (one: Game) => {
    const extra = one.id === 'minecraft-lan' ? t('minecraftLan') : one.id === 'minecraft-server' ? t('minecraftServer') : ''
    const port = one.ports ? [...new Set(one.ports.map((port) => port.port))].join(', ') : ''
    return `${one.name}${extra && ` (${extra})`}${port && ` · ${port}`}`
  }
  const portField = (title: string, help: string) =>
    field(
      title,
      textInput('ports', (value) => (ports = value), { autocomplete: 'off' }),
      help,
      badPorts,
    )
  const body = () => {
    const choices = hostRooms()
    return form(
      host,
      field(
        t('whichGame'),
        select(
          'game',
          [...games, other].map((one) => ({ value: one.id, label: label(one) })),
          game.id,
          redraw((id) => (game = games.find((one) => one.id === id) ?? other)),
        ),
      ),
      game.id === 'minecraft-lan' && h('div', { 'data-key': 'lan' }, portField(t('minecraftPort'), t('minecraftHelp'))),
      game === other &&
        h(
          'div',
          { 'data-key': 'other', class: 'fields' },
          field(
            t('otherName'),
            textInput('gameName', (value) => (name = value), { maxlength: 32 }),
            null,
            badName,
          ),
          portField(t('otherPorts'), t('otherPortsHelp')),
        ),
      choices.length > 1 &&
        field(t('whichRoom'), select('hostRoom', choices.map((one) => ({ value: one.id, label: clean(one.name) })), room, redraw((id) => (room = id)))),
      helpText(t('hostLan')),
      problems(task),
      actions(submit(task, t('startHosting')), cancel()),
    )
  }
  openDialog({ title: () => t('hostTitle'), body })
}

export function createDialog() {
  const task = new Task()
  let slug = ''
  let bad = false
  const create = () => {
    bad = !slug
    if (bad) return task.fail(null)
    void task.run(async () => {
      const { backup } = await ask<{ backup: string }>({ do: 'create_room', name: slug })
      app.welcoming = false
      backupDialog(slug, backup)
    })
  }
  openDialog({
    title: () => t('createTitle'),
    body: () =>
      form(
        create,
        field(
          t('roomName'),
          textInput(
            'roomName',
            (value) => {
              slug = toSlug(value)
              bad = false
              task.fail(null)
            },
            { maxlength: 40, autofocus: true },
          ),
          t('roomNameHelp', { room: slug || '…' }),
          bad ? t('roomNameBad') : task.error,
        ),
        actions(submit(task, t('create')), cancel()),
      ),
  })
}

/** The code is shown this once, so the dialog stays until the user has shown that it is saved. */
function backupDialog(room: string, code: string) {
  const bare = (text: string) => text.toUpperCase().replace(/[^A-Z0-9]/g, '')
  let typed = ''
  let wrong = false
  const check = () => {
    wrong = bare(typed) !== bare(code).slice(-5)
    if (wrong) return render()
    closeDialog()
    go({ at: 'rooms' })
  }
  openDialog({
    must: true,
    title: () => t('backupTitle'),
    body: () =>
      h(
        'div',
        { 'data-key': 'backup' },
        form(
          check,
          h('p', {}, t('backupText', { room })),
          h('code', { class: 'code', 'aria-label': t('backupCode') }, code),
          actions(button([icon(icons.copy), t('copy')], () => void copy(code))),
          field(
            t('backupCheck'),
            textInput('backupCheck', (value) => (typed = value), { spellcheck: 'false', class: 'short' }),
            null,
            wrong ? t('backupWrong') : null,
          ),
          actions(h('button', { class: 'primary' }, t('backupSaved'))),
        ),
      ),
  })
}

/** A question before something that cannot be taken back. `typed`: what the user has to type first. */
export function confirmDialog(title: string, text: string, yes: string, work: () => Promise<unknown>, typed?: string) {
  const task = new Task()
  let input = ''
  openDialog({
    title: () => title,
    body: () =>
      form(
        () => {
          if (typed && input.trim() !== typed) return
          void task.run(async () => {
            await work()
            closeDialog()
          })
        },
        h('p', { id: 'confirmText' }, text),
        typed &&
          textInput(
            'confirm',
            (value) => {
              input = value
              render()
            },
            { autofocus: true, 'aria-label': typed, placeholder: typed },
          ),
        problems(task),
        actions(
          h('button', { class: 'danger', disabled: Boolean(typed) && input.trim() !== typed }, yes),
          button(t('cancel'), closeDialog, { autofocus: !typed }),
        ),
      ),
  })
}

/** Gives a PC a name; `ending` is what follows the name in its address. `save` says whether it worked. */
export function nameDialog(ending: string, targets: { value: string; label: string }[], first: string, save: (name: string, target: string, short: boolean) => Promise<void>) {
  const task = new Task()
  let slug = ''
  let target = first
  let short = false
  const add = () => {
    if (!slug) return task.fail(t('roomNameBad'))
    void task.run(async () => {
      await save(slug, target, short)
      closeDialog()
    })
  }
  openDialog({
    title: () => t('addName'),
    body: () =>
      form(
        add,
        field(
          t('nameLabel'),
          textInput(
            'newName',
            (value) => {
              slug = toSlug(value)
              task.fail(null)
            },
            { maxlength: 32, autofocus: true },
          ),
          `${slug || '…'}${ending}`,
          task.error,
        ),
        field(t('leadsTo'), select('newNameTo', targets, target, (value) => (target = value))),
        h('label', { class: 'choice' }, h('input', { type: 'checkbox', id: 'newNameShort', checked: short, onchange: (event: Event) => (short = (event.target as HTMLInputElement).checked) }), t('alsoShort', { name: `${slug || '…'}.alan` })),
        actions(submit(task, t('add')), cancel()),
      ),
  })
}
