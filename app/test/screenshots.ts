/** npm run screenshots: pictures of all screens in app/screenshots */
import { mkdirSync, rmSync } from 'node:fs'
import type { Page } from 'playwright-core'
import { checkAccess, choose, invite, type Look, open, problems } from './browser.ts'

const click = (role: 'button' | 'radio', name: string) => (page: Page) => page.getByRole(role, { name, exact: true }).first().click()
const pick = (menu: string, item: string) => (page: Page) => choose(page, menu, item)

const scroll = (to: number) => (page: Page) => page.locator('#page').evaluate((list, y) => list.scrollTo(0, y), to)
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
  ['19-host-ports-refused', { on: true }, pick('Menu of treehouse', 'Host a game…'), (page) => page.selectOption('#game', 'other'), (page) => page.fill('#gameName', 'Doom'), (page) => page.fill('#ports', '3389'), click('button', 'Host')],
  ['20-hosting', { on: true }, pick('Menu of treehouse', 'Host a game…'), click('button', 'Host'), (page) => page.waitForSelector('dialog', { state: 'hidden' })],
  ['21-invite', { on: true }, pick('Menu of treehouse', 'Invite a friend…')],
  ['22-invite-link', { on: true }, pick('Menu of treehouse', 'Invite a friend…'), (page) => page.fill('#for', 'Sorin'), click('button', 'Make a link'), (page) => page.waitForSelector('#link')],
  ['23-create-room', { on: true }, pick('Room', 'Create a room…'), (page) => page.fill('#roomName', 'Casa lui Ștefan')],
  ['24-backup-code', { on: true }, pick('Room', 'Create a room…'), (page) => page.fill('#roomName', 'Attic'), click('button', 'Create'), (page) => page.waitForSelector('.code')],
  ['25-room-settings', { on: true, height: 1500 }, pick('Menu of treehouse', 'Room settings…')],
  ['26-room-settings-dark-romanian', { on: true, height: 1500, dark: true, language: 'ro' }, pick('Meniu pentru treehouse', 'Setările camerei…')],
  ['36-withdraw-invite', { on: true }, pick('Menu of cousins', 'Room settings…'), pick('Menu of Bogdan', 'Withdraw…')],
  ['37-page-help', { on: true }, pick('Help', 'A page won’t open?')],
  ['27-delete-room', { on: true }, pick('Menu of treehouse', 'Delete the room…')],
  ['28-settings', { on: true, height: 1000 }, pick('System', 'Settings…')],
  ['29-admin', { on: true, height: 1150 }, pick('System', 'Manage Alan…'), (page) => page.getByText('Maria', { exact: true }).first().waitFor()],
  ['30-admin-dark', { on: true, height: 1150, dark: true }, pick('System', 'Manage Alan…'), (page) => page.getByText('Maria', { exact: true }).first().waitFor()],
  // The usual window on a 1366x768 screen: 150 % and 200 % leave this many points
  ['31-scaled-150', { on: true, height: 430, scale: 1.5 }],
  ['32-scaled-200', { on: true, height: 322, scale: 2 }],
  ['33-smallest', { on: true, width: 240, height: 360, scale: 1.25, language: 'ro' }],
  ['34-smallest-crowd', { scenario: 'crowd', on: true, width: 240, height: 560, scale: 1.25 }],
  ['35-smallest-admin', { on: true, width: 240, height: 1500 }, pick('System', 'Manage Alan…'), (page) => page.getByText('Maria', { exact: true }).first().waitFor()],
  ['38-menu-of-a-room', { on: true }, (page) => page.click('[aria-label="Menu of treehouse"]')],
  ['39-menu-of-a-member', { on: true, dark: true }, (page) => page.getByText('Maria').click({ button: 'right' })],
  ['40-about', { on: true }, pick('Help', 'About Alan')],
  ['111-update', { on: true, update: '0.4.0' }],
  ['112-update-shell-dark-romanian', { on: true, update: '0.4.0', style: 'shell', dark: true, language: 'ro' }],
  ['113-update-display', { on: true, update: '0.4.0', style: 'display' }],
  ['114-update-needed', { scenario: 'update_needed', update: '0.4.0' }],
  ['115-update-smallest', { on: true, update: '0.4.0', width: 240, height: 360, language: 'ro' }],
  ['41-wide', { on: true, width: 900, height: 600 }],
  ['59-closed-rooms', { on: true }, ...['treehouse', 'my-things', 'cousins'].map((room) => (page: Page) => page.locator('.fold', { hasText: room }).click())],
  ['60-shell-closed-rooms', { on: true, style: 'shell' }, ...['treehouse', 'my-things'].map((room) => (page: Page) => page.locator('.fold', { hasText: room }).click())],
  ['61-display-closed-rooms', { on: true, style: 'display' }, ...['treehouse', 'my-things'].map((room) => (page: Page) => page.locator('.fold', { hasText: room }).click())],
  ['62-menu-bar', { on: true }, (page) => page.getByRole('button', { name: 'Room', exact: true }).click(), (page) => page.locator('#menu').getByText('Join a room…').hover()],
  ['63-display-menu-of-a-member', { on: true, style: 'display' }, (page) => page.getByText('Maria').click({ button: 'right' }), (page) => page.locator('#menu').getByText('Details…').hover()],
  ['64-copied', { on: true }, (page) => page.click('.address')],
  ['65-undo', { on: true, height: 1300 }, pick('Menu of treehouse', 'Room settings…'), pick('Menu of minecraft.treehouse.alan', 'Remove')],
  ['66-shell-hover', { on: true, style: 'shell' }, (page) => page.locator('.fold').first().hover()],
  ['67-member-hover', { on: true }, (page) => page.locator('.thing').first().hover()],
  ['68-closing', { on: true }, click('button', 'Close the window')],
  ['69-closing-shell-romanian', { on: true, style: 'shell', dark: true, language: 'ro' }, click('button', 'Închide fereastra')],
  ['70-details', { on: true }, pick('Menu of Ioana', 'Details…')],
  ['71-details-limited', { on: true, height: 760 }, pick('Menu of Andrei', 'Details…'), click('radio', 'Only these:')],
  ['72-details-romanian-dark', { on: true, height: 620, dark: true, language: 'ro' }, pick('Meniu pentru Maria', 'Detalii…')],
  ['73-details-of-the-owner', { on: true, style: 'display' }, pick('Menu of cousins', 'Switch this room on'), pick('Menu of Dragoș', 'Details…')],
  // As narrow as Hamachi's window
  ['92-narrow', { on: true, width: 263 }],
  ['93-narrow-admin', { on: true, width: 263, height: 1150 }, pick('System', 'Manage Alan…'), (page) => page.getByText('Maria', { exact: true }).first().waitFor()],
  ['74-wider', { on: true, width: 380, height: 680 }],
  ['75-own-relay', { on: true, height: 1300 }, pick('System', 'Settings…'), (page) => page.getByText('Advanced', { exact: true }).click()],
  ['76-shell-room-settings', { on: true, height: 1200, style: 'shell' }, pick('Menu of treehouse', 'Room settings…')],
  ['77-shell-room-settings-dark', { on: true, height: 1200, style: 'shell', color: 'pine', dark: true }, pick('Menu of treehouse', 'Room settings…')],
  ['78-shell-admin', { on: true, height: 1200, style: 'shell' }, pick('System', 'Manage Alan…'), (page) => page.getByText('Maria', { exact: true }).first().waitFor()],
  ['79-display-admin', { on: true, height: 1200, style: 'display' }, pick('System', 'Manage Alan…'), (page) => page.getByText('Maria', { exact: true }).first().waitFor()],
  ['80-display-settings', { on: true, height: 900, style: 'display', color: 'plum' }, pick('System', 'Settings…')],
  ['81-shell-details', { on: true, style: 'shell' }, pick('Menu of Ioana', 'Details…')],
  ['82-display-details', { on: true, style: 'display' }, pick('Menu of Ioana', 'Details…')],
  ['83-shell-menu', { on: true, style: 'shell' }, (page) => page.click('[aria-label="Menu of treehouse"]'), (page) => page.locator('#menu').getByText('Host a game…').hover()],
  ['84-menu-remove', { on: true, style: 'shell' }, (page) => page.click('[aria-label="Menu of treehouse"]'), (page) => page.locator('#menu').getByText('Delete the room…').hover()],
  ['85-dropdown', { on: true }, pick('Menu of treehouse', 'Host a game…'), (page) => page.click('#game')],
  ['86-shell-dropdown', { on: true, style: 'shell' }, pick('Menu of treehouse', 'Host a game…'), (page) => page.click('#game')],
  ['87-display-dropdown', { on: true, style: 'display' }, pick('Menu of treehouse', 'Host a game…'), (page) => page.click('#game')],
  ['88-display-problem', { scenario: 'no_internet', on: true, style: 'display' }],
  ['89-shell-no-rooms', { scenario: 'no-rooms', style: 'shell', on: true }],
  ['90-add-a-name', { on: true }, pick('Menu of treehouse', 'Room settings…'), click('button', 'Add a name'), (page) => page.fill('#newName', 'Wiki')],
  ['91-display-delete', { on: true, style: 'display' }, pick('Menu of treehouse', 'Delete the room…'), (page) => page.fill('#confirm', 'treehouse')],
  // In the middle of a scrolled page: nothing is cut off hard
  ['94-classic-scrolled', { on: true, style: 'classic' }, scroll(58)],
  ['95-classic-scrolled-dark', { on: true, style: 'classic', dark: true }, scroll(150)],
  ['96-classic-scrolled-settings', { on: true, style: 'classic' }, pick('System', 'Settings…'), scroll(95)],
  ['97-shell-scrolled', { on: true, style: 'shell', color: 'copper' }, scroll(58)],
  ['98-shell-scrolled-dark', { on: true, style: 'shell', dark: true, color: 'copper' }, scroll(150)],
  ['99-shell-scrolled-settings', { on: true, style: 'shell', color: 'copper' }, pick('System', 'Settings…'), scroll(95)],
  ['100-display-scrolled', { on: true, style: 'display', color: 'copper' }, scroll(58)],
  ['101-display-scrolled-dark', { on: true, style: 'display', dark: true, color: 'copper' }, scroll(150)],
  ['102-display-scrolled-settings', { on: true, style: 'display', color: 'copper' }, pick('System', 'Settings…'), scroll(95)],
  ['42-shell', { on: true, style: 'shell' }],
  ['43-shell-pine-dark', { on: true, style: 'shell', color: 'pine', dark: true }],
  ['44-shell-off', { style: 'shell' }],
  ['45-shell-cherry-crowd', { scenario: 'crowd', on: true, style: 'shell', color: 'cherry' }],
  ['46-shell-settings', { on: true, height: 1200, style: 'shell', color: 'plum' }, pick('System', 'Settings…')],
  ['47-display', { on: true, style: 'display' }],
  ['48-display-dark-plum', { on: true, style: 'display', color: 'plum', dark: true }],
  ['49-display-off', { style: 'display' }],
  ['50-display-room-settings', { on: true, height: 1500, style: 'display' }, pick('Menu of treehouse', 'Room settings…')],
  ['51-display-copper-smallest', { on: true, style: 'display', color: 'copper', width: 240, height: 360 }],
  ['52-system-violet', { on: true, accent: '#744da9' }],
  ['53-system-yellow-display', { on: true, style: 'display', accent: '#ffb900' }],
  ['54-system-gray-dark', { on: true, dark: true, accent: '#7a7574' }],
  ['55-shell-first-start', { scenario: 'first-start', style: 'shell' }],
  ['103-first-start-by-link', { scenario: 'first-start', invite: invite() }],
  ['104-first-start-found', { scenario: 'first-start', style: 'display' }, (page) => page.fill('#myName', 'Vlad'), click('button', 'Next'), (page) => page.fill('#invite', invite())],
  ['105-first-start-refused', { scenario: 'first-start', style: 'shell', dark: true, language: 'ro' }, (page) => page.fill('#myName', 'Ștefan'), click('button', 'Mai departe'), (page) => page.fill('#invite', invite('1')), click('button', 'Intră'), (page) => page.waitForSelector('.error')],
  ['106-first-start-dark-romanian', { scenario: 'first-start', dark: true, language: 'ro' }],
  ['107-first-start-smallest', { scenario: 'first-start', width: 240, height: 360, scale: 1.25, language: 'ro' }, (page) => page.fill('#myName', 'Ștefan'), click('button', 'Mai departe'), (page) => page.waitForSelector('#invite')],
  ['110-first-start-long-name', { scenario: 'first-start' }, (page) => page.fill('#myName', 'Wolfeschlegelsteinhausenbergerdorf'.slice(0, 32)), click('button', 'Next'), (page) => page.fill('#invite', 'https://example.org/i#04'), click('button', 'Join')],
  ['108-first-start-display', { scenario: 'first-start', style: 'display' }],
  ['109-first-start-switches-on', { scenario: 'first-start' }, (page) => page.fill('#myName', 'Vlad'), click('button', 'Next'), (page) => page.fill('#invite', invite()), click('button', 'Join'), (page) => page.getByText('Welcome to').waitFor(), (page) => page.waitForTimeout(1500)],
  ['56-display-no-rooms', { scenario: 'no-rooms', style: 'display', on: true }],
  ['57-shell-problem', { scenario: 'name_lookup_bypassed', on: true, style: 'shell', color: 'copper' }],
  ['58-classic-pine-hosting', { on: true, color: 'pine' }, pick('Menu of treehouse', 'Host a game…')],
]

const only = process.argv[2]
const folder = new URL('../screenshots/', import.meta.url)
if (!only) rmSync(folder, { recursive: true, force: true })
mkdirSync(folder, { recursive: true })

const window = await open()

async function take(...[name, look, ...steps]: (typeof shots)[number]) {
  const page = await window.page(look)
  for (const step of steps) await step(page).catch((error: Error) => problems.push(`${name}: ${error.message.split('\n')[0]}`))
  await page.waitForTimeout(600)
  const wide = await page.evaluate(() => [document.documentElement, ...document.querySelectorAll('#page, .head, dialog[open]')].some((part) => part.scrollWidth > part.clientWidth))
  if (wide) problems.push(`${name}: wider than the window`)
  await page.screenshot({ path: new URL(`${name}.png`, folder).pathname.replace(/^\/(\w:)/, '$1'), animations: name.includes('starting') ? 'allow' : 'disabled' })
  await checkAccess(page, name)
  await page.context().close()
}

try {
  const rest = shots.filter(([name]) => !only || name.includes(only))
  const work = async () => {
    for (let shot = rest.shift(); shot; shot = rest.shift()) await take(...shot)
  }
  await Promise.all(Array.from({ length: 6 }, work))
} finally {
  await window.close()
}
console.log(problems.length ? problems.join('\n') : 'no errors on any page')
process.exitCode = problems.length ? 1 : 0
