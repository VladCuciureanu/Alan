/**
 * Reads QR codes for the tests: from points, or from the pixels of a picture, as a camera would see it straight from the
 * front. It knows nothing of qr.ts: the tables are those of the standard, and each block has to pass its own check.
 */

/** Of level M, from the table of the standard: bytes of error correction in each block, then [blocks, their text bytes]. */
const TABLE: Record<number, [number, ...[number, number][]]> = {
  1: [10, [1, 16]], 2: [16, [1, 28]], 3: [26, [1, 44]], 4: [18, [2, 32]], 5: [24, [2, 43]],
  6: [16, [4, 27]], 7: [18, [4, 31]], 8: [22, [2, 38], [2, 39]], 9: [22, [3, 36], [2, 37]], 10: [26, [4, 43], [1, 44]],
  11: [30, [1, 50], [4, 51]], 12: [22, [6, 36], [2, 37]], 13: [22, [8, 37], [1, 38]], 14: [24, [4, 40], [5, 41]], 15: [24, [5, 41], [5, 42]],
  16: [28, [7, 45], [3, 46]], 17: [28, [10, 46], [1, 47]], 18: [26, [9, 43], [4, 44]], 19: [26, [3, 44], [11, 45]], 20: [26, [3, 41], [13, 42]],
  21: [26, [17, 42]], 22: [28, [17, 46]], 23: [28, [4, 47], [14, 48]], 24: [28, [6, 45], [14, 46]], 25: [28, [8, 47], [13, 48]],
  26: [28, [19, 46], [4, 47]], 27: [28, [22, 45], [3, 46]], 28: [28, [3, 45], [23, 46]], 29: [28, [21, 45], [7, 46]], 30: [28, [19, 47], [10, 48]],
  31: [28, [2, 46], [29, 47]], 32: [28, [10, 46], [23, 47]], 33: [28, [14, 46], [21, 47]], 34: [28, [14, 46], [23, 47]], 35: [28, [12, 47], [26, 48]],
  36: [28, [6, 47], [34, 48]], 37: [28, [29, 46], [14, 47]], 38: [28, [13, 46], [32, 47]], 39: [28, [40, 47], [7, 48]], 40: [28, [18, 47], [31, 48]],
}

const LETTERS = '0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:'
const OVER = ['(r+c)%2', 'r%2', 'c%3', '(r+c)%3', '((r>>1)+(c/3|0))%2', 'r*c%2+r*c%3', '(r*c%2+r*c%3)%2', '((r+c)%2+r*c%3)%2'].map((rule) => new Function('r', 'c', `return (${rule})===0`) as (r: number, c: number) => boolean)

/** Powers of 2 in the field of the error correction. */
const POWER: number[] = [1]
while (POWER.length < 255) POWER.push(POWER.at(-1)! * 2 > 255 ? (POWER.at(-1)! * 2) ^ 285 : POWER.at(-1)! * 2)
const at = (bytes: number[], root: number) => bytes.reduce((sum, byte) => (sum ? POWER[(POWER.indexOf(sum) + root) % 255]! : 0) ^ byte, 0)

export function decode(points: boolean[][]): string {
  const size = points.length
  const version = (size - 17) / 4
  const [extra, ...groups] = TABLE[version] ?? fail(`no version has ${size} points`)
  const finder = ['1111111', '1000001', '1011101', '1011101', '1011101', '1000001', '1111111']
  for (const [top, left] of [[0, 0], [0, size - 7], [size - 7, 0]] as const) {
    finder.forEach((row, r) => [...row].forEach((want, c) => points[top + r]![left + c] === (want === '1') || fail('a corner is wrong')))
  }

  // Both copies of level and pattern, the most important bit first
  const first = [...[0, 1, 2, 3, 4, 5, 7, 8].map((c) => points[8]![c]), ...[7, 5, 4, 3, 2, 1, 0].map((r) => points[r]![8])]
  const second = [...Array.from({ length: 7 }, (_, i) => points[size - 1 - i]![8]), ...Array.from({ length: 8 }, (_, i) => points[8]![size - 8 + i])]
  const [format, copy] = [first, second].map((bits) => bits.reduce((sum, bit) => sum * 2 + Number(bit), 0) ^ 0b101010000010010)
  if (format !== copy) fail('the two copies of the format differ')
  let rest = format!
  for (let bit = 14; bit >= 10; bit--) if ((rest >> bit) & 1) rest ^= 0b10100110111 << (bit - 10)
  if (rest || format! >> 13) fail('the format is wrong')
  const over = OVER[(format! >> 10) & 7]!

  // Everything that is no text
  const used = points.map((row) => row.map(() => false))
  const mark = (top: number, left: number, height: number, width: number) => {
    for (let r = Math.max(0, top); r < Math.min(size, top + height); r++) for (let c = Math.max(0, left); c < Math.min(size, left + width); c++) used[r]![c] = true
  }
  mark(0, 0, 9, 9)
  mark(0, size - 8, 9, 8)
  mark(size - 8, 0, 8, 9)
  mark(6, 0, 1, size)
  mark(0, 6, size, 1)
  if (version >= 7) {
    mark(0, size - 11, 6, 3)
    mark(size - 11, 0, 3, 6)
  }
  // The small squares are found by their looks, on the grid that the last one in the corner and the dotted line give
  const isMark = (r: number, c: number) => [-2, -1, 0, 1, 2].every((dr) => [-2, -1, 0, 1, 2].every((dc) => points[r + dr]?.[c + dc] === (Math.max(Math.abs(dr), Math.abs(dc)) !== 1)))
  if (version > 1) {
    const line = [6]
    for (let c = size - 7; c > 8; c--) if (isMark(6, c) || c === size - 7) line.push(c)
    for (const r of line) {
      for (const c of line) {
        if ((r === 6 && (c === 6 || c === size - 7)) || (r === size - 7 && c === 6)) continue
        if (!isMark(r, c)) fail(`no square at ${r}, ${c}`)
        mark(r - 2, c - 2, 5, 5)
      }
    }
  }

  let bits = ''
  let upward = true
  for (let c = size - 1; c > 0; c -= 2, upward = !upward) {
    if (c === 6) c--
    for (let i = 0; i < size; i++) {
      const r = upward ? size - 1 - i : i
      for (const column of [c, c - 1]) if (!used[r]![column]) bits += points[r]![column] !== over(r, column) ? '1' : '0'
    }
  }
  const dealt = bits.match(/.{8}/g)!.map((byte) => parseInt(byte, 2))
  const blocks = groups.flatMap(([count, length]) => Array.from({ length: count }, () => ({ length, bytes: [] as number[] })))
  const longest = Math.max(...blocks.map((block) => block.length))
  for (let i = 0; i < longest; i++) for (const block of blocks) if (i < block.length) block.bytes.push(dealt.shift()!)
  for (let i = 0; i < extra; i++) for (const block of blocks) block.bytes.push(dealt.shift()!)
  if (dealt.length) fail('bytes are left')
  for (const block of blocks) for (let root = 0; root < extra; root++) if (at(block.bytes, root)) fail('a block is damaged')

  let data = blocks.flatMap((block) => block.bytes.slice(0, block.length)).map((byte) => byte.toString(2).padStart(8, '0')).join('')
  const take = (length: number) => {
    const value = parseInt(data.slice(0, length), 2)
    data = data.slice(length)
    return value
  }
  const text: number[] = []
  while (data.length >= 4) {
    const mode = take(4)
    if (mode === 0) break
    if (mode === 4) {
      for (let left = take(version < 10 ? 8 : 16); left > 0; left--) text.push(take(8))
    } else if (mode === 2) {
      let left = take(version < 10 ? 9 : version < 27 ? 11 : 13)
      for (; left > 1; left -= 2) {
        const pair = take(11)
        text.push(...[Math.floor(pair / 45), pair % 45].map((letter) => LETTERS.charCodeAt(letter)))
      }
      if (left) text.push(LETTERS.charCodeAt(take(6)))
    } else fail(`mode ${mode}`)
  }
  return new TextDecoder('utf-8', { fatal: true }).decode(new Uint8Array(text))
}

/** Finds the code in a picture with a light edge around it, and checks that this edge is as wide as it has to be. */
export function scan({ width, height, data }: { width: number; height: number; data: number[] }) {
  const light = (x: number, y: number) => data[(y * width + x) * 4]! + data[(y * width + x) * 4 + 1]! + data[(y * width + x) * 4 + 2]!
  const dark = (x: number, y: number) => light(x, y) < 384
  const [all, columns] = [Array.from({ length: height }, (_, y) => y), Array.from({ length: width }, (_, x) => x)]
  const rows = all.filter((y) => columns.some((x) => dark(x, y)))
  const across = columns.filter((x) => rows.some((y) => dark(x, y)))
  const [top, bottom, left, right] = [rows[0]!, rows.at(-1)! + 1, across[0]!, across.at(-1)! + 1]
  let corner = 0
  while (dark(left + corner, top)) corner++
  const point = corner / 7
  const size = Math.round((right - left) / point)
  const quiet = Math.min(top, left, height - bottom, width - right) / point
  const points = Array.from({ length: size }, (_, r) => Array.from({ length: size }, (_, c) => dark(Math.floor(left + (c + 0.5) * point), Math.floor(top + (r + 0.5) * point))))
  return { text: decode(points), point, quiet }
}

function fail(why: string): never {
  throw new Error(why)
}
