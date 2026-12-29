/**
 * node test/daemon.ts [folder for pictures]: the window with the real daemon (`cargo build -p alan-net`) and a control
 * service on this PC, without admin rights. Two daemons, one window after the other. Keys and rooms go to a temporary
 * folder. Switching on looks for public relays and then fails, because there is no network adapter without admin rights.
 */
import assert from 'node:assert/strict'
import { type ChildProcess, execFileSync, spawn, spawnSync } from 'node:child_process'
import { cpSync, mkdirSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import type { Page } from 'playwright-core'
import { choose } from './browser.ts'
import { data, freePort, look, run, stop, target, tidy, wait } from './program.ts'

const alan = `${target}/debug/alan.exe`
const pictures = process.argv[2]
// The public half of the address key that startWorker uses: 32 times the byte 0x31, as in harness/worker.mjs
process.env.ALAN_ADDRESS_KEY = '48075a597e721a156e2e0799de5cc0c5324dc6e7eaf1cdd46250868ec53215dd'
const running: ChildProcess[] = []
const control = `http://127.0.0.1:${await freePort()}`

const ctl = (...args: string[]) => execFileSync(alan, args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] }).trim()
const pipeOf = (who: string) => `\\\\.\\pipe\\alan-daemon-${who}-${process.pid}`
const ask = (who: string, request: object) => JSON.parse(spawnSync(alan, ['ctl', '--socket', pipeOf(who), JSON.stringify(request)], { encoding: 'utf8' }).stdout)
const says = (child: ChildProcess, text: RegExp) =>
  new Promise<void>((done, fail) => {
    for (const stream of [child.stdout!, child.stderr!]) createInterface(stream).on('line', (line) => text.test(line) && done())
    child.once('exit', () => fail(new Error(`${child.spawnfile} ended`)))
  })

/** A copy, because wrangler writes next to its settings. */
async function startWorker(key: string, admin: string) {
  const [from, to] = [resolve('../worker'), join(data, 'worker')]
  mkdirSync(to)
  for (const part of ['src', 'wrangler.jsonc', 'tsconfig.json']) cpSync(join(from, part), join(to, part), { recursive: true })
  const { port } = new URL(control)
  const settings = ['--ip', '127.0.0.1', '--port', port, '--persist-to', join(data, 'store'), '--show-interactive-dev-session=false']
  const values = ['--var', `ALAN_KEY:${key}`, '--var', `ADMIN_IDS:${admin}`, '--var', `ADDRESS_KEY:${'31'.repeat(32)}`]
  const child = spawn(process.execPath, [join(from, 'node_modules/wrangler/bin/wrangler.js'), 'dev', '--local', ...settings, ...values], {
    cwd: to,
    env: { ...process.env, WRANGLER_SEND_METRICS: 'false', CI: '1' },
  })
  running.push(child)
  child.stderr.pipe(process.stderr)
  child.stdout.resume()
  for (let i = 0; i < 150; i++) {
    if (await fetch(`${control}/v1/health`).then((answer) => answer.ok, () => false)) return
    await wait(200)
  }
  throw new Error('the control service does not start')
}

async function startDaemon(who: string, key: string) {
  const keys = ['--alan', key, '--all-are-admins']
  const child = spawn(alan, ['daemon', '--state', join(data, who), '--control', control, ...keys, '--socket', pipeOf(who)])
  running.push(child)
  child.stderr.on('data', (text) => process.stderr.write(`  ${who}: ${text}`))
  await says(child, /listening at/)
}

async function withWindow(who: string, use: (page: Page) => Promise<void>) {
  const app = run(`${target}/debug/alan-app.exe`, pipeOf(who))
  running.push(app)
  const { browser, page } = await look(app)
  const problems: string[] = []
  page.on('pageerror', (error) => problems.push(error.message))
  page.on('console', (message) => message.type() === 'error' && problems.push(message.text()))
  try {
    await use(page)
    assert.deepEqual(problems, [])
  } catch (error) {
    await picture(page, `${who}-failed`).catch(() => {})
    console.log((await page.locator('body').innerText()).slice(0, 1500))
    throw error
  } finally {
    await browser.close()
    await stop(app)
  }
}

const picture = async (page: Page, name: string) => pictures && (await wait(400), await page.screenshot({ path: join(pictures, `${name}.png`) }))
const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true }).first()
const see = (page: Page, text: string | RegExp) => page.getByText(text).first().waitFor()
const ok = (text: string) => console.log(`ok      ${text}`)

async function introduce(page: Page, name: string) {
  await page.fill('#myName', name)
  await button(page, 'Next').click()
  await page.waitForSelector('#invite')
  // A double click on “Next” does not skip the invite
  await page.waitForTimeout(700)
}

async function makeLink(page: Page, label: string) {
  await button(page, 'Invite a friend').click()
  await page.fill('#for', label)
  await button(page, 'Make a link').click()
  const link = await page.locator('#link').inputValue()
  await button(page, 'Done').click()
  return link
}

try {
  const key = ctl('alan-key', 'create', '--state', join(data, 'one'))
  const admin = ctl('id', '--state', join(data, 'one'))
  await startWorker(key, admin)
  ctl('alan-key', 'publish', '--state', join(data, 'one'), '--control', control, '--creator', admin)
  await startDaemon('one', key)
  await startDaemon('two', key)

  let link = ''
  let lost = ''
  await withWindow('one', async (page) => {
    await introduce(page, 'Vlad')
    await button(page, 'I don’t have one yet').click()
    await button(page, 'Create a room').click()
    await page.fill('#roomName', 'Pod Vechi')
    await page.keyboard.press('Enter')
    const code = await page.locator('.code').innerText()
    await page.fill('#backupCheck', code.replace(/[^A-Za-z0-9]/g, '').slice(-5))
    await page.keyboard.press('Enter')
    await see(page, 'pod-vechi')
    ok('a name, a room and its backup code')

    await page.click('#power')
    await see(page, 'Windows wouldn’t set up Alan’s network connection.')
    await see(page, 'You’re offline')
    await picture(page, 'one-adapter-failed')
    ok('says that the adapter failed, and is off again')

    await choose(page, 'Menu of pod-vechi', 'Room settings…')
    await page.selectOption('#rule-invite', 'members')
    await wait(2500)
    assert.equal(await page.inputValue('#rule-invite'), 'members')
    for (const rule of ['remove', 'names_by']) {
      const values = await page.locator(`#rule-${rule} option`).evaluateAll((all) => all.map((one) => (one as HTMLOptionElement).value))
      assert.deepEqual(values, ['owner', 'admins'])
    }
    await button(page, 'Add a name').click()
    await page.fill('#newName', 'Wiki')
    await button(page, 'Add').click()
    await page.locator('dialog[open]').waitFor({ state: 'detached' })
    await see(page, 'wiki.pod-vechi.alan')
    await page.fill('#rename', 'Podul Nou')
    await page.locator('form', { has: page.locator('#rename') }).getByRole('button', { name: 'Rename' }).click()
    await see(page, 'wiki.podul-nou.alan')
    ok('rules, a name and the new name of the room')

    lost = await makeLink(page, 'Sorin')
    link = await makeLink(page, 'Maria')
    await see(page, 'Unused invites')
    await picture(page, 'one-invites')
    await choose(page, 'Menu of Sorin', 'Withdraw…')
    await page.locator('dialog button.danger').click()
    await see(page, 'The invite is withdrawn.')
    await button(page, 'Menu of Sorin').waitFor({ state: 'detached' })
    ok('two invites, and one withdrawn')
  })

  await withWindow('two', async (page) => {
    await introduce(page, 'Maria')
    await button(page, 'I don’t have one yet').click()
    await page.click('#power')
    await see(page, 'The power button works once you’re in a room.')
    await picture(page, 'two-needs-an-invite')
    ok('without a room, the switch says what is missing')

    await button(page, 'Join a room').click()
    await page.fill('#invite', lost)
    await button(page, 'Join').click()
    await see(page, 'This invite no longer works')
    ok('a withdrawn invite does not work')

    await page.fill('#invite', link.slice(0, -4))
    await button(page, 'Join').click()
    await see(page, 'That’s not a whole invite.')
    await page.fill('#invite', link)
    await button(page, 'Join').click()
    await see(page, 'You’re in podul-nou.')
    ok('joins with the link')

    // Rights need an entry in the member list, which only somebody who runs the room can write. While the power is off,
    // no news arrives; joining again fetches it.
    const room: string = ask('two', { do: 'hello', protocol: 1 }).state.rooms[0].id
    await button(page, 'Menu of podul-nou').click()
    await page.locator('#menu').getByText('Room settings…').waitFor()
    assert.equal(await page.locator('#menu').getByText('Invite a friend…').count(), 0)
    await page.keyboard.press('Escape')
    assert.equal(ask('one', { do: 'set_name_entry', room, name: 'map', device: null }).ok, true)
    await choose(page, 'Room', 'Join a room…')
    await page.fill('#invite', link)
    await see(page, 'You’re already in this room: podul-nou')
    await button(page, 'Join').click()

    await choose(page, 'Menu of podul-nou', 'Room settings…')
    await button(page, 'Invite a friend').waitFor()
    await button(page, 'Leave the room').waitFor()
    await page.locator('.rows li', { hasText: 'Vlad' }).getByText('· Owner').waitFor()
    await button(page, 'Invite a friend').click()
    assert.equal(await page.locator('dialog input[type=radio]').count(), 2)
    await page.keyboard.press('Escape')
    await makeLink(page, 'Ioana')
    await choose(page, 'Menu of Ioana', 'Withdraw…')
    await see(page, 'aren’t told')
    await picture(page, 'two-withdraw')
    await page.locator('dialog button.danger').click()
    await see(page, 'The invite is withdrawn.')
    ok('a member invites for three days at most, and withdraws')
    ask('two', { do: 'invite', room, label: 'week', hours: 168 })
    const { invites } = ask('two', { do: 'hello', protocol: 1 }).state.rooms[0]
    assert.ok(invites.every((one: { expires: number }) => one.expires <= Date.now() / 1000 + 72 * 3600 + 5))
    ok(`the daemon shortens a member's week to 72 hours (${invites.length} open)`)
  })

  await withWindow('one', async (page) => {
    await choose(page, 'Menu of podul-nou', 'Room settings…')
    await makeLink(page, '')
    await button(page, 'Menu of Maria').waitFor()
    await picture(page, 'one-members')
    await choose(page, 'Menu of Maria', 'Details…')
    await page.selectOption('#role', 'admin')
    await button(page, 'Save').click()
    await page.locator('.rows li', { hasText: 'Maria' }).getByText(/· Admin/).waitFor()
    await choose(page, 'Menu of Maria', 'Details…')
    await page.selectOption('#kind', 'machine')
    await button(page, 'Save').click()
    await page.locator('.part', { has: page.getByRole('heading', { name: 'Servers' }) }).getByText('Maria', { exact: true }).waitFor()
    await choose(page, 'Menu of Maria', 'Details…')
    await page.selectOption('#kind', 'person')
    await button(page, 'Save').click()
    await page.getByRole('heading', { name: 'Servers' }).waitFor({ state: 'detached' })
    await page.keyboard.press('Escape')
    ok('sees who joined, lets her help, and marks a machine')

    await choose(page, 'System', 'Manage Alan…')
    await button(page, 'Menu of Maria').waitFor()
    await see(page, 'podul-nou')
    await picture(page, 'one-admin')
    await choose(page, 'Menu of Maria', 'Let them create rooms')
    await see(page, 'can create rooms')
    await choose(page, 'Menu of Maria', 'Ban…')
    await page.locator('dialog button.danger').click()
    await see(page, 'banned')
    await choose(page, 'Menu of Maria', 'Unban')
    await page.getByText('banned', { exact: true }).waitFor({ state: 'detached' })
    ok('the admin overview, creators and bans')

    await choose(page, 'System', 'Settings…')
    const { id } = ask('one', { do: 'hello', protocol: 1 }).state.rooms[0]
    for (const [choice, on] of [[id, true], ['', false]] as const) {
      await page.selectOption('#lanRoom', choice)
      await wait(2500)
      const { state } = ask('one', { do: 'hello', protocol: 1 })
      assert.deepEqual([state.find_lan_games, state.lan_room], [on, id])
      assert.equal(await page.inputValue('#lanRoom'), choice)
    }
    ok('settings reach the daemon')
  })
} finally {
  for (const one of running.reverse()) await stop(one)
  await tidy()
}
