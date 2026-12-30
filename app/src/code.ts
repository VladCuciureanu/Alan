const ALPHABET = '0123456789ABCDEFGHJKMNPQRSTVWXYZ'
/** Kind, room, the invite's key, the front desk's key, its address and a checksum, which the service checks. */
const KIND = 3
/** The first Alan's invites end before the front desk. */
const LEAST = Math.ceil((67 * 8) / 5)
const MOST = 1000

export interface Invite {
  /** In groups of five. */
  code: string
  /** Empty for a code that only another version of Alan can read. The service says which one is too old. */
  room: string
}

/** Reads an invite as people paste it: the web link, the app's link or the bare code. */
export function parseInvite(pasted: string): Invite | null {
  const text = pasted.trim()
  const bare = text.includes('#') ? text.slice(text.lastIndexOf('#') + 1) : text
  const code = bare
    .toUpperCase()
    .replace(/[\s-]/g, '')
    .replace(/O/g, '0')
    .replace(/[IL]/g, '1')
  if (code.length < LEAST || code.length > MOST || [...code].some((letter) => !ALPHABET.includes(letter))) return null

  const bytes: number[] = []
  let bits = 0
  let count = 0
  for (const letter of code) {
    bits = ((bits << 5) | ALPHABET.indexOf(letter)) & 0xfff
    count += 5
    if (count >= 8) {
      count -= 8
      bytes.push((bits >> count) & 0xff)
    }
  }
  const kind = bytes[0]!
  if (kind < 1 || kind >= 64) return null
  const room = bytes.slice(1, 33).map((byte) => byte.toString(16).padStart(2, '0'))
  return { code: code.match(/.{1,5}/g)!.join('-'), room: kind === KIND ? room.join('') : '' }
}
