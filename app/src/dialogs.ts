import { app, asFailure, ask, closeDialog, go, keepDialog, openDialog, render, roomOf, Task, toast } from './app.ts'
import { deskChoices } from './desks.ts'
import { clean, h, icon } from './dom.ts'
import { type Game, games, parsePorts, toSlug } from './games.ts'
import type { Port, Room } from './model.ts'
import { actions, button, copy, field, form, helpText, icons, problems, radios, select, submit, textInput } from './parts.ts'
import { handOut } from './share.ts'
import { dateTime, t } from './text/index.ts'

const cancel = (label = t('cancel')) => button(label, closeDialog)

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
      render()
      queueMicrotask(() => document.getElementById('copyLink')?.focus())
    })
  const result = () => {
    const values = { name: clean(label), date: dateTime(new Date(expires * 1000)) }
    return [
      h('p', {}, t(label.trim() ? 'linkReady' : 'linkReadyAnyone', values), copied && ` ${t('linkCopied')}`),
      handOut(link, t('link'), clean(room.name)),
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

/** `at`: the front desk that it is about; without one, there is a question if several come into question. */
export function createDialog(at?: string, dismiss: () => void = closeDialog) {
  const task = new Task()
  let slug = ''
  let bad = false
  let desk = at
  /** The service knows of more than the window. */
  let which = false
  const choices = () => {
    const all = app.state!.desks
    const able = all.filter((one) => one.create)
    return at ? [] : able.length > 1 ? able : which ? all : []
  }
  const create = () => {
    bad = !slug
    if (bad) return task.fail(null)
    void task.run(async () => {
      try {
        const { backup } = await ask<{ backup: string }>({ do: 'create_room', name: slug, desk: desk ?? choices()[0]?.id })
        app.welcoming = false
        backupDialog(t('backupText', { room: slug }), backup, () => go({ at: 'rooms' }))
      } catch (error) {
        which ||= asFailure(error).code === 'which_desk'
        throw error
      }
    })
  }
  openDialog({
    title: () => t('createTitle'),
    body: () => {
      const several = choices()
      return form(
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
          t('roomNameHelp', { room: slug || 'friends' }),
          bad ? t('roomNameBad') : task.error,
        ),
        several.length > 0 && field(t('whichDesk'), select('desk', deskChoices(several), desk ?? several[0]!.id, (value) => (desk = value)), t('whichDeskHelp')),
        actions(submit(task, t('create')), button(t('cancel'), dismiss)),
      )
    },
  })
}

/** The code is shown this once, so the dialog stays until the user has shown that it is saved. */
export function backupDialog(text: string, code: string, done: () => void) {
  const bare = (text: string) => text.toUpperCase().replace(/[^A-Z0-9]/g, '')
  let typed = ''
  let wrong = false
  const check = () => {
    wrong = bare(typed) !== bare(code).slice(-5)
    if (wrong) return render()
    closeDialog()
    done()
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
          h('p', {}, text),
          // With a long address in it, it would push the field below it out of sight
          h('code', { class: code.length > 170 ? 'code long' : 'code', 'aria-label': t('backupCode') }, code),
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
