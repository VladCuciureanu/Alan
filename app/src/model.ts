import type { Kind } from './code.ts'

/** What the service says; the contract is in docs/design.md, "Service pipe". Optional fields are not in it yet. */

export type Power = 'off' | 'starting' | 'on' | 'stopping'
export type Who = 'owner' | 'admins' | 'members'

export interface Port {
  proto: 'tcp' | 'udp'
  port: number
}

export interface Member {
  id: string
  name: string
  /** The address made from the name, if the name allows one. */
  full?: string | null
  ip: string
  online: boolean
  path: 'direct' | 'relayed' | 'none'
  rtt_ms: number | null
  admin: boolean
  owner?: boolean
  only?: string[] | null
  /** A server or the like, not somebody's PC. */
  machine?: boolean
}

export interface Room {
  id: string
  name: string
  /** The front desk that it belongs to. */
  desk: string
  on: boolean
  dead: boolean
  expires: number
  role: 'owner' | 'admin' | 'member'
  may: { invite: boolean; remove: boolean; names: boolean; rules: boolean }
  rules?: { invite: Who; remove: Who; names_by: Who }
  members: Member[]
  /** Names that somebody gave to PCs, besides those that the members have by themselves. */
  sites: { id: string; name: string; full: string; device: string; https: boolean }[]
  hosted: { id: string; label: string; by: string; ports: Port[] }[]
  /** The open ones, where this device may invite. */
  invites?: Invite[]
}

export interface Invite {
  invite: string
  label: string
  expires: number
  mine: boolean
}

export interface State {
  power: Power
  problem: Failure | null
  /** No address before the first room. */
  me: { id: string; name: string; ip: string | null }
  relay: { host: string; own: boolean } | null
  relay_host?: { on: boolean; url: string } | null
  lan_room: string | null
  find_lan_games: boolean
  rooms: Room[]
  hosting: { id: string; label: string; room: string; ports: Port[] }[]
  desks: Desk[]
}

export interface Desk {
  id: string
  address: string
  /** Three words for its key, for the eye only. */
  words: string
  /** What somebody has typed who made a pass for it. */
  name: string | null
  up: boolean
  create: boolean
  owner: boolean
  invites_let_in: boolean
}

/** What is in a code. The service reads it without contacting anybody. */
export interface Found {
  kind: Kind
  address: string
  words: string
  name?: string
  /** This front desk is here already. */
  known: boolean
}

export interface Pass {
  pass: string
  /** Stays on this PC. */
  note: string
  uses: number
  used: number
  expires: number
  create: boolean
}

export interface Failure {
  code: string
  message: string
}

export interface Hello {
  version: string
  admin: boolean
  state: State
}

/** From the front desk, which knows ids only. Names are there if this device shares a room with them. */
export interface Overview {
  rooms: { id: string; name: string | null; created_by: string; members: number; online: number }[]
  devices: {
    id: string
    name: string | null
    ip: string | null
    last_seen: number
    version: string
    online: boolean
    creator: boolean
    banned: boolean
  }[]
}

export type Request =
  | { do: 'on' | 'off' }
  | { do: 'admin_overview' | 'forget_desk' | 'backup_kept'; desk: string }
  | { do: 'read_code'; text: string }
  | { do: 'add_desk' | 'restore_room'; code: string }
  | { do: 'make_pass'; desk: string; name: string; uses: number; days: number; create: boolean; note: string }
  | { do: 'close_pass'; desk: string; pass: string }
  | { do: 'set_name'; name: string }
  | { do: 'join'; code: string }
  | { do: 'leave' | 'delete_room'; room: string }
  | { do: 'switch_room'; room: string; on: boolean }
  | { do: 'lan_room'; room: string | null }
  | { do: 'find_lan_games'; on: boolean }
  | { do: 'host'; room: string; ports: Port[]; label: string }
  | { do: 'unhost'; game: string }
  | { do: 'create_room'; name: string; desk?: string }
  | { do: 'rules'; room: string; name?: string; admins?: string[]; invite?: Who; remove?: Who; names_by?: Who }
  | { do: 'invite'; room: string; label: string; hours: number }
  | { do: 'cancel_invite'; room: string; invite: string }
  | { do: 'remove_member'; room: string; device: string }
  | { do: 'set_only'; room: string; device: string; only: string[] | null }
  | { do: 'set_machine'; room: string; device: string; machine: boolean }
  | { do: 'set_site'; room: string; name: string; device: string }
  | { do: 'remove_site'; room: string; site: string }
  | { do: 'relay_host'; on: boolean; url: string }
  | AdminChange

/** What the owner of a front desk signs. The service takes it only from a program with admin rights. */
export type AdminChange =
  | { do: 'admin_creators'; desk: string; device: string; allowed: boolean }
  | { do: 'admin_ban'; desk: string; device: string; banned: boolean }
  | { do: 'desk_rules'; desk: string; invites_let_in: boolean }
