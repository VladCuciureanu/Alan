/**
 * node test/daemon.ts [folder for pictures]: the window with the real daemon (`cargo build -p alan-net`) and a front
 * desk on this PC, without admin rights. Two daemons, one window after the other. Keys and rooms go to a temporary
 * folder. Switching on looks for public relays and then fails, because there is no network adapter without admin rights.
 */
import assert from 'node:assert/strict'
import { type ChildProcess, spawn, spawnSync } from 'node:child_process'
import { cpSync, mkdirSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import type { Page } from 'playwright-core'
import { choose } from './browser.ts'
// @ts-expect-error: a plain script of the front desk
import { newSetup, setupLink, waitForDesk } from '../../worker/scripts/link.mjs'
import { data, freePort, look, run, stop, target, tidy, wait } from './program.ts'

const alan = `${target}/debug/alan.exe`
const pictures = process.argv[2]
const running: ChildProcess[] = []
const control = `http://127.0.0.1:${await freePort()}`

const pipeOf = (who: string) => `\\\\.\\pipe\\alan-daemon-${who}-${process.pid}`
const ask = (who: string, request: object) => JSON.parse(spawnSync(alan, ['ctl', '--socket', pipeOf(who), JSON.stringify(request)], { encoding: 'utf8' }).stdout)
const says = (child: ChildProcess, text: RegExp) =>
  new Promise<void>((done, fail) => {
    for (const stream of [child.stdout!, child.stderr!]) createInterface(stream).on('line', (line) => text.test(line) && done())
    child.once('exit', () => fail(new Error(`${child.spawnfile} ended`)))
  })

/** A copy, because wrangler writes next to its settings. Answers with the link that makes somebody its owner. */
async function startWorker(): Promise<string> {
  const [from, to] = [resolve('../worker'), join(data, 'worker')]
  mkdirSync(to)
  for (const part of ['src', 'wrangler.jsonc', 'tsconfig.json']) cpSync(join(from, part), join(to, part), { recursive: true })
  const { port } = new URL(control)
  const settings = ['--ip', '127.0.0.1', '--port', port, '--persist-to', join(data, 'store'), '--show-interactive-dev-session=false']
  const { secret, setting } = newSetup()
  const child = spawn(process.execPath, [join(from, 'node_modules/wrangler/bin/wrangler.js'), 'dev', '--local', ...settings, '--var', `SETUP:${setting}`], {
    cwd: to,
    env: { ...process.env, WRANGLER_SEND_METRICS: 'false', CI: '1' },
  })
  running.push(child)
  child.stderr.pipe(process.stderr)
  child.stdout.resume()
  const about = await waitForDesk(control, 30, setting)
  if (about) return setupLink(about.desk, secret, control)
  throw new Error('the front desk does not start')
}

async function startDaemon(who: string) {
  const child = spawn(alan, ['daemon', '--state', join(data, who), '--control', control, '--all-are-admins', '--socket', pipeOf(who)])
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
  await page.waitForSelector('#code')
  // A double click on “Next” does not skip the invite
  await page.waitForTimeout(700)
}

/** Gives a link and says yes to what Alan asks. */
async function accept(page: Page, link: string, question: string | RegExp = 'Join this room?', yes = 'Join') {
  await page.fill('#code', link)
  await button(page, 'Next').click()
  await see(page, question)
  await button(page, yes).click()
}

async function saveBackup(page: Page) {
  const code = await page.locator('.code').innerText()
  await page.fill('#backupCheck', code.replace(/[^A-Za-z0-9]/g, '').slice(-5))
  await page.keyboard.press('Enter')
}

async function makePass(page: Page, note: string) {
  await button(page, 'Invite people').click()
  await page.fill('#note', note)
  await button(page, 'Make a pass').click()
  const link = await page.locator('#link').inputValue()
  await button(page, 'Done').click()
  await button(page, `Menu of ${note}`).waitFor()
  return link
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
  const setup = await startWorker()
  await startDaemon('one')
  await startDaemon('two')

  let link = ''
  let lost = ''
  let pass = ''
  let closedPass = ''
  await withWindow('one', async (page) => {
    await introduce(page, 'Vlad')
    await accept(page, setup, 'Set up this front desk?', 'Set it up')
    await saveBackup(page)
    await see(page, 'You’re in')
    ok('a name, and the owner of a new front desk with a backup code')
    await button(page, 'Create a room').click()
    await page.fill('#roomName', 'Pod Vechi')
    await page.keyboard.press('Enter')
    await saveBackup(page)
    await see(page, 'pod-vechi')
    ok('a room and its backup code')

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

    await choose(page, 'System', 'Front desk…')
    closedPass = await makePass(page, 'Radu')
    pass = await makePass(page, 'Maria')
    await choose(page, 'Menu of Radu', 'Withdraw…')
    await page.locator('dialog button.danger').click()
    await button(page, 'Menu of Radu').waitFor({ state: 'detached' })
    ok('two passes, and one withdrawn')
  })

  await withWindow('two', async (page) => {
    await introduce(page, 'Maria')
    const question = /^Join .*front desk\?$/
    await accept(page, setup, 'Set up this front desk?', 'Set it up')
    await see(page, 'the front desk has an owner already')
    await button(page, 'Back').click()
    await accept(page, closedPass, question)
    await see(page, 'The front desk doesn’t let you in with this.')
    await button(page, 'Back').click()
    ok('a used setup link and a withdrawn pass let nobody in')
    await accept(page, pass, question)
    await see(page, 'Ask a friend for an invite to a room.')
    await button(page, 'Done').click()
    ok('a pass lets her in')
    await button(page, 'Join a room').click()
    await accept(page, lost)
    await see(page, 'This invite no longer works')
    await button(page, 'Back').click()
    ok('a withdrawn invite does not work')

    await page.fill('#code', link.slice(0, -4))
    await button(page, 'Next').click()
    await see(page, 'That’s not a whole link or code.')
    await accept(page, link)
    await see(page, 'You’re in podul-nou.')
    ok('joins with the link')

    // Rights need an entry in the member list, which only somebody who runs the room can write. While the power is off,
    // no news arrives; joining again fetches it.
    const room: string = ask('two', { do: 'hello', protocol: 2 }).state.rooms[0].id
    await button(page, 'Menu of podul-nou').click()
    await page.locator('#menu').getByText('Room settings…').waitFor()
    assert.equal(await page.locator('#menu').getByText('Invite a friend…').count(), 0)
    await page.keyboard.press('Escape')
    assert.equal(ask('one', { do: 'set_site', room, name: 'map', device: ask('one', { do: 'hello', protocol: 2 }).state.me.id, short: false }).ok, true)
    await choose(page, 'Room', 'Join a room…')
    await page.fill('#code', link)
    await button(page, 'Next').click()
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
    const { invites } = ask('two', { do: 'hello', protocol: 2 }).state.rooms[0]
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

    await choose(page, 'System', 'Front desk…')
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
    const { id } = ask('one', { do: 'hello', protocol: 2 }).state.rooms[0]
    for (const [choice, on] of [[id, true], ['', false]] as const) {
      await page.selectOption('#lanRoom', choice)
      await wait(2500)
      const { state } = ask('one', { do: 'hello', protocol: 2 })
      assert.deepEqual([state.find_lan_games, state.lan_room], [on, id])
      assert.equal(await page.inputValue('#lanRoom'), choice)
    }
    ok('settings reach the daemon')
  })
} finally {
  for (const one of running.reverse()) await stop(one)
  await tidy()
}
