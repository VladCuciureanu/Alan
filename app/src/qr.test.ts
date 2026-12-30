import assert from 'node:assert/strict'
import { test } from 'node:test'
import { decode } from '../test/scan.ts'
import { alignment, qr } from './qr.ts'

const link = (letters: number) => `https://desk.example.com/i#${'0C4HK-7ZQ2M-'.repeat(200).slice(0, letters)}`

test('a QR code holds the whole link, whatever its length', () => {
  for (const letters of [0, 1, 2, 60, 163, 198, 237, 500, 862, 1500, 2300]) assert.equal(decode(qr(link(letters))), link(letters), String(letters))
  for (const text of ['https://desk.example.com/i#', 'A', 'ă ș', 'https://[::1]:8443/i#AB-C']) assert.equal(decode(qr(text)), text)
})

test('every pattern can be laid over it', () => {
  for (let mask = 0; mask < 8; mask++) assert.equal(decode(qr(link(200), mask)), link(200), String(mask))
})

test('a usual invite and pass stay small enough for a narrow window', () => {
  // With the quiet zone and four pixels for each point, 268 of the 271 that a dialog has
  for (const letters of [198, 237]) assert.ok(qr(link(letters)).length + 8 <= 67, String(qr(link(letters)).length))
})

test('the small squares are where the standard has them', () => {
  assert.deepEqual([1, 2, 7, 14, 22, 32, 36, 39, 40].map(alignment), [
    [],
    [6, 18],
    [6, 22, 38],
    [6, 26, 46, 66],
    [6, 26, 50, 74, 98],
    [6, 34, 60, 86, 112, 138],
    [6, 24, 50, 76, 102, 128, 154],
    [6, 26, 54, 82, 110, 138, 166],
    [6, 30, 58, 86, 114, 142, 170],
  ])
})

test('a text that is too long is refused', () => {
  assert.throws(() => qr('x'.repeat(3000)), /too long/)
})
