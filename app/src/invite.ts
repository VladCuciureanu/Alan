const ALPHABET = '0123456789ABCDEFGHJKMNPQRSTVWXYZ'
/** Version, room, key and checksum: 67 bytes. The service checks the checksum. */
const LENGTH = Math.ceil((67 * 8) / 5)

export interface Invite {
  /** In groups of five. */
  code: string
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
  if (code.length !== LENGTH || [...code].some((letter) => !ALPHABET.includes(letter))) return null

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
  if (bytes[0] !== 1) return null
  const room = bytes.slice(1, 33).map((byte) => byte.toString(16).padStart(2, '0'))
  return { code: code.match(/.{1,5}/g)!.join('-'), room: room.join('') }
}
