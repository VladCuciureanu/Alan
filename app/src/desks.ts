/** The front desks that this PC knows. Their names were typed by somebody, so the address and the words stand beside them. */
import { app } from './app.ts'
import { clean, dotted, h } from './dom.ts'
import type { Desk } from './model.ts'
import { t } from './text/index.ts'

export const deskOf = (id: string) => app.state?.desks.find((desk) => desk.id === id)
export const ownDesks = () => app.state?.desks.filter((desk) => desk.owner) ?? []
/** While a front desk cannot be reached, nobody knows what it allows. */
export const mayCreate = () => app.state?.desks.some((desk) => desk.create || !desk.up) ?? false
export const deskName = (desk: Pick<Desk, 'name' | 'address'>) => clean(desk.name ?? desk.address)

/** For a list to choose from. Two of the same name are told apart by their words. */
export function deskChoices(desks: Desk[]) {
  const names = desks.map(deskName)
  return desks.map((desk, i) => ({ value: desk.id, label: names.indexOf(names[i]!) === names.lastIndexOf(names[i]!) ? names[i]! : `${names[i]} (${clean(desk.words)})` }))
}

/** What tells one front desk from another. */
export function deskFacts({ name, address, words }: { name?: string | null; address: string; words: string }) {
  return h(
    'dl',
    { class: 'facts' },
    name && [h('dt', {}, t('nameLabel')), h('dd', {}, h('bdi', {}, clean(name)))],
    h('dt', {}, t('address')),
    h('dd', {}, h('span', {}, dotted(clean(address)))),
    h('dt', {}, t('words')),
    h('dd', {}, h('strong', {}, clean(words))),
  )
}
