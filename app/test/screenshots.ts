/** npm run screenshots: pictures of all screens in app/screenshots */
import { mkdirSync, rmSync } from 'node:fs'
import type { Page } from 'playwright-core'
import { checkAccess, choose, invite, type Look, open, problems } from './browser.ts'

const click = (role: 'button' | 'radio', name: string) => (page: Page) => page.getByRole(role, { name, exact: true }).first().click()
const pick = (menu: string, item: string) => (page: Page) => choose(page, menu, item)

const shots: [string, Look, ...((page: Page) => Promise<unknown>)[]][] = [
  ['01-first-start-name', { scenario: 'first-start' }],
  ['02-first-start-invite', { scenario: 'first-start' }, (page) => page.fill('#myName', 'Vlad'), click('button', 'Next'), (page) => page.waitForSelector('#invite')],
  ['03-off', {}],
  ['04-starting', {}, (page) => page.click('#power'), (page) => page.waitForTimeout(700)],
  ['05-on', { on: true }],
  ['06-on-dark', { on: true, dark: true }],
  ['07-on-romanian', { on: true, language: 'ro' }],
  ['08-problem-no-internet', { scenario: 'no_internet', on: true }],
  ['09-problem-browser-names', { scenario: 'name_lookup_bypassed', on: true, dark: true }],
  ['10-no-rooms', { scenario: 'no-rooms', on: true }],
  ['11-alone', { scenario: 'alone', on: true }],
  ['12-nobody', { scenario: 'nobody', on: true }],
  ['13-crowd', { scenario: 'crowd', on: true }],
  ['14-crowd-dark-romanian', { scenario: 'crowd', on: true, dark: true, language: 'ro' }],
  ['15-hostile-names', { scenario: 'hostile', on: true }],
  ['16-join-by-link', { on: true, invite: invite() }, (page) => page.waitForSelector('dialog[open]')],
  ['17-join-refused', { on: true, invite: invite('1') }, click('button', 'Join'), (page) => page.waitForSelector('dialog .error')],
  ['18-host', { on: true }, pick('Menu of treehouse', 'Host a game…')],
  ['19-host-ports-refused', { on: true }, pick('Menu of treehouse', 'Host a game…'), click('radio', 'Another game'), (page) => page.fill('#gameName', 'Doom'), (page) => page.fill('#ports', '3389'), click('button', 'Open the door')],
  ['20-hosting', { on: true }, pick('Menu of treehouse', 'Host a game…'), click('button', 'Open the door'), (page) => page.waitForSelector('dialog', { state: 'hidden' })],
  ['21-invite', { on: true }, pick('Menu of treehouse', 'Invite a friend…')],
  ['22-invite-link', { on: true }, pick('Menu of treehouse', 'Invite a friend…'), (page) => page.fill('#for', 'Sorin'), click('button', 'Make a link'), (page) => page.waitForSelector('#link')],
  ['23-create-room', { on: true }, pick('Room', 'Create a room…'), (page) => page.fill('#roomName', 'Casa lui Ștefan')],
  ['24-backup-code', { on: true }, pick('Room', 'Create a room…'), (page) => page.fill('#roomName', 'Attic'), click('button', 'Create'), (page) => page.waitForSelector('.code')],
  ['25-room-settings', { on: true, height: 1500 }, pick('Menu of treehouse', 'Room settings…')],
  ['26-room-settings-dark-romanian', { on: true, height: 1500, dark: true, language: 'ro' }, pick('Meniu pentru treehouse', 'Setările camerei…')],
  ['36-withdraw-invite', { on: true }, pick('Menu of cousins', 'Room settings…'), click('button', 'Withdraw the invite: Bogdan')],
  ['37-page-help', { on: true }, pick('Help', 'A page won’t open?')],
  ['27-delete-room', { on: true }, pick('Menu of treehouse', 'Delete the room…')],
  ['28-settings', { on: true, height: 1000 }, pick('System', 'Settings…')],
  ['29-admin', { on: true, height: 1150 }, pick('System', 'Administration…'), (page) => page.waitForSelector('table')],
  ['30-admin-dark', { on: true, height: 1150, dark: true }, pick('System', 'Administration…'), (page) => page.waitForSelector('table')],
  // The usual window on a 1366x768 screen: 150 % and 200 % leave this many points
  ['31-scaled-150', { on: true, width: 380, height: 430, scale: 1.5 }],
  ['32-scaled-200', { on: true, width: 380, height: 322, scale: 2 }],
  ['33-smallest', { on: true, width: 320, height: 420, scale: 1.25, language: 'ro' }],
  ['34-smallest-crowd', { scenario: 'crowd', on: true, width: 320, height: 640, scale: 1.25 }],
  ['35-smallest-admin', { on: true, width: 320, height: 1300 }, pick('System', 'Administration…'), (page) => page.waitForSelector('table')],
  ['38-menu-of-a-room', { on: true }, (page) => page.click('[aria-label="Menu of treehouse"]')],
  ['39-menu-of-a-member', { on: true, dark: true }, (page) => page.getByText('Maria').click({ button: 'right' })],
  ['40-about', { on: true }, pick('Help', 'About Alan')],
  ['41-wide', { on: true, width: 900, height: 600 }],
]

const only = process.argv[2]
const folder = new URL('../screenshots/', import.meta.url)
if (!only) rmSync(folder, { recursive: true, force: true })
mkdirSync(folder, { recursive: true })

const window = await open()
try {
  for (const [name, look, ...steps] of shots) {
    if (only && !name.includes(only)) continue
    const page = await window.page(look)
    for (const step of steps) await step(page).catch((error: Error) => problems.push(`${name}: ${error.message.split('\n')[0]}`))
    await page.waitForTimeout(600)
    const wide = await page.evaluate(() => document.documentElement.scrollWidth > innerWidth)
    if (wide) problems.push(`${name}: wider than the window`)
    await page.screenshot({ path: new URL(`${name}.png`, folder).pathname.replace(/^\/(\w:)/, '$1'), animations: name.includes('starting') ? 'allow' : 'disabled' })
    await checkAccess(page, name)
    await page.context().close()
  }
} finally {
  await window.close()
}
console.log(problems.length ? problems.join('\n') : 'no errors on any page')
process.exitCode = problems.length ? 1 : 0
