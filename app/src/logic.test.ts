import assert from 'node:assert/strict'
import { test } from 'node:test'
import { parsePorts, toSlug } from './games.ts'
import { parseInvite } from './invite.ts'
import { en } from './text/en.ts'
import { ro } from './text/ro.ts'

const room = Array.from({ length: 32 }, (_, i) => i.toString(16).padStart(2, '0')).join('')

function encode(bytes: number[]) {
  const alphabet = '0123456789ABCDEFGHJKMNPQRSTVWXYZ'
  const bits = bytes.map((byte) => byte.toString(2).padStart(8, '0')).join('')
  return bits.match(/.{1,5}/g)!.map((group) => alphabet[parseInt(group.padEnd(5, '0'), 2)]).join('')
}

test('an invite is read from a link, an app link and a bare code', () => {
  const bytes = [3, ...Array.from({ length: 32 }, (_, i) => i), ...Array(64).fill(0), ...new TextEncoder().encode('desk.example.org'), 0, 0]
  const full = encode(bytes)
  const grouped = full.match(/.{1,5}/g)!.join('-')
  for (const text of [full, grouped.toLowerCase(), `https://x.workers.dev/i#${grouped}`, ` alan://join#${full}\n`, full.replace(/0/g, 'o').replace(/1/g, 'l')]) {
    assert.deepEqual(parseInvite(text), { code: grouped, room }, text)
  }
  for (const text of ['', 'hello', full.slice(0, 100), full.repeat(6), 'U' + full.slice(1), 'https://example.com/', encode([0x43, ...bytes.slice(1)])]) {
    assert.equal(parseInvite(text), null, text)
  }
  // Whether this Alan or the invite is too old, the service says
  for (const kind of [1, 4]) assert.equal(parseInvite(encode([kind, ...bytes.slice(1)]))?.room, '')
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
