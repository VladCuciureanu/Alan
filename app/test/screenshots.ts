/** npm run screenshots: pictures of all screens in app/screenshots */
import { mkdirSync, rmSync } from 'node:fs'
import type { Page } from 'playwright-core'
import { checkAccess, choose, code, invite, link, type Look, open, problems } from './browser.ts'

const click = (role: 'button' | 'radio', name: string) => (page: Page) => page.getByRole(role, { name, exact: true }).first().click()
const pick = (menu: string, item: string) => (page: Page) => choose(page, menu, item)

const scroll = (to: number) => (page: Page) => page.locator('#page').evaluate((list, y) => list.scrollTo(0, y), to)
const name = (name: string, next = 'Next') => async (page: Page) => {
  await page.fill('#myName', name)
  await click('button', next)(page)
  await page.waitForSelector('#code')
}
const give = (text: string, next = 'Next') => async (page: Page) => {
  await page.fill('#code', text)
  await click('button', next)(page)
  await page.waitForSelector('.facts')
}
const LONG = { name: 'Constantin-Alexandru Brâncoveanu', address: 'the-very-long-name-of-a-front-desk.somebody-else.example.org' }
const passes = (page: Page) => page.getByText('School friends').waitFor()
const hover = (page: Page) =>
  page.evaluate(() => {
    const dataTransfer = new DataTransfer()
    dataTransfer.items.add(new File(['x'], 'pass.alan'))
    document.body.dispatchEvent(new DragEvent('dragover', { bubbles: true, cancelable: true, dataTransfer }))
  })
const shots: [string, Look, ...((page: Page) => Promise<unknown>)[]][] = [
  ['01-first-start-name', { scenario: 'first-start' }],
  ['02-first-start-invite', { scenario: 'first-start' }, (page) => page.fill('#myName', 'Vlad'), click('button', 'Next'), (page) => page.waitForSelector('#code')],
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
  ['16-join-by-link', { on: true, link: invite() }, (page) => page.waitForSelector('dialog[open]')],
  ['17-join-refused', { on: true, link: invite('1') }, click('button', 'Join'), (page) => page.waitForSelector('dialog .error')],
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
  ['29-admin', { on: true, height: 1150 }, pick('System', 'Front desk…'), (page) => page.getByText('Maria', { exact: true }).first().waitFor()],
  ['30-admin-dark', { on: true, height: 1150, dark: true }, pick('System', 'Front desk…'), (page) => page.getByText('Maria', { exact: true }).first().waitFor()],
  // The usual window on a 1366x768 screen: 150 % and 200 % leave this many points
  ['31-scaled-150', { on: true, height: 430, scale: 1.5 }],
  ['32-scaled-200', { on: true, height: 322, scale: 2 }],
  ['33-smallest', { on: true, width: 240, height: 360, scale: 1.25, language: 'ro' }],
  ['34-smallest-crowd', { scenario: 'crowd', on: true, width: 240, height: 560, scale: 1.25 }],
  ['35-smallest-admin', { on: true, width: 240, height: 1500 }, pick('System', 'Front desk…'), (page) => page.getByText('Maria', { exact: true }).first().waitFor()],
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
  ['93-narrow-admin', { on: true, width: 263, height: 1150 }, pick('System', 'Front desk…'), (page) => page.getByText('Maria', { exact: true }).first().waitFor()],
  ['74-wider', { on: true, width: 380, height: 680 }],
  ['75-own-relay', { on: true, height: 1300 }, pick('System', 'Settings…'), (page) => page.getByText('Advanced', { exact: true }).click()],
  ['76-shell-room-settings', { on: true, height: 1200, style: 'shell' }, pick('Menu of treehouse', 'Room settings…')],
  ['77-shell-room-settings-dark', { on: true, height: 1200, style: 'shell', color: 'pine', dark: true }, pick('Menu of treehouse', 'Room settings…')],
  ['78-shell-admin', { on: true, height: 1200, style: 'shell' }, pick('System', 'Front desk…'), (page) => page.getByText('Maria', { exact: true }).first().waitFor()],
  ['79-display-admin', { on: true, height: 1200, style: 'display' }, pick('System', 'Front desk…'), (page) => page.getByText('Maria', { exact: true }).first().waitFor()],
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
  ['103-first-start-by-link', { scenario: 'first-start', link: invite() }],
  ['104-first-start-found', { scenario: 'first-start', style: 'display' }, name('Vlad'), (page) => page.fill('#code', link('invite'))],
  ['105-first-start-refused', { scenario: 'first-start', style: 'shell', dark: true, language: 'ro' }, name('Ștefan', 'Mai departe'), (page) => page.fill('#code', invite('1')), click('button', 'Mai departe'), click('button', 'Intră'), (page) => page.waitForSelector('.error')],
  ['106-first-start-dark-romanian', { scenario: 'first-start', dark: true, language: 'ro' }],
  ['107-first-start-smallest', { scenario: 'first-start', width: 240, height: 360, scale: 1.25, language: 'ro' }, name('Ștefan', 'Mai departe'), (page) => page.waitForSelector('#code')],
  ['108-first-start-display', { scenario: 'first-start', style: 'display' }],
  ['109-first-start-switches-on', { scenario: 'first-start' }, name('Vlad'), (page) => page.fill('#code', invite()), click('button', 'Next'), click('button', 'Join'), (page) => page.getByText('Welcome to').waitFor(), (page) => page.waitForTimeout(1500)],
  ['110-first-start-long-name', { scenario: 'first-start' }, name('Wolfeschlegelsteinhausenbergerdorf'.slice(0, 32)), (page) => page.fill('#code', 'https://example.org/i#04'), click('button', 'Next'), (page) => page.waitForSelector('.error')],
  // Joining a front desk
  ['120-ask-pass', { scenario: 'first-start' }, name('Vlad'), give(link('pass'))],
  ['121-ask-pass-shell-dark-romanian', { scenario: 'first-start', style: 'shell', dark: true, language: 'ro' }, name('Vlad', 'Mai departe'), give(link('pass'), 'Mai departe')],
  ['122-ask-pass-display', { scenario: 'first-start', style: 'display' }, name('Vlad'), give(link('pass', LONG))],
  ['123-ask-invite', { scenario: 'first-start' }, name('Vlad'), give(link('invite'))],
  ['124-ask-setup', { scenario: 'first-start' }, name('Vlad'), give(link('setup'))],
  ['125-owner-backup', { scenario: 'first-start' }, name('Vlad'), give(link('setup')), click('button', 'Set it up'), (page) => page.waitForSelector('.code')],
  ['126-owner-next', { scenario: 'first-start' }, name('Vlad'), give(link('setup')), click('button', 'Set it up'), (page) => page.fill('#backupCheck', 'E0BQK7'.slice(-5)), click('button', 'I’ve saved it'), (page) => page.getByText('Friends meet').waitFor()],
  ['127-pass-ask-a-friend', { scenario: 'first-start' }, name('Vlad'), give(link('pass')), click('button', 'Join'), (page) => page.getByText('Ask a friend').waitFor()],
  ['128-pass-refused', { scenario: 'first-start' }, name('Vlad'), give(link('pass', { end: '1' })), click('button', 'Join'), (page) => page.waitForSelector('.error')],
  ['129-host-one', { scenario: 'first-start' }, name('Vlad'), click('button', 'I want to host one')],
  ['130-ask-pass-dialog', { on: true, link: code('pass', LONG) }, (page) => page.waitForSelector('dialog .facts')],
  ['131-add-a-desk', { on: true, height: 1000 }, pick('System', 'Settings…'), click('button', 'Add a front desk')],
  ['132-dropping', { on: true }, hover],
  ['133-dropping-display', { on: true, style: 'display' }, hover],
  ['134-desks-in-the-settings', { scenario: 'desks', on: true, height: 1300 }, pick('System', 'Settings…'), scroll(1000)],
  ['135-desk-with-passes', { on: true, height: 1500 }, pick('System', 'Front desk…'), passes],
  ['136-desk-with-passes-display-dark-romanian', { on: true, height: 1500, style: 'display', dark: true, language: 'ro' }, pick('Sistem', 'Recepție…'), passes],
  ['137-desk-with-passes-shell', { on: true, height: 1500, style: 'shell' }, pick('System', 'Front desk…'), passes],
  ['138-invite-people', { on: true, height: 700 }, pick('System', 'Front desk…'), click('button', 'Invite people')],
  ['139-invite-people-usual', { on: true, language: 'ro', dark: true }, pick('Sistem', 'Recepție…'), click('button', 'Invită oameni')],
  ['140-pass', { on: true, height: 700 }, pick('System', 'Front desk…'), click('button', 'Invite people'), click('button', 'Make a pass'), (page) => page.waitForSelector('.qr')],
  ['141-pass-dark', { on: true, height: 700, dark: true }, pick('System', 'Front desk…'), click('button', 'Invite people'), click('button', 'Make a pass'), (page) => page.waitForSelector('.qr')],
  ['142-pass-display-romanian', { on: true, height: 700, style: 'display', language: 'ro' }, pick('Sistem', 'Recepție…'), click('button', 'Invită oameni'), click('button', 'Fă un permis'), (page) => page.waitForSelector('.qr')],
  ['143-pass-shell-usual', { on: true, style: 'shell' }, pick('System', 'Front desk…'), click('button', 'Invite people'), click('button', 'Make a pass'), (page) => page.waitForSelector('.qr')],
  ['144-which-desk', { scenario: 'desks', on: true }, pick('Room', 'Create a room…')],
  ['145-menu-of-several-desks', { scenario: 'desks', on: true }, click('button', 'System')],
  ['146-ask-pass-smallest', { scenario: 'first-start', width: 240, height: 360, language: 'ro' }, name('Vlad', 'Mai departe'), give(link('pass'), 'Mai departe')],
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
