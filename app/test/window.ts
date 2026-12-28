/** npm run test:window: what the window does, against the stand-in service. */
import assert from 'node:assert/strict'
import type { Page } from 'playwright-core'
import { invite, open, problems } from './browser.ts'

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

await test('the switch works with the keyboard, and keeps the focus while the state changes', async () => {
  const page = await window.page()
  await page.focus('#power')
  await page.keyboard.press('Space')
  assert.equal(await page.getAttribute('.wall', 'data-look'), 'starting')
  await see(page, 'You’re connected')
  assert.equal(await page.getAttribute('#power', 'aria-checked'), 'true')
  assert.equal(await focused(page), 'power')
  await page.keyboard.press('Enter')
  await see(page, 'You’re not connected')
  assert.equal(await page.getAttribute('#power', 'aria-checked'), 'false')
})

await test('a second press stops the start', async () => {
  const page = await window.page()
  await page.click('#power')
  await page.click('#power')
  await see(page, 'You’re not connected')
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

await test('a link waits until a new user has a name', async () => {
  const page = await window.page({ scenario: 'first-start', invite: invite() })
  assert.equal(await page.locator('dialog[open]').count(), 0)
  assert.equal(await focused(page), 'myName')
  await button(page, 'Next').click()
  await see(page, 'Type a name of 1 to 32 characters.')
  await page.fill('#myName', 'Sorin')
  await page.keyboard.press('Enter')
  await page.waitForSelector('dialog[open]')
  assert.match(await page.inputValue('#invite'), /^04000/)
})

await test('refused and incomplete invites say what to do', async () => {
  const page = await window.page({ scenario: 'no-rooms' })
  await button(page, 'Paste an invite').click()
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
  await button(page, 'Settings of treehouse').click()
  assert.equal(await page.locator('#app img').count(), 0)
})

await test('Open asks for the right address', async () => {
  const page = await window.page({ on: true })
  const opened = page.waitForEvent('console', (message) => message.text().startsWith('open '))
  await button(page, 'Open mygame in the browser').click()
  assert.equal((await opened).text(), 'open https://mygame.alan/')
})

await test('hosting a game and stopping it', async () => {
  const page = await window.page({ on: true })
  await button(page, 'Host a game').click()
  await page.getByRole('radio', { name: /Open to LAN/ }).check()
  await button(page, 'Open the door').click()
  await see(page, 'Type one or more port numbers')
  await page.fill('#ports', '445')
  await button(page, 'Open the door').click()
  await see(page, 'Alan never opens it')
  await page.fill('#ports', '51234')
  await button(page, 'Open the door').click()
  await see(page, '10.213.1.7:51234')
  await button(page, 'Stop hosting Minecraft Java').click()
  await page.getByText('10.213.1.7:51234').waitFor({ state: 'detached' })
})

await test('the backup code stays until it is saved', async () => {
  const page = await window.page({ on: true })
  await button(page, 'Create a room').click()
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
  await button(page, 'Settings of treehouse').click()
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
  await button(page, 'Settings of cousins').click()
  await button(page, 'Leave the room').waitFor()
  const texts = (await page.locator('#page').innerText()).split('\n')
  for (const text of ['Remove', 'Rules', 'Own relay', 'Delete the room', 'Helps run it']) assert.equal(texts.includes(text), false, text)
})

await test('the toggle of a room and the rules take effect', async () => {
  const page = await window.page({ on: true })
  await page.getByRole('switch', { name: 'Room my-things' }).click()
  await see(page, 'Switched off. Nobody in this room can reach you.')
  await see(page, '3 others are here.')
  await button(page, 'Settings of treehouse').click()
  await page.selectOption('#rule-invite', 'owner')
  await page.waitForTimeout(2000)
  assert.equal(await page.inputValue('#rule-invite'), 'owner')
  await page.keyboard.press('Escape')
  await page.getByRole('switch', { name: 'Room treehouse' }).waitFor()
})

await test('removing somebody, limiting whom they talk to, and names', async () => {
  const page = await window.page({ on: true })
  await button(page, 'Settings of treehouse').click()
  await button(page, 'Remove Radu').click()
  await page.locator('dialog button.danger').click()
  await see(page, 'Radu is out.')
  await button(page, 'Remove Radu').waitFor({ state: 'detached' })
  await page.locator('.rows li', { hasText: 'Ioana' }).getByRole('button', { name: 'Talks to: everybody' }).click()
  await page.getByRole('radio', { name: 'Only these people:' }).check()
  await page.getByRole('checkbox', { name: 'Maria' }).check()
  await page.locator('dialog button.primary').click()
  await see(page, 'Talks to: 1 person')
  await page.fill('#newName', 'Wiki')
  await page.selectOption('#newNameTo', { label: 'Andrei' })
  await button(page, 'Add').click()
  await see(page, 'wiki.treehouse.alan')
  await see(page, 'Andrei’s PC')
  await button(page, 'Remove the name wiki').click()
  await page.getByText('wiki.treehouse.alan').waitFor({ state: 'detached' })
})

await test('open invites are listed, and can be withdrawn', async () => {
  const page = await window.page({ on: true })
  await button(page, 'Settings of treehouse').click()
  await button(page, 'Invite a friend').click()
  assert.equal(await page.getByRole('radio', { name: '7 days' }).count(), 1)
  await page.fill('#for', 'Nicu')
  await button(page, 'Make a link').click()
  await button(page, 'Done').click()
  await button(page, 'Withdraw the invite: Nicu').click()
  await see(page, 'Nobody can join with the link any more.')
  await page.locator('dialog button.danger').click()
  await see(page, 'The invite is withdrawn.')
  await button(page, 'Withdraw the invite: Nicu').waitFor({ state: 'detached' })
  await button(page, 'Withdraw the invite: Gabi').click()
  await page.locator('dialog button.danger').click()
  await see(page, 'Too late')
})

await test('a member gets only what a member may do with invites', async () => {
  const page = await window.page({ on: true })
  await button(page, 'Settings of cousins').click()
  assert.equal(await page.getByRole('button', { name: 'Withdraw the invite: Alina' }).count(), 0)
  await button(page, 'Withdraw the invite: Bogdan').click()
  await see(page, 'PCs that already know the invite aren’t told')
  await page.keyboard.press('Escape')
  await button(page, 'Invite a friend').click()
  assert.deepEqual(await page.locator('dialog input[type=radio]').evaluateAll((all) => all.map((one) => (one as HTMLInputElement).value)), ['24', '72'])
})

await test('everybody sees who owns a room and who helps, and nobody can touch the owner', async () => {
  const page = await window.page({ on: true })
  const row = (name: string) => page.locator('.rows.stacked li', { hasText: name })
  await button(page, 'Settings of treehouse').click()
  await row('Vlad').getByText('· owns the room').waitFor()
  await row('Maria').getByText('· helps run it').waitFor()
  assert.equal(await row('Vlad').locator('button, [role=switch]').count(), 0)
  assert.equal(await row('Andrei').getByText('·').count(), 0)
  await page.keyboard.press('Escape')
  await button(page, 'Settings of cousins').click()
  await row('Dragoș').getByText('· owns the room').waitFor()
  assert.equal(await row('Dragoș').locator('button, [role=switch]').count(), 0)
})

await test('the end of an invite is the one that the service names', async () => {
  const page = await window.page({ on: true })
  await button(page, 'Settings of cousins').click()
  await button(page, 'Invite a friend').click()
  await button(page, 'Make a link').click()
  const end = (hours: number) => page.evaluate((ms) => new Intl.DateTimeFormat('en', { weekday: 'long', hour: 'numeric' }).formatToParts(ms).filter((one) => one.type === 'hour' || one.type === 'weekday').map((one) => one.value), Date.now() + hours * 3_600_000)
  const [day, hour] = await end(71)
  await page.locator('dialog p', { hasText: new RegExp(`${day}, .* at ${hour}:`) }).first().waitFor({ timeout: 10_000 })
})

await test('only inviting can be opened to everybody', async () => {
  const page = await window.page({ on: true })
  await button(page, 'Settings of treehouse').click()
  const values = (rule: string) => page.locator(`#rule-${rule} option`).evaluateAll((all) => all.map((one) => (one as HTMLOptionElement).value))
  assert.deepEqual(await values('invite'), ['owner', 'admins', 'members'])
  assert.deepEqual(await values('remove'), ['owner', 'admins'])
  assert.deepEqual(await values('names_by'), ['owner', 'admins'])
})

await test('a room of own devices speaks of members, not of friends', async () => {
  const page = await window.page({ on: true })
  await see(page, '2 of 2 here')
  await see(page, 'A page won’t open?')
})

await test('administration only for the admin', async () => {
  const page = await window.page({ scenario: 'crowd', on: true })
  assert.equal(await page.getByRole('button', { name: 'Administration' }).count(), 0)
  const admin = await window.page({ on: true })
  await button(admin, 'Administration').click()
  await button(admin, 'Ban Maria').click()
  await admin.locator('dialog button.danger').click()
  await button(admin, 'Unban Maria').waitFor()
})

await test('saying no to Windows is not an error, and changes nothing', async () => {
  const page = await window.page({ scenario: 'declined', on: true })
  await button(page, 'Administration').click()
  await see(page, 'Windows asks for permission')
  const creator = page.getByRole('switch', { name: 'Maria may create rooms' })
  const before = await creator.isChecked()
  await creator.click()
  await see(page, 'Nothing was changed.')
  assert.equal(await page.locator('#toast.error').count(), 0)
  assert.equal(await creator.isChecked(), before)
  await page.getByLabel('New name').fill('wiki')
  await button(page, 'Add').click()
  await see(page, 'Nothing was changed.')
  assert.equal(await page.getByLabel('New name').inputValue(), 'wiki')
})

await test('every problem has a sentence of its own, in both languages', async () => {
  for (const language of ['en', 'ro']) {
    const seen = new Set<string>()
    const codes = ['no_internet', 'control_down', 'range_in_use', 'adapter_failed', 'clock_wrong', 'update_needed', 'identity_damaged', 'name_lookup_bypassed']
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
  await button(page, 'Settings').click()
  await page.getByRole('radio', { name: 'Română' }).check()
  await see(page, 'Nu ești conectat')
  await page.reload()
  await see(page, 'Nu ești conectat')
  assert.equal(await page.getAttribute('html', 'lang'), 'ro')
})

await test('nothing moves when the user wants less motion', async () => {
  const page = await window.page({ reduced: true })
  await page.click('#power')
  assert.equal(await page.evaluate(() => document.getAnimations().filter((one) => one instanceof CSSAnimation).length), 0)
})

assert.deepEqual(problems, [])
await test('the end of the service is shown, with a way out', async () => {
  const page = await window.page({ on: true })
  await window.stopService()
  await see(page, 'Alan’s background part stopped')
  await see(page, 'You’re not connected')
  await button(page, 'Try again').click()
  await see(page, 'A part of Alan is missing on this PC.')
})

await window.close()
process.exitCode = failed ? 1 : 0
