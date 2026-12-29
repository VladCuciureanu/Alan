/**
 * node test/live.ts: the real program (built as in program.ts) with the stand-in service, on
 * Windows. Opens windows for a few seconds.
 */
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { invite } from './browser.ts'
import { ended, look, run, stop, target, tidy, wait } from './program.ts'

const program = `${target}/debug/alan-app.exe`

// Without a service
{
  const app = run(program, `\\\\.\\pipe\\alan-nobody-${process.pid}`)
  const { browser, page } = await look(app)
  // The second where Alan itself is installed
  await page.getByText(/A part of Alan is missing on this PC|Alan’s background part didn’t start/).waitFor({ timeout: 20_000 })
  await browser.close()
  await stop(app)
  console.log('ok      says that the service is missing')
}

const pipe = `\\\\.\\pipe\\alan-live-${process.pid}`
const service = run(`${target}/debug/examples/fake-service.exe`, pipe, 'friends')
await new Promise((ready) => service.stdout.once('data', ready))
const app = run(program, pipe)
try {
  const { browser, page } = await look(app)
  const problems: string[] = []
  page.on('console', (message) => message.type() === 'error' && problems.push(message.text()))
  page.on('pageerror', (error) => problems.push(error.message))
  await page.getByText('You’re not connected').waitFor()
  await page.reload()
  await page.click('#power')
  await page.getByText('You’re connected').waitFor()
  console.log('ok      connects, also after a reload')

  const refused = await page.evaluate(async () => {
    const { invoke } = (window as unknown as { __TAURI_INTERNALS__: { invoke: (name: string, args?: object) => Promise<unknown> } }).__TAURI_INTERNALS__
    const attempt = (name: string, args?: object) => invoke(name, args).then(() => 'allowed', (error) => JSON.stringify(error))
    const box = document.createElement('div')
    let html = 'allowed'
    try {
      box.innerHTML = '<b>x</b>'
    } catch {
      html = 'refused'
    }
    return {
      html,
      command: await attempt('request', { request: { do: 'shell', command: 'calc' } }),
      name: await attempt('open_name', { name: 'example.com', https: true }),
      window: await attempt('plugin:window|close', { label: 'main' }),
      fetch: await fetch('https://example.com/').then(() => 'allowed', () => 'refused'),
    }
  })
  assert.equal(refused.html, 'refused')
  assert.match(refused.command, /unknown variant/)
  assert.match(refused.name, /not_alan/)
  assert.match(refused.window, /not allowed/)
  assert.equal(refused.fetch, 'refused')
  problems.length = 0
  console.log('ok      refuses HTML from text, unknown commands, other addresses and other sites')

  const second = run(program, pipe, `alan://join#${invite()}`)
  assert.equal(await ended(second), 0)
  await page.waitForSelector('dialog[open]')
  assert.match(await page.inputValue('#invite'), /^04000/)
  await wait(500)
  assert.equal(await page.getByText('summer-house').count(), 0)
  await page.getByRole('button', { name: 'Join', exact: true }).click()
  await page.getByText('Welcome to summer-house').waitFor()
  console.log('ok      a second start passes its link on, and only the click joins')

  if (process.argv[2]) await page.screenshot({ path: process.argv[2] })
  assert.deepEqual(problems, [])

  // Closing the window politely, as its cross does
  await browser.close()
  execFileSync('taskkill', ['/pid', String(app.pid)])
  assert.equal(await ended(app), 0)
  console.log('ok      the program ends with its window')
} finally {
  await stop(app)
  await stop(service)
  await tidy()
}
