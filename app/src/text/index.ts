import { en, type Key } from './en.ts'
import { ro } from './ro.ts'

type Text = string | { one: string; few?: string; other: string }
const languages: Record<string, Record<Key, Text>> = { en, ro }
export const languageNames = { en: 'English', ro: 'Română' }

export let language = 'en'
let plurals = new Intl.PluralRules('en')

/** Without a choice: the language of the system, if Alan speaks it. */
export function setLanguage(chosen: string | null) {
  const wanted = [chosen ?? [], navigator.languages.map((tag) => tag.split('-')[0] ?? '')].flat()
  language = wanted.find((id) => Object.hasOwn(languages, id)) ?? 'en'
  plurals = new Intl.PluralRules(language)
  document.documentElement.lang = language
}

export function t(key: Key, values: Record<string, string | number> = {}) {
  const text = languages[language]![key]
  const form = typeof text === 'string' ? text : pick(text, Number(values.n))
  return form.replace(/\{(\w+)\}/g, (_, name: string) => String(values[name] ?? ''))
}

function pick(text: Exclude<Text, string>, n: number) {
  return text[plurals.select(n) as 'one' | 'few' | 'other'] ?? text.other
}

const CODES = [
  ...['no_internet', 'desk_down', 'desk_changed', 'older_desk', 'range_in_use', 'adapter_failed', 'clock_wrong', 'update_needed'],
  ...['identity_damaged', 'name_lookup_bypassed', 'service_missing', 'service_failed', 'service_untrusted'],
  ...['service_gone', 'version_mismatch', 'timeout', 'bad_request', 'bad_signature', 'clock', 'replay', 'not_allowed'],
  ...['not_found', 'conflict', 'used', 'expired', 'limit', 'not_alan', 'no_browser', 'needs_admin', 'admin_failed'],
  ...['other_desk', 'other_address', 'bad_desk', 'older_format', 'no_secret'],
  ...['pass_needed', 'not_let_in', 'has_rooms', 'only_owner', 'which_desk', 'setup_over', 'not_saved'],
]

/** Finer codes of the service, for which another sentence is right. */
const SAME: Record<string, Key> = {
  newer_format: 'update_needed',
  bad_sealed: 'no_secret',
  bad_code: 'codeBad',
  bad_display_name: 'nameBad',
  bad_name: 'roomNameBad',
  bad_relay: 'relayBad',
  missing_invite: 'not_found',
  unknown_room: 'not_found',
  closed: 'used',
  full: 'limit',
  older: 'conflict',
  older_rules: 'conflict',
  waits_for_rules: 'conflict',
  protected: 'not_allowed',
  wrong_signer: 'not_allowed',
  not_a_member: 'not_allowed',
  removed: 'not_allowed',
  banned: 'not_allowed',
}

/** The sentence for a code, and a general one for a code that this version does not know. */
export const explain = (code: string) => t(CODES.includes(code) ? (code as Key) : Object.hasOwn(SAME, code) ? SAME[code]! : 'unknown')

export const list = (names: string[]) => new Intl.ListFormat(language).format(names)

export const dateTime = (date: Date) =>
  new Intl.DateTimeFormat(language, { weekday: 'long', day: 'numeric', month: 'long', hour: 'numeric', minute: '2-digit' }).format(date)

/** For a line in a list. */
export const shortDate = (date: Date) => new Intl.DateTimeFormat(language, { day: 'numeric', month: 'short', hour: 'numeric', minute: '2-digit' }).format(date)

export function ago(seconds: number) {
  const past = Date.now() / 1000 - seconds
  const [size, unit] = past < 3600 ? [60, 'minute'] : past < 86_400 ? [3600, 'hour'] : [86_400, 'day']
  return new Intl.RelativeTimeFormat(language, { numeric: 'auto' }).format(-Math.floor(past / Number(size)), unit as 'minute')
}
