/**
 * Starts the real program and reaches into its window. Its web view gets a folder and a debugging port of its own.
 * Build it with an identifier of its own, because an Alan that is open takes over from a second one with the same:
 *
 *     TAURI_CONFIG='{"identifier":"alan.app.test"}' cargo build -p alan-app --features custom-protocol
 */
import { type ChildProcess, execFileSync, spawn } from 'node:child_process'
import { existsSync, mkdtempSync, rmSync } from 'node:fs'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { chromium } from 'playwright-core'

export const target = process.env.CARGO_TARGET_DIR ?? '../target'
export const wait = (ms: number) => new Promise((done) => setTimeout(done, ms))
export const ended = (child: ChildProcess) => new Promise<number | null>((done) => child.once('exit', done))

/** A fixed port may belong to another program. */
export const freePort = () =>
  new Promise<number>((done) => {
    const server = createServer().listen(0, '127.0.0.1', () => {
      const { port } = server.address() as { port: number }
      server.close(() => done(port))
    })
  })

const PORT = await freePort()
/** Everything that the tests write. */
export const data = mkdtempSync(join(tmpdir(), 'alan-live-'))

export const run = (program: string, pipe?: string, ...args: string[]) =>
  spawn(program, args, {
    env: {
      ...process.env,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}`,
      WEBVIEW2_USER_DATA_FOLDER: join(data, `web-${pipe?.split('\\').at(-1) ?? 'none'}`),
      ...(pipe ? { ALAN_PIPE: pipe } : {}),
    },
  })

/** With everything that it started, such as the web view, which would hold the folder. */
export async function stop(child: ChildProcess) {
  if (child.exitCode !== null || child.signalCode !== null) return
  const end = ended(child)
  execFileSync('taskkill', ['/pid', String(child.pid), '/t', '/f'])
  await end
}

export async function look(app: ChildProcess) {
  for (let i = 0; i < 50 && app.exitCode === null; i++) {
    const browser = await chromium.connectOverCDP(`http://127.0.0.1:${PORT}`).catch(() => null)
    const page = browser?.contexts()[0]?.pages().find((one) => one.url().includes('tauri.localhost'))
    if (browser && page) {
      page.setDefaultTimeout(10_000)
      return { browser, page }
    }
    await browser?.close()
    await wait(200)
  }
  throw new Error('no window')
}

/** The web view lets go of its folder a little later. */
export async function tidy() {
  for (let i = 0; i < 20 && existsSync(data); i++) {
    await wait(500)
    try {
      rmSync(data, { recursive: true, force: true })
    } catch {}
  }
}
