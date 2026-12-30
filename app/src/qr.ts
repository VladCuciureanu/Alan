/** A link as a QR code (ISO 18004), made here: the link is as good as a key, so no other program or service sees it. */

/** Dark points, row by row. */
export type Points = boolean[][]

/** Level M, for versions 1 to 40: error correction bytes of each block, and the number of blocks. */
const CORRECTION = [10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26, 26, 26, 26, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28]
const BLOCKS = [1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16, 17, 17, 18, 20, 21, 23, 25, 26, 28, 29, 31, 33, 35, 37, 38, 40, 43, 45, 47, 49]
/** What fits into two letters for 11 bits. A link's code consists of these, so the picture gets a third smaller. */
const LETTERS = '0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:'

const sizeOf = (version: number) => 17 + 4 * version

/** Where the small squares are, in both directions. */
export function alignment(version: number): number[] {
  if (version === 1) return []
  const count = Math.floor(version / 7) + 2
  const step = Math.floor((version * 8 + count * 3 + 5) / (count * 4 - 4)) * 2
  return [6, ...Array.from({ length: count - 1 }, (_, i) => sizeOf(version) - 7 - (count - 2 - i) * step)]
}

/** All bytes of a version, for the text and for error correction. */
function capacity(version: number) {
  const marks = alignment(version).length
  const alignments = marks && 25 * marks * marks - 10 * marks - 55
  const points = (16 * version + 128) * version + 64 - alignments - (version >= 7 ? 36 : 0)
  return points >> 3
}

interface Part {
  mode: number
  /** Letters for one mode, bytes for the other. */
  length: number
  countBits: (version: number) => number
  bits: string
}

const binary = (value: number, length: number) => value.toString(2).padStart(length, '0')

function parts(text: string): Part[] {
  // The end of a link is its code
  const end = /[0-9A-Z-]*$/.exec(text)![0]
  const start = new TextEncoder().encode(text.slice(0, text.length - end.length))
  const pairs = end.match(/..?/g) ?? []
  const value = (pair: string) => [...pair].reduce((sum, letter) => sum * 45 + LETTERS.indexOf(letter), 0)
  const all: Part[] = [
    { mode: 4, length: start.length, countBits: (version) => (version < 10 ? 8 : 16), bits: [...start].map((byte) => binary(byte, 8)).join('') },
    { mode: 2, length: end.length, countBits: (version) => (version < 10 ? 9 : version < 27 ? 11 : 13), bits: pairs.map((pair) => binary(value(pair), pair.length === 2 ? 11 : 6)).join('') },
  ]
  return all.filter((part) => part.length > 0)
}

/** Multiplication in the field that the error correction works in. */
function times(x: number, y: number) {
  let product = 0
  for (let bit = 7; bit >= 0; bit--) {
    product = (product << 1) ^ ((product >> 7) * 0x11d)
    if ((y >> bit) & 1) product ^= x
  }
  return product
}

function divisor(degree: number) {
  const result = [...Array<number>(degree - 1).fill(0), 1]
  let root = 1
  for (let i = 0; i < degree; i++) {
    for (let j = 0; j < degree; j++) result[j] = times(result[j]!, root) ^ (result[j + 1] ?? 0)
    root = times(root, 2)
  }
  return result
}

function correction(data: number[], by: number[]) {
  const rest = by.map(() => 0)
  for (const byte of data) {
    const factor = byte ^ rest.shift()!
    rest.push(0)
    by.forEach((value, i) => (rest[i]! ^= times(value, factor)))
  }
  return rest
}

/** Cut into blocks, each with its error correction, and dealt out like cards. */
function interleave(data: number[], version: number) {
  const [blocks, extra, all] = [BLOCKS[version - 1]!, CORRECTION[version - 1]!, capacity(version)]
  const short = Math.floor(all / blocks) - extra
  const long = all % blocks
  const by = divisor(extra)
  let at = 0
  const cut = Array.from({ length: blocks }, (_, i) => data.slice(at, (at += short + (i >= blocks - long ? 1 : 0))))
  const deal = (hands: number[][], length: number) => Array.from({ length }, (_, i) => hands.flatMap((hand) => hand[i] ?? [])).flat()
  return [...deal(cut, short + 1), ...deal(cut.map((one) => correction(one, by)), extra)]
}

/** Bytes for the smallest version that holds the text. */
function encode(text: string) {
  const all = parts(text)
  for (let version = 1; version <= 40; version++) {
    const room = (capacity(version) - CORRECTION[version - 1]! * BLOCKS[version - 1]!) * 8
    let bits = all.map((part) => binary(part.mode, 4) + binary(part.length, part.countBits(version)) + part.bits).join('')
    if (bits.length > room) continue
    bits += '0'.repeat(Math.min(4, room - bits.length))
    bits += '0'.repeat(-bits.length & 7)
    const data = bits.match(/.{8}/g)!.map((byte) => parseInt(byte, 2))
    for (let fill = 0xec; data.length < room / 8; fill ^= 0xec ^ 0x11) data.push(fill)
    return { version, bytes: interleave(data, version) }
  }
  throw new Error('too long for a QR code')
}

export const MASKS: ((x: number, y: number) => boolean)[] = [
  (x, y) => (x + y) % 2 === 0,
  (_, y) => y % 2 === 0,
  (x) => x % 3 === 0,
  (x, y) => (x + y) % 3 === 0,
  (x, y) => (Math.floor(x / 3) + Math.floor(y / 2)) % 2 === 0,
  (x, y) => ((x * y) % 2) + ((x * y) % 3) === 0,
  (x, y) => (((x * y) % 2) + ((x * y) % 3)) % 2 === 0,
  (x, y) => (((x + y) % 2) + ((x * y) % 3)) % 2 === 0,
]

/** A number with its own error correction behind it. */
function guarded(value: number, length: number, generator: number) {
  let rest = value
  const top = 31 - Math.clz32(generator)
  for (let i = 0; i < length; i++) rest = (rest << 1) ^ ((rest >> (top - 1)) * generator)
  return (value << length) | rest
}

/** `mask`: which of the eight patterns lies over it. Without one, the one that is easiest to scan. */
export function qr(text: string, mask?: number): Points {
  const { version, bytes } = encode(text)
  const size = sizeOf(version)
  const points: Points = Array.from({ length: size }, () => Array<boolean>(size).fill(false))
  const fixed: Points = points.map((row) => [...row])
  const set = (x: number, y: number, dark: boolean) => {
    if (!points[y] || x < 0 || x >= size) return
    points[y][x] = dark
    fixed[y]![x] = true
  }
  const square = (x: number, y: number, reach: number, light: number[]) => {
    for (let dy = -reach; dy <= reach; dy++) for (let dx = -reach; dx <= reach; dx++) set(x + dx, y + dy, !light.includes(Math.max(Math.abs(dx), Math.abs(dy))))
  }

  for (let i = 0; i < size; i++) {
    set(6, i, i % 2 === 0)
    set(i, 6, i % 2 === 0)
  }
  for (const [x, y] of [[3, 3], [size - 4, 3], [3, size - 4]] as const) square(x, y, 4, [2, 4])
  const marks = alignment(version)
  const corner = (x: number, y: number) => (x === 6 && y === 6) || (x === 6 && y === size - 7) || (x === size - 7 && y === 6)
  for (const x of marks) for (const y of marks) if (!corner(x, y)) square(x, y, 2, [1])
  if (version >= 7) {
    const bits = guarded(version, 12, 0x1f25)
    for (let i = 0; i < 18; i++) {
      const [a, b] = [size - 11 + (i % 3), Math.floor(i / 3)]
      set(a, b, ((bits >> i) & 1) === 1)
      set(b, a, ((bits >> i) & 1) === 1)
    }
  }
  /** Level M is 0 there. */
  const format = (mask: number) => {
    const bits = guarded(mask, 10, 0x537) ^ 0x5412
    const bit = (i: number) => ((bits >> i) & 1) === 1
    for (let i = 0; i < 15; i++) {
      // Around the first corner, past the dotted lines, and once more at the other two
      if (i < 8) set(8, i < 6 ? i : i + 1, bit(i))
      else set(i === 8 ? 7 : 14 - i, 8, bit(i))
      if (i < 8) set(size - 1 - i, 8, bit(i))
      else set(8, size - 15 + i, bit(i))
    }
    set(8, size - 8, true)
  }
  format(0)

  // Up and down in columns of two, from the right
  let at = 0
  for (let right = size - 1; right > 0; right -= 2) {
    if (right === 6) right = 5
    const up = ((right + 1) & 2) === 0
    for (let step = 0; step < size; step++) {
      const y = up ? size - 1 - step : step
      for (const x of [right, right - 1]) {
        if (fixed[y]![x]) continue
        points[y]![x] = at < bytes.length * 8 && ((bytes[at >> 3]! >> (7 - (at & 7))) & 1) === 1
        at++
      }
    }
  }

  const lay = (mask: number) => {
    format(mask)
    return points.map((row, y) => row.map((dark, x) => dark !== (!fixed[y]![x] && MASKS[mask]!(x, y))))
  }
  if (mask !== undefined) return lay(mask)
  const all = MASKS.map((_, i) => lay(i))
  const worth = all.map(penalty)
  return all[worth.indexOf(Math.min(...worth))]!
}

/** How hard it is to scan: long lines, squares, what looks like a corner, and too much of one color. */
function penalty(points: Points) {
  const size = points.length
  const rows = points.map((row) => row.map(Number).join(''))
  const columns = rows.map((_, x) => rows.map((row) => row[x]).join(''))
  let sum = 0
  for (const line of [...rows, ...columns]) {
    for (const [run] of line.matchAll(/0{5,}|1{5,}/g)) sum += run.length - 2
    sum += 40 * [...`0000${line}0000`.matchAll(/(?=00001011101|10111010000)/g)].length
  }
  for (let y = 1; y < size; y++) for (let x = 1; x < size; x++) if (new Set([rows[y]![x], rows[y]![x - 1], rows[y - 1]![x], rows[y - 1]![x - 1]]).size === 1) sum += 3
  const dark = rows.join('').replaceAll('0', '').length
  return sum + 10 * Math.floor(Math.abs((dark * 20) / (size * size) - 10))
}
