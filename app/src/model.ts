/** What the service says; the contract is in DESIGN.md, "Service pipe". Optional fields are not in it yet. */

export type Power = 'off' | 'starting' | 'on' | 'stopping'
export type Who = 'owner' | 'admins' | 'members'

export interface Port {
  proto: 'tcp' | 'udp'
  port: number
}

export interface Member {
  id: string
  name: string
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
  on: boolean
  dead: boolean
  expires: number
  role: 'owner' | 'admin' | 'member'
  may: { invite: boolean; remove: boolean; names: boolean; rules: boolean }
  rules?: { invite: Who; remove: Who; names_by: Who }
  members: Member[]
  names: { name: string; full: string; id: string; https: boolean }[]
  hosted: { label: string; by: string; ports: Port[] }[]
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
  hosting: { label: string; room: string; ports: Port[] }[]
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

export interface Overview {
  rooms: { id: string; name: string; created_by: string; members: number; online: number }[]
  devices: {
    id: string
    name: string
    ip: string
    last_seen: number
    version: string
    online: boolean
    creator: boolean
    banned: boolean
  }[]
  names: { name: string; id: string; room: string }[]
}

export type Request =
  | { do: 'on' | 'off' | 'admin_overview' }
  | { do: 'set_name'; name: string }
  | { do: 'join'; code: string }
  | { do: 'leave' | 'delete_room'; room: string }
  | { do: 'switch_room'; room: string; on: boolean }
  | { do: 'lan_room'; room: string | null }
  | { do: 'find_lan_games'; on: boolean }
  | { do: 'host'; room: string; ports: Port[]; label: string }
  | { do: 'unhost'; label: string }
  | { do: 'create_room'; name: string }
  | { do: 'rules'; room: string; name?: string; admins?: string[]; invite?: Who; remove?: Who; names_by?: Who }
  | { do: 'invite'; room: string; label: string; hours: number }
  | { do: 'cancel_invite'; room: string; invite: string }
  | { do: 'remove_member'; room: string; device: string }
  | { do: 'set_only'; room: string; device: string; only: string[] | null }
  | { do: 'set_machine'; room: string; device: string; machine: boolean }
  | { do: 'set_name_entry'; room: string; name: string; device: string | null }
  | { do: 'relay_host'; on: boolean; url: string }
  | AdminChange


/** What the Alan key signs. The service takes it only from a program with admin rights. */
export type AdminChange =
  | { do: 'admin_creators'; device: string; allowed: boolean }
  | { do: 'admin_ban'; device: string; banned: boolean }
  | { do: 'admin_names'; name: string; device: string | null; room: string | null }
