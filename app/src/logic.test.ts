import assert from 'node:assert/strict'
import { test } from 'node:test'
import { parsePorts, toSlug } from './games.ts'
import { bareCode, parseCode, readFiles } from './code.ts'
import { en } from './text/en.ts'
import { ro } from './text/ro.ts'

const room = Array.from({ length: 32 }, (_, i) => i.toString(16).padStart(2, '0')).join('')

function encode(bytes: number[]) {
  const alphabet = '0123456789ABCDEFGHJKMNPQRSTVWXYZ'
  const bits = bytes.map((byte) => byte.toString(2).padStart(8, '0')).join('')
  return bits.match(/.{1,5}/g)!.map((group) => alphabet[parseInt(group.padEnd(5, '0'), 2)]).join('')
}

test('a code is read from a link, an app link and by itself', () => {
  const bytes = [3, ...Array.from({ length: 32 }, (_, i) => i), ...Array(64).fill(0), ...new TextEncoder().encode('desk.example.com'), 0, 0]
  const full = encode(bytes)
  const grouped = full.match(/.{1,5}/g)!.join('-')
  for (const text of [full, grouped.toLowerCase(), `https://desk.example.com/i#${grouped}`, ` alan://join#${full}\n`, full.replace(/0/g, 'o').replace(/1/g, 'l')]) {
    assert.deepEqual(parseCode(text), { kind: 'invite', room }, text)
  }
  assert.equal(bareCode(` https://desk.example.com/i#${grouped}\r\n`), grouped)
  for (const text of ['', 'hello', full.slice(0, 100), full.repeat(8), 'U' + full.slice(1), 'https://example.com/', encode([0x63, ...bytes.slice(1)])]) {
    assert.equal(parseCode(text), null, text)
  }
  for (const [first, kind] of [[0x23, 'pass'], [0x33, 'setup'], [0x43, 'room_backup'], [0x53, 'owner_backup']] as const) {
    assert.deepEqual(parseCode(encode([first, ...bytes.slice(1)])), { kind })
  }
  // Whether this Alan or the code is too old, the service says
  for (const first of [1, 4, 0x24]) assert.deepEqual(parseCode(encode([first, ...bytes.slice(1)])), { kind: undefined })
})

test('only one small file with the right ending is read', async () => {
  const file = (name: string, content: BlobPart) => new File([content], name)
  assert.deepEqual(await readFiles([file('Vlads front desk.alan', 'https://x\n')]), { text: 'https://x\n', file: true })
  assert.deepEqual(await readFiles([file('A.ALAN', 'a'.repeat(4096))]), { text: 'a'.repeat(4096), file: true })
  assert.equal(await readFiles([]), 'fileOne')
  assert.equal(await readFiles([file('a.alan', 'a'), file('b.alan', 'b')]), 'fileOne')
  for (const bad of [file('a.txt', 'a'), file('alan', 'a'), file('a.alan.exe', 'a'), file('a.alan', 'a'.repeat(4097)), file('a.alan', new Uint8Array([0x89, 0x50, 0xff]))]) {
    assert.equal(await readFiles([bad]), 'fileBad', bad.name)
  }
})

test('ports', () => {
  assert.deepEqual(parsePorts('7777'), [7777])
  assert.deepEqual(parsePorts('2456-2458, 7777 7777'), [2456, 2457, 2458, 7777])
  for (const text of ['', '0', '65536', '10-9', '1-65535', 'abc', '-5', '1.5']) assert.equal(parsePorts(text), 'bad', text)
  for (const text of ['445', '3389', '130-140', '80,5985']) assert.equal(parsePorts(text), 'never', text)
})

test('names of rooms', () => {
  assert.equal(toSlug('  Casa lui Ștefan! '), 'casa-lui-stefan')
  assert.equal(toSlug('李'), '')
  assert.equal(toSlug('a'.repeat(31) + ' b'), 'a'.repeat(31))
})

test('both languages have the same texts with the same gaps', () => {
  assert.deepEqual(Object.keys(ro).sort(), Object.keys(en).sort())
  const gaps = (text: string) => [...new Set(text.match(/\{\w+\}/g))].sort()
  for (const key of Object.keys(en) as (keyof typeof en)[]) {
    const [english, romanian] = [en[key], ro[key]]
    assert.equal(typeof romanian, typeof english, key)
    if (typeof english === 'string') assert.deepEqual(gaps(romanian as string), gaps(english), key)
    else assert.deepEqual(Object.keys(romanian).sort(), ['few', 'one', 'other'], key)
    // The old letters with a cedilla look right in some fonts only
    assert.doesNotMatch(JSON.stringify(romanian), /[şţŞŢ]/, key)
  }
})
