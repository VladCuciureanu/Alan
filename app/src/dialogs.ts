import { app, ask, closeDialog, go, openDialog, render, roomOf, Task, toast } from './app.ts'
import { type Child, clean, h, icon } from './dom.ts'
import { type Game, games, parsePorts, toSlug } from './games.ts'
import { parseInvite } from './invite.ts'
import type { Port, Room } from './model.ts'
import { button, copy, field, form, icons, problems, radios, select, submit } from './parts.ts'
import { dateTime, t } from './text/index.ts'

const actions = (...children: Child[]) => h('div', { class: 'actions' }, children)
const cancel = (label = t('cancel')) => button(label, closeDialog)

/** The part of joining that the first start and the dialog share. Only the button joins. */
export function joinForm(given = '', dismiss: Child = null) {
  let text = given
  let wrong = Boolean(given) && !parseInvite(given)
  const task = new Task()
  const join = () => {
    const invite = parseInvite(text)
    wrong = !invite
    if (!invite) return task.fail(null)
    void task.run(async () => {
      const { room } = await ask<{ room?: string }>({ do: 'join', code: invite.code })
      app.welcomed = true
      closeDialog()
      go({ at: 'rooms' })
      // The new state may come after the answer
      for (let i = 0; i < 20 && room && !roomOf(room); i++) await new Promise((done) => setTimeout(done, 100))
      toast(t(app.state?.power === 'on' ? 'joined' : 'joinedOff', { room: clean((room && roomOf(room)?.name) || '…') }))
      // What a device without a room hears about any invite that is used up, withdrawn or too old
    }, { not_allowed: t('inviteDead') })
  }
  return () => {
    const invite = parseInvite(text)
    const known = invite && roomOf(invite.room)
    const input = h('textarea', {
      id: 'invite',
      rows: 3,
      spellcheck: 'false',
      autocomplete: 'off',
      autofocus: !given,
      value: given,
      oninput: (event: Event) => {
        text = (event.target as HTMLTextAreaElement).value
        wrong = false
        task.fail(null)
      },
      onkeydown: (event: KeyboardEvent) => {
        if (event.key !== 'Enter') return
        event.preventDefault()
        join()
      },
    })
    return form(
      join,
      field(t('inviteLabel'), input, null, wrong ? t('inviteBad') : task.error),
      invite && h('p', { class: 'found' }, known ? t('joinKnown', { room: clean(known.name) }) : t('joinUnknown')),
      h('p', { class: 'help' }, t('joinPrivacy')),
      actions(submit(task, t('join')), dismiss),
    )
  }
}

export function joinDialog(code = '') {
  openDialog({ title: () => t('joinTitle'), body: joinForm(code, cancel(t('notNow'))) })
}

export function inviteDialog(room: Room) {
  const task = new Task()
  let label = ''
  let hours = '72'
  let link = ''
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
      queueMicrotask(() => document.getElementById('link')?.focus())
    })
  const result = () => {
    const values = { name: clean(label), date: dateTime(new Date(expires * 1000)) }
    const input = h('input', { id: 'link', readonly: true, value: link, onclick: (event: Event) => (event.target as HTMLInputElement).select() })
    return [
      h('p', {}, t(label.trim() ? 'linkReady' : 'linkReadyAnyone', values)),
      field(t('link'), input),
      actions(button([icon(icons.copy), t('copy')], () => void copy(link), { class: 'primary' }), cancel(t('done'))),
    ]
  }
  const ask_ = () =>
    form(
      make,
      field(
        t('inviteFor'),
        h('input', { id: 'for', maxlength: 32, autocomplete: 'off', autofocus: true, oninput: (event: Event) => (label = (event.target as HTMLInputElement).value) }),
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

export function hostDialog(at: Room) {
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
    return [one.name, extra && ` (${extra})`, port && h('span', { class: 'small' }, port)]
  }
  const portField = (title: string, help: string) =>
    field(
      title,
      h('input', { id: 'ports', autocomplete: 'off', oninput: (event: Event) => (ports = (event.target as HTMLInputElement).value) }),
      help,
      badPorts,
    )
  const body = () => {
    const choices = app.state!.rooms.filter((one) => one.on && !one.dead)
    return form(
      host,
      radios(
        'game',
        t('whichGame'),
        [...games, other].map((one) => ({ value: one.id, label: label(one) })),
        game.id,
        redraw((id) => (game = games.find((one) => one.id === id) ?? other)),
      ),
      game.id === 'minecraft-lan' && h('div', { 'data-key': 'lan' }, portField(t('minecraftPort'), t('minecraftHelp'))),
      game === other &&
        h(
          'div',
          { 'data-key': 'other', class: 'fields' },
          field(
            t('otherName'),
            h('input', { id: 'gameName', maxlength: 32, autocomplete: 'off', oninput: (event: Event) => (name = (event.target as HTMLInputElement).value) }),
            null,
            badName,
          ),
          portField(t('otherPorts'), t('otherPortsHelp')),
        ),
      choices.length > 1 &&
        field(t('whichRoom'), select('hostRoom', choices.map((one) => ({ value: one.id, label: clean(one.name) })), room, redraw((id) => (room = id)))),
      h('p', { class: 'help' }, t('hostLan')),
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
      app.welcomed = true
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
          h('input', {
            id: 'roomName',
            maxlength: 40,
            autocomplete: 'off',
            autofocus: true,
            oninput: (event: Event) => {
              slug = toSlug((event.target as HTMLInputElement).value)
              bad = false
              task.fail(null)
            },
          }),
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
            h('input', { id: 'backupCheck', autocomplete: 'off', spellcheck: 'false', class: 'short', oninput: (event: Event) => (typed = (event.target as HTMLInputElement).value) }),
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
          h('input', {
            id: 'confirm',
            autocomplete: 'off',
            autofocus: true,
            'aria-label': typed,
            placeholder: typed,
            oninput: (event: Event) => {
              input = (event.target as HTMLInputElement).value
              render()
            },
          }),
        problems(task),
        actions(
          h('button', { class: 'danger', disabled: Boolean(typed) && input.trim() !== typed }, yes),
          button(t('cancel'), closeDialog, { autofocus: !typed }),
        ),
      ),
  })
}
