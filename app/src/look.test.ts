import assert from 'node:assert/strict'
import { test } from 'node:test'

// look.ts reads the user's choices when it is loaded
Object.assign(globalThis, { localStorage: { getItem: () => null }, document: { documentElement: {} }, matchMedia: () => ({}), window: {}, location: { search: '' } })
const { tint } = await import('./look.ts')

test('takes hue and strength from a color', () => {
  assert.equal(tint('#0078d4')!.hue, 251)
  assert.equal(tint('#ff0000')!.hue, 29)
  assert.equal(tint('#ff0000')!.strength, 1.25)
  assert.ok(tint('#808080')!.strength < 0.01)
  assert.equal(tint('red'), null)
  assert.equal(tint(''), null)
})
