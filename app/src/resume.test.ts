import assert from 'node:assert/strict'
import { test } from 'node:test'
import { forgetOn, noteOn, takeNote } from './resume.ts'

const kept = new Map<string, string>()
Object.assign(globalThis, {
  localStorage: { getItem: (key: string) => kept.get(key) ?? null, setItem: (key: string, value: string) => kept.set(key, value), removeItem: (key: string) => kept.delete(key) },
})

test('Alan switches on again once, right after an update', (context) => {
  context.mock.timers.enable({ apis: ['Date'], now: 1_800_000_000_000 })
  assert.equal(takeNote('0.4.0'), false)
  noteOn('0.3.3')
  context.mock.timers.tick(60_000)
  assert.equal(takeNote('0.4.0'), true)
  assert.equal(takeNote('0.4.0'), false)

  // The same version: the update did not come about
  noteOn('0.3.3')
  assert.equal(takeNote('0.3.3'), false)
  assert.equal(takeNote('0.4.0'), false)

  noteOn('0.3.3')
  context.mock.timers.tick(6 * 60_000)
  assert.equal(takeNote('0.4.0'), false)

  // Somebody has set the clock back
  noteOn('0.3.3')
  context.mock.timers.setTime(1_700_000_000_000)
  assert.equal(takeNote('0.4.0'), false)

  noteOn('0.3.3')
  forgetOn()
  assert.equal(takeNote('0.4.0'), false)
  for (const nonsense of ['x', 'null', '{}']) {
    kept.set('on-before-update', nonsense)
    assert.equal(takeNote('0.4.0'), false, nonsense)
  }
})
