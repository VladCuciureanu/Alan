/**
 * node test/live.ts: the real program (built as in program.ts) with the stand-in service, on
 * Windows. Opens windows for a few seconds.
 */
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { invite, link } from './browser.ts'
import { data, ended, look, run, stop, target, tidy, wait } from './program.ts'

/** Whether the program's window can be seen. */
function shown(pid: number) {
  const script = `Add-Type 'using System;using System.Text;using System.Runtime.InteropServices;public class W{public delegate bool P(IntPtr h,IntPtr l);
[DllImport("user32.dll")]public static extern bool EnumWindows(P p,IntPtr l);[DllImport("user32.dll")]public static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);
[DllImport("user32.dll")]public static extern bool IsWindowVisible(IntPtr h);[DllImport("user32.dll",CharSet=CharSet.Unicode)]public static extern int GetWindowText(IntPtr h,StringBuilder s,int n);
public static bool Shown(uint pid){bool seen=false;EnumWindows((h,l)=>{uint p;GetWindowThreadProcessId(h,out p);var s=new StringBuilder(9);GetWindowText(h,s,9);if(p==pid&&s.ToString()=="Alan"&&IsWindowVisible(h))seen=true;return true;},IntPtr.Zero);return seen;}}'
[W]::Shown(${pid})`
  return execFileSync('powershell', ['-NoProfile', '-EncodedCommand', Buffer.from(script, 'utf16le').toString('base64')], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim() === 'True'
}

/** The color near the top of the icon that Windows shows for the program's window, and the icon as a picture. */
function windowIcon(pid: number, picture: string) {
  const script = `Add-Type -AssemblyName System.Drawing;Add-Type 'using System;using System.Text;using System.Runtime.InteropServices;public class I{public delegate bool P(IntPtr h,IntPtr l);
[DllImport("user32.dll")]public static extern bool EnumWindows(P p,IntPtr l);[DllImport("user32.dll")]public static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);
[DllImport("user32.dll",CharSet=CharSet.Unicode)]public static extern int GetWindowText(IntPtr h,StringBuilder s,int n);[DllImport("user32.dll")]public static extern IntPtr SendMessage(IntPtr h,int m,IntPtr w,IntPtr l);
public static IntPtr Of(uint pid){IntPtr icon=IntPtr.Zero;EnumWindows((h,l)=>{uint p;GetWindowThreadProcessId(h,out p);var s=new StringBuilder(9);GetWindowText(h,s,9);if(p==pid&&s.ToString()=="Alan")icon=SendMessage(h,0x7F,IntPtr.Zero,IntPtr.Zero);return true;},IntPtr.Zero);return icon;}}'
$b=[Drawing.Icon]::FromHandle([I]::Of(${pid})).ToBitmap();$b.Save('${picture}');$c=$b.GetPixel($b.Width/2,$b.Height/8);"$($c.R) $($c.G) $($c.B)"`
  const answer = execFileSync('powershell', ['-NoProfile', '-EncodedCommand', Buffer.from(script, 'utf16le').toString('base64')], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] })
  return answer.trim().split(' ').map(Number) as [number, number, number]
}

const program = `${target}/debug/alan-app.exe`

// Without a service
{
  const app = run(program, `\\\\.\\pipe\\alan-nobody-${process.pid}`)
  const { browser, page } = await look(app)
  // The second where Alan itself is installed
  await page.getByText(/A part of Alan is missing on this PC|Alan’s background part didn’t start/).waitFor({ timeout: 20_000 })
  await browser.close()
  await stop(app)
  console.log('ok      says that the service is missing')
}

const pipe = `\\\\.\\pipe\\alan-live-${process.pid}`
const service = run(`${target}/debug/examples/fake-service.exe`, pipe, 'friends')
await new Promise((ready) => service.stdout.once('data', ready))
// Where the window was the last time; the test build has a folder of its own
const folder = join(process.env.LOCALAPPDATA!, 'alan.app.test')
const place = { x: 60, y: 70, width: 500, height: 600 }
mkdirSync(folder, { recursive: true })
writeFileSync(join(folder, 'window.json'), JSON.stringify(place))
const app = run(program, pipe)
try {
  const { browser, page } = await look(app)
  const problems: string[] = []
  page.on('console', (message) => message.type() === 'error' && problems.push(message.text()))
  page.on('pageerror', (error) => problems.push(error.message))
  await page.getByText('You’re offline').waitFor()
  assert.deepEqual(await page.evaluate(() => [innerWidth, innerHeight].map((points) => Math.round(points * devicePixelRatio))), [place.width, place.height])
  await page.reload()
  await page.click('#power')
  await page.getByText('You’re online').waitFor()
  console.log('ok      connects, also after a reload')

  const refused = await page.evaluate(async () => {
    const { invoke } = (window as unknown as { __TAURI_INTERNALS__: { invoke: (name: string, args?: object) => Promise<unknown> } }).__TAURI_INTERNALS__
    const attempt = (name: string, args?: object) => invoke(name, args).then(() => 'allowed', (error) => JSON.stringify(error))
    const box = document.createElement('div')
    let html = 'allowed'
    try {
      box.innerHTML = '<b>x</b>'
    } catch {
      html = 'refused'
    }
    return {
      html,
      command: await attempt('request', { request: { do: 'shell', command: 'calc' } }),
      name: await attempt('open_name', { name: 'example.com', https: true }),
      window: await attempt('plugin:window|close', { label: 'main' }),
      fetch: await fetch('https://example.com/').then(() => 'allowed', () => 'refused'),
    }
  })
  assert.equal(refused.html, 'refused')
  assert.match(refused.command, /unknown variant/)
  assert.match(refused.name, /not_alan/)
  assert.match(refused.window, /not allowed/)
  assert.equal(refused.fetch, 'refused')
  problems.length = 0
  console.log('ok      refuses HTML from text, unknown commands, other addresses and other sites')

  const second = run(program, pipe, `alan://join#${invite()}`)
  assert.equal(await ended(second), 0)
  await page.waitForSelector('dialog[open]')
  await page.getByText('Join this room?').waitFor()
  await wait(500)
  assert.equal(await page.getByText('summer-house').count(), 0)
  await page.getByRole('button', { name: 'Join', exact: true }).click()
  await page.getByText('Welcome to summer-house').waitFor()
  console.log('ok      a second start passes its link on, and only the click joins')

  // As a double click does it
  const file = join(data, 'Vlads front desk.alan')
  writeFileSync(file, `${link('pass')}\r\n`)
  assert.equal(await ended(run(program, pipe, file)), 0)
  await page.getByText('Join Vlad’s front desk?').waitFor()
  // A web page could open a link just before the click on "Join": it waits until the question is gone
  assert.equal(await ended(run(program, pipe, `alan://join#${invite()}`)), 0)
  await wait(500)
  assert.equal(await page.getByText('Join Vlad’s front desk?').isVisible(), true)
  await page.getByRole('button', { name: 'Cancel' }).click()
  await page.getByText('Join this room?').waitFor()
  await page.getByRole('button', { name: 'Cancel' }).click()
  writeFileSync(join(data, 'large.alan'), 'A'.repeat(5000))
  assert.equal(await ended(run(program, pipe, join(data, 'large.alan'))), 0)
  await page.getByText('That’s not a file from Alan').waitFor()
  assert.equal(await page.locator('dialog[open]').count(), 0)
  console.log('ok      a second start passes its file on, refuses a large one, and a link replaces no question')

  const accent = await page.evaluate(() => (window as unknown as { __TAURI_INTERNALS__: { invoke: (name: string) => Promise<string | null> } }).__TAURI_INTERNALS__.invoke('accent'))
  assert.match(accent ?? '', /^#[\da-f]{6}$/)
  console.log(`ok      knows the system's color: ${accent}`)

  windowIcon(app.pid!, `${target}/icon-system.png`)
  await page.getByRole('button', { name: 'System', exact: true }).click()
  await page.getByRole('menuitem', { name: 'Settings…' }).click()
  await page.getByRole('radio', { name: 'Cherry' }).check()
  await wait(500)
  const [red, green, blue] = windowIcon(app.pid!, `${target}/icon-cherry.png`)
  assert.ok(red > green + 60 && red > blue + 60, `${red} ${green} ${blue}`)
  await page.getByRole('button', { name: 'Back' }).click()
  console.log('ok      the icon in the taskbar has the color of the window')

  if (process.argv[2]) await page.screenshot({ path: process.argv[2] })
  assert.deepEqual(problems, [])

  // Closing hides the window, by its own button and by Alt+F4 alike, and the connection stays
  const close = page.getByRole('button', { name: 'Close the window' })
  assert.equal(shown(app.pid!), true)
  await close.click()
  await page.getByRole('button', { name: 'Got it' }).click()
  await wait(500)
  assert.equal(shown(app.pid!), false)
  assert.equal(await ended(run(program, pipe)), 0)
  await wait(500)
  assert.equal(shown(app.pid!), true)
  execFileSync('taskkill', ['/pid', String(app.pid)])
  await wait(700)
  assert.equal(shown(app.pid!), false)
  assert.equal(app.exitCode, null)
  await page.getByText('You’re online').waitFor()
  console.log('ok      closing hides the window, a second start brings it back, and Alan stays connected')

  assert.equal(await ended(run(program, pipe)), 0)
  await wait(500)
  const end = ended(app)
  await page.getByRole('button', { name: 'System', exact: true }).click()
  const quit = page.getByRole('menuitem', { name: 'Quit Alan' })
  await quit.waitFor()
  // The answer may not come any more
  void quit.click().catch(() => {})
  assert.equal(await Promise.race([end, wait(10_000)]), 0)
  await browser.close()
  assert.deepEqual(JSON.parse(readFileSync(join(folder, 'window.json'), 'utf8')), place)
  console.log('ok      opens where it was, and notes the place')
  console.log('ok      Quit ends the program')
} finally {
  await stop(app)
  await stop(service)
  await tidy()
}
