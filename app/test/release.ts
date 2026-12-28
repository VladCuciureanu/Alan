/**
 * node test/release.ts: the finished program never talks to a pipe that an ordinary program owns. Needs a release build,
 * and a PC without Alan's service. Opens windows for a few seconds.
 */
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { look, run, stop, target, tidy } from './program.ts'

const program = `${target}/release/Alan.exe`
const fake = `${target}/debug/examples/fake-service.exe`
const ready = (service: ReturnType<typeof run>) =>
  new Promise<void>((done, fail) => {
    service.stdout.once('data', () => done())
    service.once('exit', () => fail(new Error('the pipe is taken: is Alan installed or running?')))
  })

/** The window's text once it has given up on the service. */
async function answerWith(pipe: string) {
  const service = run(fake, pipe, 'friends')
  const running = [service]
  try {
    await ready(service)
    const app = run(program, pipe)
    running.push(app)
    const { browser, page } = await look(app)
    const text = await page.locator('.note p').first().innerText()
    const rooms = await page.locator('.room').count()
    await browser.close()
    return { text, rooms }
  } finally {
    for (const one of running.reverse()) await stop(one)
  }
}

try {
  assert.equal(readFileSync(program).includes('ALAN_PIPE'), false)
  console.log('ok      the variable is not in the program')

  const other = await answerWith(`\\\\.\\pipe\\alan-release-${process.pid}`)
  assert.match(other.text, /A part of Alan is missing on this PC/)
  assert.equal(other.rooms, 0)
  console.log('ok      a pipe named by the variable is ignored')

  const own = await answerWith('\\\\.\\pipe\\alan')
  assert.match(own.text, /Another program pretends to be a part of Alan/)
  assert.equal(own.rooms, 0)
  console.log('ok      an ordinary program behind the right name is refused')
} finally {
  await tidy()
}
