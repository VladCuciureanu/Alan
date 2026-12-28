import type { Port } from './model.ts'

export interface Game {
  id: string
  name: string
  /** Missing: the game picks a port each time and shows it. */
  ports?: Port[]
}

const both = (port: number): Port[] => [
  { proto: 'tcp', port },
  { proto: 'udp', port },
]

/** The usual ports, from each game's own wiki or manual. */
export const games: Game[] = [
  { id: 'openttd', name: 'OpenTTD', ports: both(3979) },
  { id: 'minecraft-lan', name: 'Minecraft Java' },
  { id: 'minecraft-server', name: 'Minecraft Java', ports: [{ proto: 'tcp', port: 25565 }] },
  { id: 'terraria', name: 'Terraria', ports: [{ proto: 'tcp', port: 7777 }] },
  { id: 'factorio', name: 'Factorio', ports: [{ proto: 'udp', port: 34197 }] },
  { id: 'stardew', name: 'Stardew Valley', ports: [{ proto: 'udp', port: 24642 }] },
  {
    id: 'valheim',
    name: 'Valheim',
    ports: [
      { proto: 'udp', port: 2456 },
      { proto: 'udp', port: 2457 },
    ],
  },
]

/** File sharing, remote desktop and remote control of Windows. The service refuses them as well. */
const NEVER = [135, 137, 138, 139, 445, 3389, 5985, 5986]
const MOST = 16

/** "7777, 2456-2457" */
export function parsePorts(text: string): number[] | 'bad' | 'never' {
  const ports = new Set<number>()
  for (const part of text.split(/[\s,;]+/).filter(Boolean)) {
    const match = /^(\d{1,5})(?:-(\d{1,5}))?$/.exec(part)
    if (!match) return 'bad'
    const first = Number(match[1])
    const last = Number(match[2] ?? match[1])
    if (first < 1 || last > 65535 || last < first || last - first >= MOST) return 'bad'
    for (let port = first; port <= last; port++) ports.add(port)
  }
  if (ports.size === 0 || ports.size > MOST) return 'bad'
  return [...ports].some((port) => NEVER.includes(port)) ? 'never' : [...ports]
}

/** The port that friends type into the game: the first one. */
export function address(ip: string, ports: Port[]) {
  return ports[0] ? `${ip}:${ports[0].port}` : ip
}

/** Names of rooms and of their entries, made from what somebody types. */
export function toSlug(text: string) {
  return text
    .normalize('NFD')
    .replace(/\p{M}/gu, '')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .slice(0, 32)
    .replace(/^-+|-+$/g, '')
}
