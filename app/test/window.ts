/** npm run test:window: what the window does, against the stand-in service. */
import assert from 'node:assert/strict'
import type { Page } from 'playwright-core'
import { checkAccess, choose, invite, open, problems } from './browser.ts'

const window = await open()
let failed = 0

async function test(name: string, run: () => Promise<void>) {
  try {
    await run()
    console.log(`ok      ${name}`)
  } catch (error) {
    failed++
    console.log(`FAILED  ${name}\n${error}`)
  }
}

const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true }).first()
const see = (page: Page, text: string) => page.getByText(text).first().waitFor()
const focused = (page: Page) => page.evaluate(() => document.activeElement?.id)
const rooms = (page: Page) => page.locator('.room h2').allTextContents()
const roomMenu = (page: Page, room: string, item: string) => choose(page, `Menu of ${room}`, item)
const settings = (page: Page, room: string) => roomMenu(page, room, 'Room settings…')
/** A member's row in the list of rooms. */
const row = (page: Page, name: string) => page.locator('.room').first().locator('.member', { hasText: name })

await test('the switch works with the keyboard, and keeps the focus while the state changes', async () => {
  const page = await window.page()
  await page.focus('#power')
  await page.keyboard.press('Space')
  assert.equal(await page.getAttribute('.head', 'data-look'), 'starting')
  await see(page, 'You’re online')
  assert.equal(await page.getAttribute('#power', 'aria-checked'), 'true')
  assert.equal(await focused(page), 'power')
  await page.keyboard.press('Enter')
  await see(page, 'You’re offline')
  assert.equal(await page.getAttribute('#power', 'aria-checked'), 'false')
})

await test('a second press stops the start', async () => {
  const page = await window.page()
  await page.click('#power')
  await page.click('#power')
  await see(page, 'You’re offline')
})

await test('a link joins only after a click', async () => {
  const page = await window.page({ on: true, invite: invite() })
  await page.waitForSelector('dialog[open]')
  await page.waitForTimeout(700)
  assert.equal((await rooms(page)).includes('summer-house'), false)
  await button(page, 'Join').click()
  await see(page, 'You’re in. Welcome to summer-house.')
  assert.equal((await rooms(page)).includes('summer-house'), true)
})

await test('a new user gives a name and an invite, and Alan switches on by himself', async () => {
  const page = await window.page({ scenario: 'first-start' })
  await page.waitForFunction(() => document.activeElement?.id === 'myName')
  await page.fill('#myName', 'Sorin')
  await button(page, 'Next').dblclick()
  await see(page, 'Good to meet you, Sorin.')
  await page.waitForFunction(() => document.activeElement?.id === 'invite')
  const places = () => page.evaluate(() => [...document.querySelectorAll('.face, #invite, #page button')].map((one) => one.getBoundingClientRect().top))
  await page.waitForTimeout(700)
  const before = await places()
  await page.fill('#invite', `https://example.org/i#${invite()}`)
  assert.equal(await page.locator('.invite.checked').count(), 1)
  await page.waitForFunction(() => document.getElementById('invite')!.scrollLeft === 0)
  assert.deepEqual(await places(), before)
  await page.fill('#invite', invite('1'))
  await page.keyboard.press('Enter')
  await see(page, 'already been used')
  assert.deepEqual(await places(), before)
  await page.fill('#invite', invite())
  await button(page, 'Join').click()
  await see(page, 'You’re in. Welcome to summer-house.')
  await page.waitForFunction(() => document.documentElement.dataset.power === 'on')
  assert.deepEqual(await rooms(page), ['summer-house'])
})

await test('without an invite, the first start leads to the rooms and stays off', async () => {
  const page = await window.page({ scenario: 'first-start' })
  await page.fill('#myName', 'Sorin')
  await page.keyboard.press('Enter')
  await page.waitForSelector('#invite')
  await page.waitForTimeout(700)
  await button(page, 'I don’t have one yet').click()
  await see(page, 'No rooms yet')
  assert.equal(await page.getAttribute('.head', 'data-look'), 'off')
})

await test('the first start speaks the other language after a choice', async () => {
  const page = await window.page({ scenario: 'first-start' })
  await page.fill('#myName', 'Sorin')
  await choose(page, 'Language: English', 'Română')
  await see(page, 'Salut, eu sunt Alan.')
  assert.equal(await page.inputValue('#myName'), 'Sorin')
})

await test('with an invite link, a new user gives only a name; an invite that fails says why', async () => {
  const page = await window.page({ scenario: 'first-start', invite: invite() })
  await see(page, 'Your friends are waiting for you.')
  await page.fill('#myName', 'Sorin')
  await button(page, 'Join').click()
  await see(page, 'You’re in. Welcome to summer-house.')
  const other = await window.page({ scenario: 'first-start', invite: invite('1') })
  await see(other, 'Your friends are waiting for you.')
  await other.fill('#myName', 'Sorin')
  await button(other, 'Join').click()
  await see(other, 'already been used')
  await see(other, 'Good to meet you, Sorin.')
  assert.match(await other.inputValue('#invite'), /^0C000/)
})

await test('a link joins nothing until a new user has a name', async () => {
  const page = await window.page({ scenario: 'first-start', invite: invite() })
  await see(page, 'Your friends are waiting for you.')
  assert.equal(await page.locator('dialog[open]').count(), 0)
  await page.waitForFunction(() => document.activeElement?.id === 'myName')
  await button(page, 'Join').click()
  await see(page, 'Type a name of 1 to 32 characters.')
  assert.equal(await page.locator('.greeting').count(), 1)
})

await test('refused and incomplete invites say what to do', async () => {
  const page = await window.page({ scenario: 'no-rooms' })
  await button(page, 'Join a room').click()
  for (const [text, answer] of [
    ['https://x/i#0400', 'That’s not a whole invite.'],
    [invite('1'), 'already been used'],
    [invite('2'), 'too old'],
    [invite('3'), 'doesn’t exist any more'],
  ] as const) {
    await page.fill('#invite', text)
    await page.keyboard.press('Enter')
    await see(page, answer)
    assert.equal(await page.getAttribute('#invite', 'aria-invalid'), 'true')
  }
})

await test('names from others stay text', async () => {
  const page = await window.page({ scenario: 'hostile', on: true })
  await see(page, '<img src=x onerror=alert(1)>')
  assert.equal(await page.locator('#app img, #app b').count(), 0)
  assert.doesNotMatch((await page.textContent('#app'))!, /\u202e/)
  await settings(page, 'treehouse')
  assert.equal(await page.locator('#app img').count(), 0)
})

await test('Open asks for the right address', async () => {
  const page = await window.page({ on: true })
  const opened = page.waitForEvent('console', (message) => message.text().startsWith('open '))
  await button(page, 'Open mygame.alan in the browser').click()
  assert.equal((await opened).text(), 'open https://mygame.alan/')
})

await test('hosting a game and stopping it', async () => {
  const page = await window.page({ on: true })
  await roomMenu(page, 'treehouse', 'Host a game…')
  await page.selectOption('#game', 'minecraft-lan')
  await button(page, 'Host').click()
  await see(page, 'Type one or more port numbers')
  await page.fill('#ports', '445')
  await button(page, 'Host').click()
  await see(page, 'Alan never opens it')
  await page.fill('#ports', '51234')
  await button(page, 'Host').click()
  await see(page, '10.213.1.7:51234')
  await button(page, 'Stop hosting Minecraft Java').click()
  await page.getByText('10.213.1.7:51234').waitFor({ state: 'detached' })
})

await test('the backup code stays until it is saved', async () => {
  const page = await window.page({ on: true })
  await choose(page, 'Room', 'Create a room…')
  await page.fill('#roomName', 'Podul Vechi')
  await page.keyboard.press('Enter')
  await page.waitForSelector('.code')
  for (let i = 0; i < 3; i++) await page.keyboard.press('Escape')
  await page.waitForTimeout(200)
  assert.equal(await page.locator('dialog[open] .code').count(), 1)
  await page.fill('#backupCheck', 'AAAAA')
  await page.keyboard.press('Enter')
  await see(page, 'Those aren’t the last 5 characters.')
  await page.fill('#backupCheck', '0b zj5')
  await page.keyboard.press('Enter')
  await page.waitForSelector('dialog', { state: 'hidden' })
  assert.equal((await rooms(page)).includes('podul-vechi'), true)
})

await test('a room is deleted only after its name is typed', async () => {
  const page = await window.page({ on: true })
  await settings(page, 'treehouse')
  await button(page, 'Delete the room').click()
  const yes = page.locator('dialog button.danger')
  assert.equal(await yes.isDisabled(), true)
  await page.fill('#confirm', 'treehouse')
  await yes.click()
  await see(page, 'treehouse is gone.')
  await page.waitForFunction(() => !document.querySelector('#page')?.textContent?.includes('treehouse'))
})

await test('a member sees no buttons for what only admins may do', async () => {
  const page = await window.page({ on: true })
  await settings(page, 'cousins')
  await button(page, 'Leave the room').waitFor()
  const texts = (await page.locator('#page').innerText()).split('\n')
  for (const text of ['Remove', 'Permissions', 'Own relay', 'Delete the room', 'Rename']) assert.equal(texts.includes(text), false, text)
})

await test('the toggle of a room and the rules take effect', async () => {
  const page = await window.page({ on: true })
  await roomMenu(page, 'my-things', 'Switch this room off')
  await see(page, 'Switched off. Nobody in this room can reach you.')
  await see(page, '3 others are online.')
  await settings(page, 'treehouse')
  await page.selectOption('#rule-invite', 'owner')
  await page.waitForTimeout(2000)
  assert.equal(await page.inputValue('#rule-invite'), 'owner')
  await page.keyboard.press('Escape')
  await button(page, 'Menu of treehouse').waitFor()
  await button(page, 'Switch this room on').click()
  await page.getByText('books.alan').waitFor()
})

await test('removing somebody, limiting whom they talk to, and names', async () => {
  const page = await window.page({ on: true })
  await settings(page, 'treehouse')
  await choose(page, 'Menu of Radu', 'Remove from the room…')
  await page.locator('dialog button.danger').click()
  await see(page, 'Radu is out.')
  await button(page, 'Menu of Radu').waitFor({ state: 'detached' })
  await choose(page, 'Menu of Ioana', 'Details…')
  await page.getByRole('radio', { name: 'Only these:' }).check()
  await page.getByRole('checkbox', { name: 'Maria' }).check()
  await page.locator('dialog button.primary').click()
  await see(page, 'connects to 1 member only')
  await button(page, 'Add a name').click()
  await page.fill('#newName', 'Wiki')
  await see(page, 'wiki.treehouse.alan')
  await page.selectOption('#newNameTo', { label: 'Andrei' })
  await button(page, 'Add').click()
  await page.locator('dialog[open]').waitFor({ state: 'detached' })
  await see(page, 'wiki.treehouse.alan')
  await see(page, 'Andrei’s PC')
  const entry = page.locator('.rows strong', { hasText: 'wiki.treehouse.alan' })
  await choose(page, 'Menu of wiki.treehouse.alan', 'Remove')
  await entry.waitFor({ state: 'detached' })
  await button(page, 'Undo').click()
  await entry.waitFor()
  await see(page, 'Andrei’s PC')
  await button(page, 'Add a name').click()
  await page.fill('#newName', 'Map')
  await page.getByRole('checkbox', { name: 'Also short: map.alan' }).check()
  await button(page, 'Add').click()
  await page.locator('.rows strong', { hasText: /^map\.alan$/ }).waitFor()
})

await test('open invites are listed, and can be withdrawn', async () => {
  const page = await window.page({ on: true })
  await settings(page, 'treehouse')
  await button(page, 'Invite a friend').click()
  assert.equal(await page.getByRole('radio', { name: '7 days' }).count(), 1)
  await page.fill('#for', 'Nicu')
  await button(page, 'Make a link').click()
  await button(page, 'Done').click()
  await choose(page, 'Menu of Nicu', 'Withdraw…')
  await see(page, 'Nobody can join with the link any more.')
  await page.locator('dialog button.danger').click()
  await see(page, 'The invite is withdrawn.')
  await button(page, 'Menu of Nicu').waitFor({ state: 'detached' })
  await choose(page, 'Menu of Gabi', 'Withdraw…')
  await page.locator('dialog button.danger').click()
  await see(page, 'Too late')
})

await test('a member gets only what a member may do with invites', async () => {
  const page = await window.page({ on: true })
  await settings(page, 'cousins')
  await see(page, 'Alina')
  assert.equal(await page.getByRole('button', { name: 'Menu of Alina' }).count(), 0)
  await choose(page, 'Menu of Bogdan', 'Withdraw…')
  await see(page, 'PCs that already know the invite aren’t told')
  await page.keyboard.press('Escape')
  await button(page, 'Invite a friend').click()
  assert.deepEqual(await page.locator('dialog input[type=radio]').evaluateAll((all) => all.map((one) => (one as HTMLInputElement).value)), ['24', '72'])
})

await test('everybody sees who owns a room and who helps, and nobody can touch the owner', async () => {
  const page = await window.page({ on: true })
  const entry = (name: string) => page.locator('[data-key="People"] li', { hasText: name })
  await settings(page, 'treehouse')
  await entry('Vlad').getByText('· Owner').waitFor()
  await entry('Maria').getByText('· Admin').waitFor()
  const items = async (name: string) => {
    await button(page, `Menu of ${name}`).click()
    const all = (await page.locator('#menu button').allInnerTexts()).map((text) => text.trim())
    await page.keyboard.press('Escape')
    return all
  }
  assert.deepEqual(await items('Vlad'), ['Copy 10.213.1.7', 'Details…'])
  assert.deepEqual(await items('Andrei'), ['Copy 10.213.1.9', 'Details…', 'Remove from the room…'])
  assert.equal(await entry('Andrei').getByText('·').count(), 0)
  await page.keyboard.press('Escape')
  await settings(page, 'cousins')
  await entry('Dragoș').getByText('· Owner').waitFor()
  assert.deepEqual((await items('Dragoș')).slice(1), ['Details…'])
})

await test('the end of an invite is the one that the service names', async () => {
  const page = await window.page({ on: true })
  await settings(page, 'cousins')
  await button(page, 'Invite a friend').click()
  await button(page, 'Make a link').click()
  const end = (hours: number) => page.evaluate((ms) => new Intl.DateTimeFormat('en', { weekday: 'long', hour: 'numeric' }).formatToParts(ms).filter((one) => one.type === 'hour' || one.type === 'weekday').map((one) => one.value), Date.now() + hours * 3_600_000)
  const [day, hour] = await end(71)
  await page.locator('dialog p', { hasText: new RegExp(`${day}, .* at ${hour}:`) }).first().waitFor({ timeout: 10_000 })
})

await test('only inviting can be opened to everybody', async () => {
  const page = await window.page({ on: true })
  await settings(page, 'treehouse')
  const values = (rule: string) => page.locator(`#rule-${rule} option`).evaluateAll((all) => all.map((one) => (one as HTMLOptionElement).value))
  assert.deepEqual(await values('invite'), ['owner', 'admins', 'members'])
  assert.deepEqual(await values('remove'), ['owner', 'admins'])
  assert.deepEqual(await values('names_by'), ['owner', 'admins'])
})

await test('people and machines are told apart, and only people are counted', async () => {
  const page = await window.page({ on: true })
  await see(page, '3 others are online.')
  const room = page.locator('.room').first()
  assert.equal(await room.locator('.count [aria-hidden]').innerText(), '4/5')
  const names = (group: string) => room.getByRole('list', { name: group }).locator('.row .name').allInnerTexts()
  assert.deepEqual(await names('Servers'), ['home-server'])
  assert.deepEqual(await names('People'), ['Andrei', 'Ioana', 'Maria', 'Radu'])

  await row(page, 'Radu').locator('.row').click({ button: 'right' })
  await page.locator('#menu').getByText('Details…').click()
  await page.selectOption('#kind', 'machine')
  await button(page, 'Save').click()
  await room.getByRole('list', { name: 'Servers' }).getByText('Radu').waitFor()
  assert.deepEqual(await names('Servers'), ['home-server', 'Radu'])
  assert.equal(await room.locator('.count [aria-hidden]').innerText(), '4/4')
  await settings(page, 'treehouse')
  await choose(page, 'Menu of Radu', 'Details…')
  assert.equal(await page.inputValue('#kind'), 'machine')
  await page.selectOption('#kind', 'person')
  await button(page, 'Save').click()
  await page.getByRole('heading', { name: 'Servers' }).waitFor()
  await choose(page, 'Menu of Radu', 'Details…')
  assert.equal(await page.inputValue('#kind'), 'person')
})

await test('menus work with the mouse and the keyboard', async () => {
  const page = await window.page({ on: true })
  const menu = page.locator('#menu')
  const more = button(page, 'Menu of treehouse')
  await more.click()
  await menu.waitFor()
  await more.click()
  await menu.waitFor({ state: 'hidden' })
  await more.focus()
  await page.keyboard.press('Enter')
  await page.keyboard.press('ArrowUp')
  assert.equal(await page.evaluate(() => document.activeElement?.textContent), 'Delete the room…')
  await page.keyboard.press('Escape')
  await menu.waitFor({ state: 'hidden' })
  assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('aria-label')), 'Menu of treehouse')

  // Escape closes the menu and not the page behind it
  await settings(page, 'treehouse')
  await button(page, 'Help').click()
  await page.keyboard.press('Escape')
  await menu.waitFor({ state: 'hidden' })
  await button(page, 'Back').waitFor()
  await page.keyboard.press('Escape')

  // At the edge of the window it stays inside
  await page.locator('.room > header').nth(1).click({ button: 'right', position: { x: 200, y: 10 } })
  const box = (await menu.boundingBox())!
  assert.ok(box.x >= 0 && box.x + box.width <= 312 && box.y >= 0 && box.y + box.height <= 560, JSON.stringify(box))
})

await test('one item is marked at a time, and the bar goes from menu to menu', async () => {
  const page = await window.page({ on: true })
  const marked = () => page.evaluate(() => document.activeElement?.closest('#menu button')?.textContent ?? null)
  const items = () => page.locator('#menu button').allInnerTexts()
  await button(page, 'System').click()
  assert.equal(await marked(), null)
  assert.equal(await button(page, 'System').getAttribute('aria-expanded'), 'true')
  await page.locator('#menu').getByText('Settings…').hover()
  assert.equal(await marked(), 'Settings…')
  await page.keyboard.press('ArrowDown')
  assert.equal(await marked(), 'Manage Alan…')
  await button(page, 'Room').hover()
  assert.deepEqual((await items()).map((text) => text.trim()), ['Join a room…', 'Create a room…', 'Host a game…'])
  assert.equal(await button(page, 'System').getAttribute('aria-expanded'), null)
  await page.keyboard.press('ArrowRight')
  assert.equal(await marked(), 'A page won’t open?')
  await page.keyboard.press('ArrowRight')
  assert.equal(await marked(), 'Go offline')
  // News from the service do not close it
  await page.waitForTimeout(1200)
  assert.equal(await button(page, 'System').getAttribute('aria-expanded'), 'true')
  await page.keyboard.press('Escape')
  assert.equal(await page.locator('[aria-expanded=true][aria-haspopup]').count(), 0)
})

await test('a right click never opens the browser’s own menu, except where text is typed', async () => {
  const page = await window.page({ on: true })
  const allowed = (selector: string) => page.locator(selector).first().evaluate((element) => element.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true })))
  for (const place of ['.wordmark', '#power', '.address', '.status', '.room header', '.body > p', '.row', '.thing .link', '#page']) assert.equal(await allowed(place), false, place)
  await page.keyboard.press('Escape')
  await page.locator('.thing .link').first().click({ button: 'right' })
  assert.deepEqual((await page.locator('#menu button').allInnerTexts()).map((text) => text.trim()), ['Open mygame.alan', 'Copy the link'])
  await page.locator('#menu').getByText('Copy the link').click()
  await see(page, 'Copied.')
  assert.equal(await page.evaluate(() => navigator.clipboard.readText()), 'https://mygame.alan/')
  await choose(page, 'System', 'Settings…')
  assert.equal(await allowed('#myName'), true)
})

await test('a changed name is saved when the page is left', async () => {
  const page = await window.page({ on: true })
  await choose(page, 'System', 'Settings…')
  await page.fill('#myName', 'Vladislav')
  await page.keyboard.press('Escape')
  await page.locator('.me', { hasText: 'Vladislav' }).waitFor()
  await choose(page, 'System', 'Settings…')
  assert.equal(await page.inputValue('#myName'), 'Vladislav')
  await page.fill('#myName', ' ')
  await page.keyboard.press('Tab')
  await see(page, 'Type a name of 1 to 32 characters.')
})

await test('a new name for one room is never given to another', async () => {
  const page = await window.page({ on: true })
  await settings(page, 'treehouse')
  await page.fill('#rename', 'castle')
  await page.keyboard.press('Escape')
  await settings(page, 'my-things')
  assert.equal(await page.inputValue('#rename'), 'my-things')
  await page.locator('form', { has: page.locator('#rename') }).getByRole('button', { name: 'Rename' }).click()
  await see(page, 'Saved.')
  await page.keyboard.press('Escape')
  assert.deepEqual((await rooms(page)).slice(0, 2), ['treehouse', 'my-things'])
})

await test('a click beside a dialog closes it only while nothing is lost', async () => {
  const page = await window.page({ on: true })
  await roomMenu(page, 'treehouse', 'Invite a friend…')
  await page.mouse.click(5, 500)
  await page.waitForSelector('dialog', { state: 'hidden' })
  await roomMenu(page, 'treehouse', 'Invite a friend…')
  await button(page, 'Make a link').click()
  await see(page, 'It’s copied already')
  assert.match(await page.evaluate(() => navigator.clipboard.readText()), /#0C/)
  await page.mouse.click(5, 500)
  await page.waitForTimeout(300)
  assert.equal(await page.locator('dialog[open] #link').count(), 1)
  await button(page, 'Done').click()
  await page.waitForSelector('dialog', { state: 'hidden' })
})

await test('the list of rooms stays where it was', async () => {
  const page = await window.page({ on: true })
  await page.locator('#page').evaluate((list) => list.scrollTo(0, 150))
  await choose(page, 'System', 'Settings…')
  assert.equal(await page.locator('#page').evaluate((list) => list.scrollTop), 0)
  await button(page, 'Back').click()
  await page.waitForFunction(() => document.getElementById('page')!.scrollTop === 150)
})

await test('one choice says where LAN games are looked for', async () => {
  const page = await window.page({ on: true })
  await choose(page, 'System', 'Settings…')
  assert.equal(await page.locator('#lanRoom option:checked').innerText(), 'No room')
  await page.selectOption('#lanRoom', { label: 'treehouse' })
  await page.waitForTimeout(2000)
  assert.equal(await page.locator('#lanRoom option:checked').innerText(), 'treehouse')
  await page.selectOption('#lanRoom', { label: 'No room' })
  await page.waitForTimeout(2000)
  assert.equal(await page.locator('#lanRoom option:checked').innerText(), 'No room')
})

await test('the focus ring has the color of the window, and nothing covers it', async () => {
  const page = await window.page({ on: true, color: 'plum' })
  await roomMenu(page, 'treehouse', 'Delete the room…')
  await page.focus('#confirm')
  const ring = await page.locator('#confirm').evaluate((input) => {
    const { outlineColor, outlineWidth, outlineOffset } = getComputedStyle(input)
    const probe = document.body.appendChild(document.createElement('i'))
    probe.style.color = 'var(--accent)'
    const accent = getComputedStyle(probe).color
    probe.remove()
    const reach = parseFloat(outlineWidth) + parseFloat(outlineOffset)
    return { same: outlineColor === accent, free: document.querySelector('dialog .actions')!.getBoundingClientRect().top - input.getBoundingClientRect().bottom - reach }
  })
  assert.equal(ring.same, true)
  assert.ok(ring.free >= 0, `covered by ${-ring.free} pixels`)
})

await test('a new Alan after removing the old one starts with the first steps again', async () => {
  const page = await window.page({ scenario: 'no-rooms' })
  await see(page, 'No rooms yet')
  // What the window of the removed one has left behind
  await page.addInitScript(() => localStorage.setItem('named', 'f'.repeat(64)))
  await page.reload()
  await see(page, 'Hello, I’m Alan.')
})

await test('closing hides the window, and says so the first time', async () => {
  const page = await window.page({ on: true })
  const acts: string[] = []
  page.on('console', (message) => message.text().startsWith('window ') && acts.push(message.text().slice(7)))
  await button(page, 'Close the window').click()
  await see(page, 'You stay online when you close the window.')
  assert.deepEqual(acts, ['close'])
  await button(page, 'Got it').click()
  await button(page, 'Close the window').click()
  await page.waitForTimeout(100)
  assert.deepEqual(acts, ['close', 'hide', 'close', 'hide'])
  assert.equal(await page.locator('dialog[open]').count(), 0)
  await choose(page, 'System', 'Quit Alan')
  await page.waitForTimeout(100)
  assert.equal(acts.at(-1), 'quit')
})

await test('the menu next to the clock knows the state and the language', async () => {
  const page = await window.page()
  const menus: { tip: string; power: string; on: boolean; colors: number[][] }[] = []
  page.on('console', (message) => message.text().startsWith('tray ') && menus.push(JSON.parse(message.text().slice(5))))
  await page.click('#power')
  await see(page, 'You’re online')
  await page.waitForTimeout(100)
  assert.equal(menus.at(-1)!.colors.length, 2)
  assert.deepEqual([menus.at(-1)!.tip, menus.at(-1)!.power, menus.at(-1)!.on], ['Alan: You’re online', 'Go offline', true])
  const before = menus.length
  await page.waitForTimeout(1500)
  assert.equal(menus.length, before)
  await choose(page, 'System', 'Settings…')
  await page.getByRole('radio', { name: 'Cherry' }).check()
  await page.waitForTimeout(100)
  const [red, green, blue] = menus.at(-1)!.colors[0]!
  assert.ok(red! > green! + 60 && red! > blue! + 60, String(menus.at(-1)!.colors))
  await page.getByRole('radio', { name: 'Română' }).check()
  await page.waitForTimeout(100)
  assert.equal(menus.at(-1)!.power, 'Treci offline')
})

await test('the details change what a member is and may do, all at once', async () => {
  const page = await window.page({ on: true })
  await row(page, 'Andrei').locator('.row .name').dblclick()
  await see(page, 'direct, 31 ms')
  await page.selectOption('#role', 'admin')
  await page.getByRole('radio', { name: 'Only these:' }).check()
  await page.getByRole('checkbox', { name: 'Maria' }).check()
  await see(page, 'can’t reach Andrei either')
  await button(page, 'Cancel').click()
  await settings(page, 'treehouse')
  const entry = page.locator('[data-key="People"] li', { hasText: 'Andrei' })
  assert.equal(await entry.getByText('·').count(), 0)
  await choose(page, 'Menu of Andrei', 'Details…')
  assert.equal(await page.inputValue('#role'), 'member')
  await page.selectOption('#role', 'admin')
  await page.getByRole('radio', { name: 'Only these:' }).check()
  await page.getByRole('checkbox', { name: 'Maria' }).check()
  await button(page, 'Save').click()
  await entry.getByText('· Admin · connects to 1 member only').waitFor()
})

await test('a double click opens the page of a machine', async () => {
  const page = await window.page({ on: true })
  const opened = page.waitForEvent('console', (message) => message.text().startsWith('open '))
  await row(page, 'home-server').locator('.row .name').dblclick()
  assert.equal((await opened).text(), 'open https://mygame.alan/')
})

await test('a folded room stays folded', async () => {
  const page = await window.page({ on: true })
  await button(page, 'treehouse').click()
  await page.getByText('minecraft.treehouse.alan').waitFor({ state: 'detached' })
  await page.reload()
  await see(page, 'books.alan')
  assert.equal(await page.getByText('minecraft.treehouse.alan').count(), 0)
  assert.equal(await button(page, 'treehouse').getAttribute('aria-expanded'), 'false')
})

await test('a member gets a short menu', async () => {
  const page = await window.page({ on: true })
  await roomMenu(page, 'cousins', 'Switch this room on')
  await page.getByText('Dragoș').click({ button: 'right' })
  assert.deepEqual((await page.locator('#menu button').allInnerTexts()).map((text) => text.trim()).slice(1), ['Details…'])
  await page.locator('#menu').getByText('Details…').click()
  await see(page, 'Owner')
  assert.equal(await page.locator('dialog select, dialog input').count(), 0)
  await button(page, 'Close').click()
})

await test('administration only for the admin', async () => {
  const page = await window.page({ scenario: 'crowd', on: true })
  await button(page, 'System').click()
  await page.locator('#menu').getByText('Settings…').waitFor()
  assert.equal(await page.locator('#menu').getByText('Manage Alan').count(), 0)
  const admin = await window.page({ on: true })
  await choose(admin, 'System', 'Manage Alan…')
  await choose(admin, 'Menu of Maria', 'Ban…')
  await admin.locator('dialog button.danger').click()
  await admin.locator('[data-key="Devices"] li', { hasText: 'Maria' }).getByText('banned').waitFor()
  await choose(admin, 'Menu of Maria', 'Unban')
})

await test('saying no to Windows is not an error, and changes nothing', async () => {
  const page = await window.page({ scenario: 'declined', on: true })
  await choose(page, 'System', 'Manage Alan…')
  await see(page, 'Windows asks for permission')
  const maria = page.locator('[data-key="Devices"] li', { hasText: 'Maria' })
  await maria.getByText('can create rooms').waitFor()
  await choose(page, 'Menu of Maria', 'Stop them creating rooms')
  await see(page, 'Nothing was changed.')
  assert.equal(await page.locator('#toast.error').count(), 0)
  await maria.getByText('can create rooms').waitFor()
})

await test('every problem has a sentence of its own, in both languages', async () => {
  for (const language of ['en', 'ro']) {
    const seen = new Set<string>()
    const codes = ['no_internet', 'desk_down', 'desk_changed', 'older_desk', 'range_in_use', 'adapter_failed', 'clock_wrong', 'update_needed', 'identity_damaged', 'name_lookup_bypassed']
    for (const scenario of codes) {
      const page = await window.page({ scenario, on: true, language })
      seen.add((await page.textContent('.note p'))!)
      await page.context().close()
    }
    assert.equal(seen.size, codes.length)
  }
})

await test('the language can be changed, and stays', async () => {
  const page = await window.page()
  await choose(page, 'System', 'Settings…')
  await page.getByRole('radio', { name: 'Română' }).check()
  await see(page, 'Ești offline')
  await page.reload()
  await see(page, 'Ești offline')
  assert.equal(await page.getAttribute('html', 'lang'), 'ro')
})

await test('the look follows the system until the user chooses, and the choice stays', async () => {
  const page = await window.page({ on: true, dark: true, accent: '#ff0000' })
  const root = (): Promise<Record<string, string>> => page.evaluate(() => ({ ...Object.fromEntries(Object.entries(document.documentElement.dataset).filter(([name]) => !['above', 'below'].includes(name))), hue: getComputedStyle(document.documentElement).getPropertyValue('--h').trim() }))
  await page.waitForFunction(() => getComputedStyle(document.documentElement).getPropertyValue('--system-h').trim() === '29')
  assert.deepEqual(await root(), { style: 'classic', color: 'system', mode: 'dark', power: 'on', hue: '29' })
  await page.emulateMedia({ colorScheme: 'light' })
  await page.waitForFunction(() => document.documentElement.dataset.mode === 'light')
  await choose(page, 'System', 'Settings…')
  await page.getByText('Plastic', { exact: true }).click()
  await page.getByRole('radio', { name: 'Pine' }).check()
  await page.getByText('Dark', { exact: true }).click()
  assert.deepEqual(await root(), { style: 'shell', color: 'pine', mode: 'dark', power: 'on', hue: '165' })
  await page.reload()
  await see(page, 'You’re online')
  assert.deepEqual(await root(), { style: 'shell', color: 'pine', mode: 'dark', power: 'on', hue: '165' })
})

await test('the page knows on which side it goes on, and passes under the bars', async () => {
  const page = await window.page({ on: true })
  await page.waitForSelector('.room')
  const edges = async (above: boolean, below: boolean) => page.waitForFunction((want) => ['data-above', 'data-below'].every((name, i) => document.documentElement.hasAttribute(name) === want[i]), [above, below])
  const list = page.locator('#page')
  await edges(false, true)
  await list.evaluate((one) => one.scrollTo(0, 100))
  await edges(true, true)
  // The bar of the room lies above everything that passes under it
  const passing = page.locator('.room').first().locator('.member .more')
  for (let y = 0; y < 160; y += 8) {
    await list.evaluate((one, to) => one.scrollTo(0, to), y)
    const covered = await passing.evaluateAll((all) =>
      all.every((more) => {
        const at = more.getBoundingClientRect()
        const bar = more.closest('.room')!.querySelector('header')!
        const top = bar.getBoundingClientRect()
        const [x, middle] = [at.x + at.width / 2, at.y + at.height / 2]
        return middle < top.top || middle > top.bottom || bar.contains(document.elementFromPoint(x, middle)) || getComputedStyle(bar).position !== 'sticky'
      }),
    )
    assert.ok(covered, `at ${y}`)
  }
  await list.evaluate((one) => one.scrollTo(0, one.scrollHeight))
  await edges(true, false)
  await page.setViewportSize({ width: 312, height: 3000 })
  await edges(false, false)
})

await test('nothing moves when the user wants less motion', async () => {
  const page = await window.page({ reduced: true })
  await page.click('#power')
  assert.equal(await page.evaluate(() => document.getAnimations().filter((one) => one instanceof CSSAnimation).length), 0)
})

const styles = ['classic', 'shell', 'display'] as const
/** Whether all of a text and its button can be seen: nothing is cut, covered or outside of the window. */
const isWhole = (page: Page, place: string) =>
  page.locator(place).evaluate((box) =>
    [box, ...box.querySelectorAll('p, button')].every((one) => {
      const { left, right, top, bottom, width, height } = one.getBoundingClientRect()
      const fits = left >= 0 && right <= innerWidth && top >= 0 && bottom <= innerHeight && one.scrollWidth <= one.clientWidth + 1
      return fits && box.contains(document.elementFromPoint(left + width / 2, top + height / 2))
    }),
  )

await test('a new version is offered in every look and both languages, and installed only after a click', async () => {
  const texts = {
    en: ['A new Alan is ready.', 'Finish your game first', 'Update', 'Say yes when Windows asks.'],
    ro: ['E gata un Alan nou.', 'Termină-ți întâi jocul', 'Actualizează', 'Răspunde cu da când întreabă Windows.'],
  } as const
  for (const style of styles) {
    for (const [language, [title, help, label, asking]] of Object.entries(texts)) {
      for (const dark of [false, true]) {
        const page = await window.page({ on: true, update: '0.4.0', style, language, dark })
        const asked: string[] = []
        page.on('console', (message) => message.text().startsWith('update install') && asked.push(message.text()))
        const note = page.locator('.update')
        await note.getByText(title).waitFor()
        await note.getByText(help).waitFor()
        assert.ok(await isWhole(page, '.update'), `${style} ${language}`)
        await checkAccess(page, `update ${style} ${language} ${dark ? 'dark' : 'light'}`)
        await page.waitForTimeout(100)
        assert.deepEqual(asked, [])
        await note.getByRole('button', { name: label }).dblclick()
        await note.getByText(asking).waitFor()
        assert.ok(await isWhole(page, '.update'), `${style} ${language} asking`)
        assert.deepEqual(asked, ['update install'])
        await page.context().close()
      }
    }
  }
})

await test('without a new version there is no word about it', async () => {
  const page = await window.page({ on: true })
  await see(page, 'You’re online')
  assert.equal(await page.locator('.update').count(), 0)
  assert.doesNotMatch((await page.textContent('#app'))!, /new Alan|update/i)
})

await test('an update that is declined or fails leaves everything as it was', async () => {
  const no = await window.page({ on: true, update: '0.4.0', answer: 'not_changed' })
  await button(no, 'Update').click()
  await see(no, 'Say yes when Windows asks.')
  await see(no, 'Finish your game first')
  assert.equal(await no.locator('#toast.shown').count(), 0)
  assert.equal(await button(no, 'Update').isEnabled(), true)
  for (const [language, label, text] of [['en', 'Update', 'Nothing has changed'], ['ro', 'Actualizează', 'Nu s-a schimbat nimic']] as const) {
    const page = await window.page({ on: true, update: '0.4.0', answer: 'admin_failed', language })
    await button(page, label).click()
    await page.locator('#toast.shown').getByText(text).waitFor()
    assert.equal(await page.getAttribute('.head', 'data-look'), 'on')
    await button(page, label).waitFor()
  }
})

await test('an Alan that is too old offers the same button, once', async () => {
  const texts = { en: ['too old to talk to the others. The new one is ready.', 'Update'], ro: ['Cel nou e gata.', 'Actualizează'] } as const
  for (const style of styles) {
    for (const [language, [text, label]] of Object.entries(texts)) {
      const page = await window.page({ scenario: 'update_needed', update: '0.4.0', style, language })
      await page.locator('.note').getByText(text).waitFor()
      assert.equal(await page.getByRole('button', { name: label, exact: true }).count(), 1)
      assert.ok(await isWhole(page, '.note'), `${style} ${language}`)
      await page.context().close()
    }
  }
  const page = await window.page({ scenario: 'update_needed' })
  await see(page, 'Get the new version from the page where you got this one')
  assert.equal(await button(page, 'Update').count(), 0)
})

assert.deepEqual(problems, [])
await test('the end of the service is shown in every look, with a way out', async () => {
  const pages = await Promise.all((['classic', 'shell', 'display'] as const).map((style) => window.page({ on: true, style })))
  const live = '.member.here, .member .path, .member .kind:not(.away)'
  for (const page of pages) {
    assert.notEqual(await page.locator('.member.here').count(), 0)
    assert.notEqual(await page.locator('.member .path').count(), 0)
  }
  await window.stopService()
  for (const page of pages) {
    await see(page, 'Alan’s background part stopped')
    await see(page, 'You’re offline')
    // Nobody stays green or keeps a ping
    assert.equal(await page.locator(live).count(), 0)
    await button(page, 'Try again').click()
    await see(page, 'A part of Alan is missing on this PC.')
    assert.equal(await page.locator(live).count(), 0)
  }
})

await window.close()
process.exitCode = failed ? 1 : 0
