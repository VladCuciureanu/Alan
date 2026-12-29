import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { test } from 'node:test'

/** Pieces that have a function of their own, and the only file that may write them out. */
const PIECES: [string, RegExp][] = [
  ['parts.ts', /class: '(?:part|what|actions|help|hint|field|radios|toggle|pageHead)'/],
  ['parts.ts', /h\(\s*'(?:form|select|section', \{ class: 'part)'?/],
  ['menu.ts', /class: 'more'|'aria-haspopup':/],
]

test('pages are made of the shared pieces', () => {
  const folder = new URL('./', import.meta.url)
  const found = readdirSync(folder)
    .filter((file) => file.endsWith('.ts') && !file.endsWith('.test.ts'))
    .flatMap((file) =>
      readFileSync(new URL(file, folder), 'utf8')
        .split('\n')
        .flatMap((line, at) => PIECES.filter(([home, piece]) => file !== home && piece.test(line)).map(() => `${file}:${at + 1} ${line.trim()}`)),
    )
  assert.deepEqual(found, [])
})
