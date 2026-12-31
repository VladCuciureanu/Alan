/** npm run test:window: what the window does, against the stand-in service. */
import assert from 'node:assert/strict'
import type { Page } from 'playwright-core'
import { scan } from './scan.ts'
import { checkAccess, choose, code, invite, link, type Look, open, problems } from './browser.ts'

const window = await open()
let failed = 0

const only = process.argv[2]
async function test(name: string, run: () => Promise<void>) {
  if (only && !name.includes(only)) return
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
  const page = await window.page({ on: true, link: invite() })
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
  await page.waitForFunction(() => document.activeElement?.id === 'code')
  const places = () => page.evaluate(() => [...document.querySelectorAll('.face, #code, #page button')].map((one) => one.getBoundingClientRect().top))
  await page.waitForTimeout(700)
  const before = await places()
  await page.fill('#code', link('invite'))
  assert.equal(await page.locator('.invite.checked').count(), 1)
  await page.waitForFunction(() => document.getElementById('code')!.scrollLeft === 0)
  assert.deepEqual(await places(), before)
  await page.fill('#code', 'https://desk.example.com/i#0C0')
  await page.keyboard.press('Enter')
  await see(page, 'That’s not a whole link or code.')
  assert.deepEqual(await places(), before)
  await page.fill('#code', invite('1'))
  await page.keyboard.press('Enter')
  await see(page, 'Join this room?')
  await button(page, 'Join').click()
  await see(page, 'no longer works')
  await button(page, 'Back').click()
  await page.fill('#code', invite())
  await button(page, 'Next').click()
  await button(page, 'Join').click()
  await see(page, 'You’re in. Welcome to summer-house.')
  await page.waitForFunction(() => document.documentElement.dataset.power === 'on')
  assert.deepEqual(await rooms(page), ['summer-house'])
})

await test('without an invite, the first start leads to the rooms and stays off', async () => {
  const page = await window.page({ scenario: 'first-start' })
  await page.fill('#myName', 'Sorin')
  await page.keyboard.press('Enter')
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

await test('with an invite link, a new user gives a name and says yes; an invite that fails says why', async () => {
  const page = await window.page({ scenario: 'first-start', link: invite() })
  await see(page, 'Your friends are waiting for you.')
  await page.fill('#myName', 'Sorin')
  await button(page, 'Next').click()
  await see(page, 'Join this room?')
  await button(page, 'Join').click()
  await see(page, 'You’re in. Welcome to summer-house.')
  const other = await window.page({ scenario: 'first-start', link: invite('1') })
  await other.fill('#myName', 'Sorin')
  await button(other, 'Next').click()
  await button(other, 'Join').click()
  await see(other, 'no longer works')
  await button(other, 'Back').click()
  assert.match(await other.inputValue('#code'), /^0C000/)
})

await test('a link joins nothing until a new user has a name', async () => {
  const page = await window.page({ scenario: 'first-start', link: invite() })
  await see(page, 'Your friends are waiting for you.')
  assert.equal(await page.locator('dialog[open]').count(), 0)
  await page.waitForFunction(() => document.activeElement?.id === 'myName')
  await button(page, 'Next').click()
  await see(page, 'Type a name of 1 to 32 characters.')
  assert.equal(await page.locator('.facts').count(), 0)
})

await test('refused and incomplete invites say what to do', async () => {
  const page = await window.page({ scenario: 'no-rooms' })
  await button(page, 'Join a room').click()
  for (const text of ['', 'hello', 'https://x/i#0400', 'A'.repeat(5000)]) {
    await page.fill('#code', text)
    await page.keyboard.press('Enter')
    await see(page, 'That’s not a whole link or code.')
    assert.equal(await page.getAttribute('#code', 'aria-invalid'), 'true')
    await page.fill('#code', 'x')
    assert.equal(await page.getAttribute('#code', 'aria-invalid'), null)
  }
  for (const [end, answer] of [['1', 'no longer works'], ['2', 'too old'], ['3', 'doesn’t exist any more'], ['4', 'wants to know you first'], ['6', 'The front desk can’t be reached.']] as const) {
    await page.fill('#code', invite(end))
    await page.keyboard.press('Enter')
    await button(page, 'Join').click()
    await see(page, answer)
    await button(page, 'Back').click()
  }
})

/** What the page asks of the service. */
async function requests(page: Page) {
  const all: string[] = []
  page.on('websocket', (socket) => socket.on('framesent', ({ payload }) => all.push(String(payload))))
  await page.reload()
  await page.waitForSelector('#page')
  return () => all.flatMap((text) => /"do":"(\w+)"/.exec(text)?.[1] ?? []).filter((name) => !['scenario', 'hello'].includes(name))
}
const hello = async (page: Page, next = 'Next') => {
  await page.fill('#myName', 'Sorin')
  await button(page, next).click()
  await page.waitForFunction(() => document.activeElement?.id === 'code')
  assert.match((await page.textContent('.hello h1'))!, /Sorin/)
}
const give = async (page: Page, text: string, next = 'Next') => {
  await page.fill('#code', text)
  await button(page, next).click()
  await page.waitForSelector('.facts')
}

await test('a pass asks first, with its name, address and words, and nothing is contacted before the yes', async () => {
  const page = await window.page({ scenario: 'first-start' })
  const asked = await requests(page)
  await hello(page)
  await give(page, link('pass'))
  await see(page, 'Join Vlad’s front desk?')
  await see(page, 'Nothing has been sent yet.')
  await page.waitForFunction(() => document.activeElement?.tagName === 'H1')
  const facts = await page.locator('.facts').innerText()
  assert.match(facts, /desk\.example\.com/)
  assert.match(facts, /\b[a-z]+-[a-z]+-[a-z]+\b/)
  assert.deepEqual(asked(), ['set_name', 'read_code'])
  await button(page, 'Join').click()
  await see(page, 'You’re in: Vlad’s front desk')
  await see(page, 'Ask a friend for an invite to a room.')
  assert.deepEqual(asked(), ['set_name', 'read_code', 'add_desk'])
  assert.equal(await page.getByRole('button', { name: 'Create a room' }).count(), 0)
  await button(page, 'Done').click()
  await see(page, 'No rooms yet')
})

await test('the second half of a double click does not say yes', async () => {
  const page = await window.page({ scenario: 'first-start' })
  const asked = await requests(page)
  await hello(page)
  await page.fill('#code', link('pass'))
  await button(page, 'Next').dblclick()
  await see(page, 'Join Vlad’s front desk?')
  await page.waitForTimeout(500)
  assert.equal(asked().includes('add_desk'), false)
})

await test('a pass that allows it leads to a room of one’s own', async () => {
  const page = await window.page({ scenario: 'first-start' })
  await hello(page)
  await give(page, code('pass', { end: '5' }))
  await button(page, 'Join').click()
  await button(page, 'Create a room').click()
  await button(page, 'Cancel').click()
  await button(page, 'Create a room').click()
  await page.fill('#roomName', 'Attic')
  await page.keyboard.press('Enter')
  await page.waitForSelector('.code')
  const dialog = await page.locator('dialog[open]').evaluate((all) => [all.scrollHeight, all.clientHeight])
  assert.ok(dialog[0]! <= dialog[1]!, `everything is in sight: ${dialog}`)
  await page.fill('#backupCheck', '0B-ZJ5')
  await page.keyboard.press('Enter')
  await page.waitForFunction(() => !document.querySelector('.greeting'))
  assert.deepEqual(await rooms(page), ['attic'])
})

await test('a refused pass, a setup that is over and a missing connection say so, in both languages', async () => {
  const say = {
    en: ['Next', 'Join', 'Set it up', 'Back', 'The front desk doesn’t let you in with this.', 'This link no longer works', 'The front desk can’t be reached.'],
    ro: ['Mai departe', 'Intră', 'Pregătește-o', 'Înapoi', 'Recepția nu te lasă să intri cu asta.', 'Linkul nu mai merge', 'Recepția nu poate fi contactată.'],
  } as const
  for (const [language, [next, join, setUp, back, refused, over, away]] of Object.entries(say)) {
    const page = await window.page({ scenario: 'first-start', language })
    await hello(page, next)
    for (const [text, yes, answer] of [[link('pass', { end: '1' }), join, refused], [link('setup', { end: '1' }), setUp, over], [link('pass', { end: '6' }), join, away]] as const) {
      await give(page, text, next)
      await button(page, yes).click()
      await see(page, answer)
      await button(page, back).click()
    }
  }
})

await test('setting up a front desk shows the backup code first, and then what comes next', async () => {
  const page = await window.page({ scenario: 'first-start' })
  await hello(page)
  await give(page, link('setup'))
  await see(page, 'Set up this front desk?')
  await see(page, 'You will be its owner.')
  await button(page, 'Set it up').click()
  await see(page, 'Keep this code somewhere safe')
  for (let i = 0; i < 3; i++) await page.keyboard.press('Escape')
  await page.waitForTimeout(200)
  assert.equal(await page.locator('dialog[open] .code').count(), 1)
  await page.fill('#backupCheck', 'AAAAA')
  await page.keyboard.press('Enter')
  await see(page, 'Those aren’t the last 5 characters.')
  await page.fill('#backupCheck', '0b qk7')
  await page.keyboard.press('Enter')
  await see(page, 'Friends meet in rooms. Create one')
  await button(page, 'Invite people').click()
  await button(page, 'Cancel').click()
  await button(page, 'Later').click()
  await choose(page, 'System', 'Front desk…')
  await see(page, 'New people')
})

await test('setting up another front desk works from the settings, too', async () => {
  const page = await window.page({ on: true })
  await choose(page, 'System', 'Settings…')
  await button(page, 'Add a front desk').click()
  await give(page, link('setup', { address: 'second.example.net' }))
  await button(page, 'Set it up').click()
  await page.fill('#backupCheck', '0BQK7')
  await page.keyboard.press('Enter')
  await see(page, 'You’re in: second.example.net')
  await button(page, 'Later').click()
  await button(page, 'Settings').or(page.getByRole('heading', { name: 'Settings' })).first().waitFor()
  await page.locator('[data-key="Front desks"]').getByText('second.example.net').waitFor()
  await button(page, 'Menu of second.example.net').waitFor()
})

await test('backup codes bring a room and a front desk back', async () => {
  const page = await window.page({ scenario: 'first-start' })
  await hello(page)
  await give(page, link('room_backup'))
  await see(page, 'Bring this room back?')
  await button(page, 'Bring it back').click()
  await see(page, 'You’re in. Welcome to attic.')
  const other = await window.page({ scenario: 'first-start' })
  await hello(other)
  await give(other, link('owner_backup'))
  await see(other, 'Bring this front desk back?')
  await button(other, 'Bring it back').click()
  await button(other, 'Invite people').waitFor()
})

await test('whoever wants to host one hears what that is, and loses nothing', async () => {
  const page = await window.page({ scenario: 'first-start' })
  await hello(page)
  await page.fill('#code', 'https://desk')
  await button(page, 'I want to host one').click()
  await see(page, 'The guide “Host a front desk”')
  await button(page, 'Back').click()
  assert.equal(await page.inputValue('#code'), 'https://desk')
})

/** Drops files on the window as the mouse would. */
const drop = (page: Page, files: [name: string, content: string | number][], act = 'drop') =>
  page.evaluate(
    ([files, act]) => {
      const dataTransfer = new DataTransfer()
      for (const [name, content] of files) dataTransfer.items.add(new File([typeof content === 'number' ? 'A'.repeat(content) : content], name))
      const event = new DragEvent(act, { bubbles: true, cancelable: true, dataTransfer })
      document.body.dispatchEvent(event)
      return event.defaultPrevented
    },
    [files, act] as const,
  )

await test('a file can be dropped anywhere, at the first start and later', async () => {
  const page = await window.page({ scenario: 'first-start' })
  await hello(page)
  assert.equal(await drop(page, [['x.alan', 'x']], 'dragover'), true)
  await page.locator('#drop').getByText('Let go').waitFor()
  assert.equal(await drop(page, [['Vlads front desk.alan', `${link('pass')}\r\n`]]), true)
  await see(page, 'Join Vlad’s front desk?')
  assert.equal(await page.locator('#drop').isVisible(), false)
  // Another one takes its place
  await drop(page, [['room.alan', link('invite')]])
  await see(page, 'Join this room?')

  const later = await window.page({ on: true })
  await drop(later, [['pass.alan', link('pass')]])
  await later.locator('dialog h1', { hasText: 'Join Vlad’s front desk?' }).waitFor()
  await button(later, 'Cancel').click()
  // While something else is open, it waits
  await roomMenu(later, 'treehouse', 'Invite a friend…')
  await drop(later, [['pass.alan', link('pass')]])
  await later.waitForTimeout(300)
  await see(later, 'Who is it for?')
  await button(later, 'Cancel').click()
  await see(later, 'Join Vlad’s front desk?')
})

await test('wrong files, large ones and several are refused, and what is in them is not shown', async () => {
  const wrong: [[string, string | number][], string][] = [
    [[['photo.png', link('pass')]], 'That’s not a file from Alan'],
    [[['pass.alan', 4097]], 'That’s not a file from Alan'],
    [[['pass.alan', 4096]], 'That’s not a file from Alan'],
    [[['pass.alan', `${link('pass')}\n${link('pass')}`]], 'That’s not a file from Alan'],
    [[['pass.alan', '\ufeffsecret words']], 'That’s not a file from Alan'],
    [[['pass.alan', '']], 'That’s not a file from Alan'],
    [[['a.alan', link('pass')], ['b.alan', link('pass')]], 'One file at a time'],
  ]
  const page = await window.page({ scenario: 'first-start' })
  await hello(page)
  for (const [files, answer] of wrong) {
    await drop(page, files)
    await page.locator('.error').getByText(answer).waitFor()
    assert.equal(await page.inputValue('#code'), '')
    await page.fill('#code', 'x')
    await page.fill('#code', '')
  }
  const later = await window.page({ on: true })
  await drop(later, [['photo.png', 'x']])
  await later.locator('#toast.error').getByText('That’s not a file from Alan').waitFor()
  await drop(later, [['a.alan', 'x'], ['b.alan', 'x']])
  await later.locator('#toast.error').getByText('One file at a time').waitFor()
  assert.equal(await later.locator('dialog[open]').count(), 0)
})

await test('a file can be chosen with the keyboard', async () => {
  const page = await window.page({ scenario: 'first-start' })
  // Early: on a slow PC, the browser would not report the choice yet when Enter is pressed
  const chosen = page.waitForEvent('filechooser')
  await hello(page)
  await page.focus('.dropHere button')
  await page.keyboard.press('Enter')
  const chooser = await chosen
  assert.equal(chooser.isMultiple(), false)
  await chooser.setFiles({ name: 'Vlads front desk.alan', mimeType: '', buffer: Buffer.from(link('pass')) })
  await see(page, 'Join Vlad’s front desk?')
})

await test('a file that Alan is opened with asks at once, and a wrong one says so', async () => {
  const page = await window.page({ on: true, file: `${link('pass')}\n` })
  await page.locator('dialog h1', { hasText: 'Join Vlad’s front desk?' }).waitFor()
  await page.waitForTimeout(400)
  await checkAccess(page, 'opened with a pass')
  await button(page, 'Join').click()
  await see(page, 'You’re in: Vlad’s front desk')
  const wrong = await window.page({ on: true, file: 'secret words' })
  await see(wrong, 'That’s not a file from Alan')
  assert.equal(await wrong.inputValue('#code'), '')
  const unreadable = await window.page({ on: true, badFile: true })
  await unreadable.locator('#toast.error').getByText('That’s not a file from Alan').waitFor()
})

await test('names in a pass stay text, and hidden characters are refused', async () => {
  const page = await window.page({ scenario: 'first-start' })
  await hello(page)
  await give(page, link('pass', { name: '<img src=x onerror=alert(1)>' }))
  await see(page, 'Join <img src=x onerror=alert(1)>?')
  assert.equal(await page.locator('#app img').count(), 0)
  await button(page, 'Back').click()
  await page.fill('#code', link('pass', { name: 'Vlad\u202egnp' }))
  await button(page, 'Next').click()
  await see(page, 'That’s not a whole link or code.')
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
  await button(page, 'Open my-game.treehouse.alan in the browser').click()
  assert.equal((await opened).text(), 'open https://my-game.treehouse.alan/')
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
  await page.getByText('books.my-things.alan').waitFor()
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
  await button(page, 'Add').click()
  await page.locator('.rows strong', { hasText: /^map\.treehouse\.alan$/ }).waitFor()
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
  assert.deepEqual(await items('Vlad'), ['Copy vlad.treehouse.alan', 'Copy 10.213.1.7', 'Details…'])
  assert.deepEqual(await items('Andrei'), ['Copy andrei.treehouse.alan', 'Copy 10.213.1.9', 'Details…', 'Remove from the room…'])
  assert.equal(await entry('Andrei').getByText('·').count(), 0)
  await page.keyboard.press('Escape')
  await settings(page, 'cousins')
  await entry('Dragoș').getByText('· Owner').waitFor()
  assert.deepEqual((await items('Dragoș')).slice(2), ['Details…'])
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
  assert.equal(await marked(), 'Front desk…')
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
  assert.deepEqual((await page.locator('#menu button').allInnerTexts()).map((text) => text.trim()), ['Open my-game.treehouse.alan', 'Copy the link'])
  await page.locator('#menu').getByText('Copy the link').click()
  await see(page, 'Copied.')
  assert.equal(await page.evaluate(() => navigator.clipboard.readText()), 'https://my-game.treehouse.alan/')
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
  assert.match(await page.evaluate(() => navigator.clipboard.readText()), /^https:\/\/desk\.example\.com\/i#0C/)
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
  assert.equal((await opened).text(), 'open https://my-game.treehouse.alan/')
})

await test('a website without a given name opens under the name of its PC', async () => {
  const page = await window.page({ on: true })
  const opened = page.waitForEvent('console', (message) => message.text().startsWith('open '))
  await button(page, 'Open old-laptop.my-things.alan in the browser').click()
  assert.equal((await opened).text(), 'open http://old-laptop.my-things.alan/')
  await choose(page, 'Menu of Andrei', 'Details…')
  await button(page, 'Copy the address of Andrei: andrei.treehouse.alan').click()
  assert.equal(await page.evaluate(() => navigator.clipboard.readText()), 'andrei.treehouse.alan')
})

await test('a folded room stays folded', async () => {
  const page = await window.page({ on: true })
  await button(page, 'treehouse').click()
  await page.getByText('minecraft.treehouse.alan').waitFor({ state: 'detached' })
  await page.reload()
  await see(page, 'books.my-things.alan')
  assert.equal(await page.getByText('minecraft.treehouse.alan').count(), 0)
  assert.equal(await button(page, 'treehouse').getAttribute('aria-expanded'), 'false')
})

await test('a member gets a short menu', async () => {
  const page = await window.page({ on: true })
  await roomMenu(page, 'cousins', 'Switch this room on')
  await page.getByText('Dragoș').click({ button: 'right' })
  assert.deepEqual((await page.locator('#menu button').allInnerTexts()).map((text) => text.trim()).slice(2), ['Details…'])
  await page.locator('#menu').getByText('Details…').click()
  await see(page, 'Owner')
  assert.equal(await page.locator('dialog select, dialog input').count(), 0)
  await button(page, 'Close').click()
})

await test('the page of a front desk is only for its owner', async () => {
  const page = await window.page({ scenario: 'crowd', on: true })
  await button(page, 'System').click()
  await page.locator('#menu').getByText('Settings…').waitFor()
  assert.equal(await page.locator('#menu').getByText('Front desk').count(), 0)
  const admin = await window.page({ on: true })
  await choose(admin, 'System', 'Front desk…')
  await choose(admin, 'Menu of Maria', 'Ban…')
  await admin.locator('dialog button.danger').click()
  await admin.locator('[data-key="Devices"] li', { hasText: 'Maria' }).getByText('banned').waitFor()
  await choose(admin, 'Menu of Maria', 'Unban')
})

await test('saying no to Windows is not an error, and changes nothing', async () => {
  const page = await window.page({ scenario: 'declined', on: true })
  await choose(page, 'System', 'Front desk…')
  await see(page, 'Windows asks for permission')
  const maria = page.locator('[data-key="Devices"] li', { hasText: 'Maria' })
  await maria.getByText('can create rooms').waitFor()
  await choose(page, 'Menu of Maria', 'Stop them creating rooms')
  await see(page, 'Nothing was changed.')
  assert.equal(await page.locator('#toast.error').count(), 0)
  await maria.getByText('can create rooms').waitFor()
})

/** Reads the QR code from the picture that the window shows, with the light edge inside the picture alone. */
async function scanned(page: Page) {
  // While the dialog fades in, there is nothing to read yet
  await page.waitForFunction(() => document.querySelector('.qr')!.closest('dialog')!.getAnimations({ subtree: true }).every((one) => one.playState !== 'running'))
  const box = (await page.locator('.qr').boundingBox())!
  // Only whole pixels of it: half a pixel beside it is the dialog
  const [x, y] = [Math.ceil(box.x), Math.ceil(box.y)]
  const shot = await page.screenshot({ clip: { x, y, width: Math.floor(box.x + box.width) - x, height: Math.floor(box.y + box.height) - y } })
  const pixels = await page.evaluate(async (base64) => {
    const bytes = Uint8Array.from(atob(base64), (letter) => letter.charCodeAt(0))
    const picture = await createImageBitmap(new Blob([bytes], { type: 'image/png' }))
    const canvas = new OffscreenCanvas(picture.width, picture.height).getContext('2d')!
    canvas.drawImage(picture, 0, 0)
    return { width: picture.width, height: picture.height, data: [...canvas.getImageData(0, 0, picture.width, picture.height).data] }
  }, shot.toString('base64'))
  return scan(pixels)
}
const newPass = async (page: Page, words: { system: string; desk: string; invite: string; make: string }) => {
  await choose(page, words.system, words.desk)
  await button(page, words.invite).click()
  await button(page, words.make).click()
  await page.waitForSelector('.qr')
}
const words = {
  en: { system: 'System', desk: 'Front desk…', invite: 'Invite people', make: 'Make a pass' },
  ro: { system: 'Sistem', desk: 'Recepție…', invite: 'Invită oameni', make: 'Fă un permis' },
}

await test('the QR code can be scanned in every look, light and dark, and holds the link', async () => {
  for (const style of ['classic', 'shell', 'display'] as const) {
    for (const dark of [false, true]) {
      const language = dark ? 'ro' : 'en'
      const page = await window.page({ on: true, style, dark, language })
      await newPass(page, words[language])
      const { text, point, quiet } = await scanned(page)
      assert.equal(text, await page.inputValue('#link'))
      assert.ok(point >= 4 && quiet >= 3.7, `${point} ${quiet}`)
      const wide = await page.evaluate(() => document.querySelector('dialog')!.scrollWidth > document.querySelector('dialog')!.clientWidth)
      assert.equal(wide, false)
      await checkAccess(page, `pass ${style} ${language}`)
      await page.context().close()
    }
  }
})

await test('a room’s invite has a QR code and a file, too', async () => {
  const page = await window.page({ on: true })
  await roomMenu(page, 'treehouse', 'Invite a friend…')
  await button(page, 'Make a link').click()
  await page.waitForSelector('.qr')
  const url = await page.inputValue('#link')
  assert.equal((await scanned(page)).text, url)
  const saved = page.waitForEvent('console', (message) => message.text().startsWith('save '))
  await button(page, 'Save as file').click()
  assert.deepEqual(JSON.parse((await saved).text().slice(5)), { name: 'treehouse', link: url })
  await see(page, 'Saved in your downloads: treehouse.alan')
})

await test('the owner makes a pass, sees it in the list and withdraws it', async () => {
  const page = await window.page({ on: true })
  await choose(page, 'System', 'Front desk…')
  const list = page.locator('[data-key="New people"] li')
  await list.filter({ hasText: 'School friends' }).getByText('2 of 10 used · until').waitFor()
  await list.filter({ hasText: 'Gabi' }).getByText('1 of 1 used · used up').waitFor()
  await list.filter({ hasText: 'Last summer' }).getByText('3 of 5 used · expired').waitFor()
  assert.equal(await button(page, 'Menu of Gabi').count(), 0)
  await button(page, 'Invite people').click()
  assert.deepEqual([await page.inputValue('#uses'), await page.locator('input[name=days]:checked').inputValue(), await page.locator('#mayCreate').isChecked(), await page.inputValue('#deskName')], ['1', '7', false, 'Vlad\'s front desk'])
  for (const bad of ['0', '51', 'x', '']) {
    await page.fill('#uses', bad)
    await button(page, 'Make a pass').click()
    await see(page, 'Type a number from 1 to 50.')
  }
  await page.fill('#uses', '12')
  await page.fill('#deskName', ' ')
  await button(page, 'Make a pass').click()
  await see(page, 'Type a name of 1 to 32 characters.')
  await page.fill('#deskName', 'The treehouse gang')
  await page.getByRole('radio', { name: '30 days' }).check()
  await page.getByRole('switch', { name: 'May create rooms' }).check()
  await page.fill('#note', 'Football')
  await button(page, 'Make a pass').click()
  await see(page, 'Whoever has this can join until it is used up.')
  await see(page, 'It lets in 12 PCs')
  await page.waitForFunction(() => document.activeElement?.id === 'copyLink')
  // It is shown only now, so a click beside it closes nothing
  await page.mouse.click(5, 300)
  const url = await page.inputValue('#link')
  await button(page, 'Copy the link').click()
  assert.equal(await page.evaluate(() => navigator.clipboard.readText()), url)
  await button(page, 'Done').click()
  await list.filter({ hasText: 'Football' }).getByText('0 of 12 used').waitFor()
  await list.filter({ hasText: 'Football' }).getByText('can create rooms').waitFor()
  await choose(page, 'Menu of Football', 'Withdraw…')
  await see(page, 'Whoever is in already stays in.')
  await page.locator('dialog button.danger').click()
  await see(page, 'The pass is withdrawn.')
  await list.filter({ hasText: 'Football' }).waitFor({ state: 'detached' })

  // What comes out goes in again
  await drop(page, [['The treehouse gang.alan', url]])
  await page.locator('dialog h1', { hasText: 'Join The treehouse gang?' }).waitFor()
  await see(page, 'You already use this front desk.')
})

await test('the owner decides whether invites let new people in', async () => {
  const page = await window.page({ on: true })
  await choose(page, 'System', 'Front desk…')
  await see(page, 'gets in without a pass')
  await page.locator('#letIn').click()
  await see(page, 'New people need a pass from you first.')
  assert.equal(await page.locator('#letIn').isChecked(), false)
  const no = await window.page({ scenario: 'declined', on: true })
  await choose(no, 'System', 'Front desk…')
  await no.locator('#letIn').click()
  await see(no, 'Nothing was changed.')
  assert.equal(await no.locator('#letIn').isChecked(), true)
})

await test('several front desks are named where there is a choice', async () => {
  const page = await window.page({ scenario: 'desks', on: true })
  await choose(page, 'System', 'Front desk: Constantin-Alexandru Brâncoveanu…')
  await page.locator('#page h1', { hasText: 'Constantin-Alexandru Brâncoveanu' }).waitFor()
  await choose(page, 'System', 'Front desk: Vlad\'s front desk…')
  await page.locator('#page h1', { hasText: 'Vlad\'s front desk' }).waitFor()
  await page.keyboard.press('Escape')
  await choose(page, 'Room', 'Create a room…')
  assert.deepEqual(await page.locator('#desk option').allInnerTexts(), ['Vlad\'s front desk', 'Constantin-Alexandru Brâncoveanu'])
  await page.fill('#roomName', 'Attic')
  await page.selectOption('#desk', { label: 'Constantin-Alexandru Brâncoveanu' })
  await button(page, 'Create').click()
  await page.waitForSelector('.code')
  const one = await window.page({ on: true })
  await choose(one, 'Room', 'Create a room…')
  await one.waitForSelector('#roomName')
  assert.equal(await one.locator('#desk').count(), 0)
})

await test('a front desk is removed only when nothing depends on it', async () => {
  const page = await window.page({ scenario: 'desks', on: true })
  await choose(page, 'System', 'Settings…')
  const remove = async (name: string) => {
    await choose(page, `Menu of ${name}`, 'Remove…')
    await page.locator('dialog button.danger').click()
  }
  await remove('Vlad\'s front desk')
  await see(page, 'You still have rooms at this front desk.')
  await button(page, 'Cancel').click()
  await remove('Constantin-Alexandru Brâncoveanu')
  await see(page, 'This is the only PC that runs this front desk')
  await button(page, 'Cancel').click()
  await remove('games.example.net')
  await see(page, 'games.example.net is removed.')
  await button(page, 'Menu of games.example.net').waitFor({ state: 'detached' })
})

await test('nothing about joining is cut off, in any look, language or with long names', async () => {
  const long = { name: 'Wolfeschlegelsteinhausenbergerdo', address: `${'a-very-long-label-'.repeat(3)}x.somebody-else.example.org` }
  const looks: Look[] = (['classic', 'shell', 'display'] as const).flatMap((style) => [{ style, language: 'en' }, { style, language: 'ro', dark: true }, { style, language: 'ro', width: 240, height: 360 }])
  const texts = { en: ['Next', 'Join'], ro: ['Mai departe', 'Intră'] } as const
  for (const look of looks) {
    const [next, yes] = texts[look.language as 'en' | 'ro']
    const page = await window.page({ scenario: 'first-start', ...look })
    const about = `${look.style} ${look.language} ${look.width ?? ''}`
    const fits = async (step: string) => {
      const wide = await page.evaluate(() => [document.documentElement, ...document.querySelectorAll('#page, .head, #page p, #page button, #page dd, .hello h1')].filter((one) => one.scrollWidth > one.clientWidth + 1).map((one) => one.outerHTML.slice(0, 80)))
      assert.deepEqual(wide, [], `${about} ${step}`)
      await checkAccess(page, `${about} ${step}`)
    }
    await hello(page, next)
    await fits('code')
    if (!look.width) {
      const last = await page.locator('#page button').last().evaluate((one) => one.getBoundingClientRect().bottom - document.getElementById('page')!.getBoundingClientRect().bottom)
      assert.ok(last <= 0, `${about}: ${last} pixels of the last button are out of sight`)
    }
    await give(page, link('pass', { ...long, end: '1' }), next)
    await fits('question')
    await button(page, yes).click()
    await page.waitForSelector('.error')
    await fits('refused')
    await page.context().close()
  }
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

await test('after an update Alan switches on again if he was on, once', async () => {
  const kept = (page: Page) => page.evaluate(() => localStorage.getItem('on-before-update'))
  const on = await window.page({ on: true, update: '0.4.0' })
  await button(on, 'Update').click()
  await see(on, 'Say yes when Windows asks.')
  const note = JSON.parse((await kept(on))!)
  assert.ok(Math.abs(note.at - Date.now()) < 5000)
  const no = await window.page({ on: true, update: '0.4.0', answer: 'not_changed' })
  await button(no, 'Update').click()
  await see(no, 'Finish your game first')
  assert.equal(await kept(no), null)
  const off = await window.page({ update: '0.4.0' })
  await button(off, 'Update').click()
  await see(off, 'Say yes when Windows asks.')
  assert.equal(await kept(off), null)

  /** A start with a note that an Alan of this version has left. */
  const start = async (version: string, minutes: number) => {
    const page = await window.page()
    await page.evaluate(([version, at]) => localStorage.setItem('on-before-update', JSON.stringify({ version, at })), [version, Date.now() - minutes * 60_000] as const)
    await page.reload()
    await page.waitForSelector('#power')
    return page
  }
  const page = await start('0.0.1', 1)
  await see(page, 'You’re online')
  assert.equal(await kept(page), null)
  await page.reload()
  await see(page, 'You’re offline')
  for (const [version, minutes] of [[note.version, 1], ['0.0.1', 6]] as const) {
    const page = await start(version, minutes)
    await page.waitForTimeout(500)
    assert.equal(await page.getAttribute('.head', 'data-look'), 'off')
    assert.equal(await kept(page), null)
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
