/**
 * node test/live.ts: the real program (a debug build with `--features custom-protocol`) with the stand-in service, on
 * Windows. Opens windows for a few seconds.
 */
import assert from 'node:assert/strict'
import { type ChildProcess, execFileSync, spawn } from 'node:child_process'
import { existsSync, mkdtempSync, rmSync } from 'node:fs'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { chromium } from 'playwright-core'
import { invite } from './browser.ts'

const folder = `${process.env.CARGO_TARGET_DIR ?? '../target'}/debug`
const program = `${folder}/alan-app.exe`
/** A free one: a fixed port may belong to another browser. */
const PORT = await new Promise<number>((done) => {
  const server = createServer().listen(0, '127.0.0.1', () => {
    const { port } = server.address() as { port: number }
    server.close(() => done(port))
  })
})
const data = mkdtempSync(join(tmpdir(), 'alan-live-'))
const environment = (pipe?: string) => ({
  ...process.env,
  WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}`,
  WEBVIEW2_USER_DATA_FOLDER: data,
  ...(pipe ? { ALAN_PIPE: pipe } : {}),
})
const ended = (child: ChildProcess) => new Promise<number | null>((done) => child.once('exit', done))
const wait = (ms: number) => new Promise((done) => setTimeout(done, ms))

/** With its web view, which would hold the program's folder. */
async function stop(app: ChildProcess) {
  if (app.exitCode !== null) return
  const end = ended(app)
  execFileSync('taskkill', ['/pid', String(app.pid), '/t', '/f'])
  await end
}

async function look(app: ChildProcess) {
  for (let i = 0; i < 50 && app.exitCode === null; i++) {
    const browser = await chromium.connectOverCDP(`http://127.0.0.1:${PORT}`).catch(() => null)
    const page = browser?.contexts()[0]?.pages().find((one) => one.url().includes('tauri.localhost'))
    if (browser && page) return { browser, page }
    await browser?.close()
    await wait(200)
  }
  throw new Error('no window')
}

// Without a service: nothing named Alan is installed
{
  const app = spawn(program, { env: environment() })
  const { browser, page } = await look(app)
  await page.getByText('A part of Alan is missing on this PC.').waitFor()
  await browser.close()
  await stop(app)
  console.log('ok      says that the service is missing')
}

const pipe = `\\\\.\\pipe\\alan-live-${process.pid}`
const service = spawn(`${folder}/examples/fake-service.exe`, ['friends'], { env: environment(pipe), stdio: ['ignore', 'pipe', 'inherit'] })
await new Promise((ready) => service.stdout.once('data', ready))
const app = spawn(program, { env: environment(pipe) })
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
  assert.match(refused.name, /bad_name/)
  assert.match(refused.window, /not allowed/)
  assert.equal(refused.fetch, 'refused')
  problems.length = 0
  console.log('ok      refuses HTML from text, unknown commands, other addresses and other sites')

  const second = spawn(program, [`alan://join#${invite()}`], { env: environment(pipe) })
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
  service.kill()
  // The web view lets go of its folder a little later
  for (let i = 0; i < 20 && existsSync(data); i++) {
    await wait(500)
    try {
      rmSync(data, { recursive: true, force: true })
    } catch {}
  }
}
