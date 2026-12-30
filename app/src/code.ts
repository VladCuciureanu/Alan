/** What an invite, a pass and the like look like. What is in one says the service (`read_code`); this is for the eye only. */
const ALPHABET = '0123456789ABCDEFGHJKMNPQRSTVWXYZ'
export const KINDS = { 0x03: 'invite', 0x23: 'pass', 0x33: 'setup', 0x43: 'room_backup', 0x53: 'owner_backup' } as const
export type Kind = (typeof KINDS)[keyof typeof KINDS]
/** Two keys of 32 bytes or more; the first Alan's invites ended there. */
const LEAST = Math.ceil((67 * 8) / 5)
const MOST = 1000
/** Of anything that is pasted or in a file. */
export const LONGEST = 4096

export interface Code {
  /** Missing for a code that only another version of Alan can read. The service says which one is too old. */
  kind?: Kind
  /** Of an invite. */
  room?: string
}

/** The code of a link, or the bare code. */
export function bareCode(pasted: string) {
  const text = pasted.trim()
  return text.slice(text.lastIndexOf('#') + 1).trim()
}

/** Whether a code is whole, however people paste it: the web link, the app's link or the bare code. */
export function parseCode(pasted: string): Code | null {
  const code = bareCode(pasted)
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
  const [first = 0, ...rest] = bytes
  if (first === 0 || first >= 0x60) return null
  const kind = (KINDS as Record<number, Kind>)[first]
  if (kind !== 'invite') return { kind }
  return { kind, room: rest.slice(0, 32).map((byte) => byte.toString(16).padStart(2, '0')).join('') }
}

/** What is in a file or a link that Alan was given. */
export type Given = { text: string; file: boolean }

const ENDING = /\.alan$/i

/** Reads the one file that was dropped or chosen, and nothing of any other. */
export async function readFiles(files: File[]): Promise<Given | 'fileOne' | 'fileBad'> {
  const [file] = files
  if (!file || files.length > 1) return 'fileOne'
  if (!ENDING.test(file.name) || file.size > LONGEST) return 'fileBad'
  try {
    // A folder may be called so, too, and cannot be read
    const text = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(await file.arrayBuffer())
    return { text, file: true }
  } catch {
    return 'fileBad'
  }
}
