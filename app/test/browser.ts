/** Starts the stand-in service and the development server, and opens pages of the window in a headless browser. */
import { type ChildProcess, spawn, spawnSync } from 'node:child_process'
import axe from 'axe-core'
import { chromium, type Page } from 'playwright-core'
import { createServer } from 'vite'

const pipe = process.platform === 'win32' ? `\\\\.\\pipe\\alan-test-${process.pid}` : `/tmp/alan-test-${process.pid}.sock`

export interface Look {
  scenario?: string
  on?: boolean
  /** What Alan was opened with: the text of a link or a file, or a file that is none of ours. */
  link?: string
  file?: string
  badFile?: boolean
  width?: number
  height?: number
  scale?: number
  dark?: boolean
  language?: string
  reduced?: boolean
  style?: 'classic' | 'shell' | 'display'
  color?: string
  /** The system's accent color. */
  accent?: string
  /** A newer version that is ready. */
  update?: string
  /** The code that comes of installing it. */
  answer?: string
}

export async function open() {
  const cargo = (command: string) => [command, '-q', '-p', 'alan-app', '--example', 'fake-service']
  const built = spawnSync('cargo', cargo('build'), { stdio: 'inherit' })
  if (built.status !== 0) throw new Error('the stand-in service was not built')
  process.env.ALAN_PIPE = pipe
  const service: ChildProcess = spawn('cargo', cargo('run'), { env: process.env, stdio: ['ignore', 'pipe', 'inherit'] })
  await new Promise((ready) => service.stdout!.once('data', ready))
  const server = await createServer({ server: { port: 5200 + (process.pid % 1000), strictPort: false }, logLevel: 'error' })
  await server.listen()
  const browser = await chromium.launch(process.env.CHANNEL ? { channel: process.env.CHANNEL } : {})

  const stopService = async () => {
    if (service.exitCode !== null || service.killed) return
    const ended = new Promise((done) => service.once('exit', done))
    if (process.platform === 'win32') spawnSync('taskkill', ['/pid', String(service.pid), '/t', '/f'])
    else service.kill()
    await ended
  }

  return {
    stopService,
    async page(look: Look = {}): Promise<Page> {
      const context = await browser.newContext({
        viewport: { width: look.width ?? 312, height: look.height ?? 560 },
        deviceScaleFactor: look.scale ?? 1,
        colorScheme: look.dark ? 'dark' : 'light',
        reducedMotion: look.reduced ? 'reduce' : 'no-preference',
        locale: look.language ?? 'en',
        permissions: ['clipboard-read', 'clipboard-write'],
      })
      context.setDefaultTimeout(8000)
      // The stand-in's own id
      if (look.scenario !== 'first-start') await context.addInitScript(() => localStorage.setItem('named', '9e3779b97f4a7c15f39cc0605cedc835'.padStart(64, '0')))
      await context.addInitScript(
        ([style, color]) => {
          if (style) localStorage.setItem('look-style', style)
          if (color) localStorage.setItem('look-color', color)
        },
        [look.style, look.color],
      )
      const page = await context.newPage()
      page.on('pageerror', (error) => problems.push(`${look.scenario}: ${error.message}`))
      page.on('console', (message) => message.type() === 'error' && problems.push(`${look.scenario}: ${message.text()}`))
      const query = new URLSearchParams({ scenario: look.scenario ?? 'friends' })
      if (look.on) query.set('on', '')
      if (look.accent) query.set('accent', look.accent)
      if (look.update) query.set('update', look.update)
      if (look.answer) query.set('answer', look.answer)
      if (look.link) query.set('link', look.link)
      if (look.file) query.set('file', look.file)
      if (look.badFile) query.set('badfile', '')
      await page.goto(`http://localhost:${server.config.server.port}/?${query}`)
      await page.waitForSelector('#page')
      return page
    },
    async close() {
      await browser.close()
      await server.close()
      await stopService()
    },
  }
}

/** Errors that any page has reported. */
export const problems: string[] = []

/** Contrast, names for screen readers and the like. */
export async function checkAccess(page: Page, name: string) {
  await page.evaluate(axe.source)
  const found = await page.evaluate(async () => {
    const { violations } = await (window as unknown as { axe: typeof axe }).axe.run()
    return violations.flatMap((one) => one.nodes.map((node) => `${one.id}: ${node.target} ${node.any[0]?.message ?? ''}`))
  })
  // An open menu lies on top of everything and belongs to no part of the page
  problems.push(...found.filter((text) => !text.startsWith('region: #menu')).map((text) => `${name}: ${text}`))
}

/** Opens a menu by the name of its button, and chooses something in it. */
export async function choose(page: Page, menu: string, item: string) {
  await page.getByRole('button', { name: menu, exact: true }).first().click()
  await page.locator('#menu').getByText(item, { exact: true }).click()
}

const ALPHABET = '0123456789ABCDEFGHJKMNPQRSTVWXYZ'

/**
 * A complete code as in the contract, with keys that lead nowhere. The stand-in does not check the checksum, whose end
 * tells it what comes of the code: see `refusal` there.
 */
export function code(kind: 'invite' | 'pass' | 'setup' | 'room_backup' | 'owner_backup', { end = '0', name = 'Vlad’s front desk', address = 'desk.example.com' } = {}) {
  const first = { invite: 0x03, pass: 0x23, setup: 0x33, room_backup: 0x43, owner_backup: 0x53 }[kind]
  const key = Array.from({ length: 32 }, (_, i) => (i * 37 + 11) % 256)
  const text = [...new TextEncoder().encode(name)]
  const bytes = [first, ...(kind === 'invite' ? [...Array(64).fill(0), ...key] : kind === 'room_backup' ? [...Array(32).fill(1), ...key] : [...key, ...Array(32).fill(1)]), ...(kind === 'pass' ? [text.length, ...text] : []), ...new TextEncoder().encode(address), 0, 0]
  const bits = bytes.map((byte) => byte.toString(2).padStart(8, '0')).join('')
  const letters = bits.match(/.{1,5}/g)!.map((group) => ALPHABET[parseInt(group.padEnd(5, '0'), 2)])
  return [...letters.slice(0, -1), end].join('').match(/.{1,5}/g)!.join('-')
}

export const link = (...of: Parameters<typeof code>) => `https://${of[1]?.address ?? 'desk.example.com'}/i#${code(...of)}`
export const invite = (end = '0') => code('invite', { end })
