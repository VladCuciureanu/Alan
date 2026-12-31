// Runs a front desk on this PC for tests.
//
//     node front-desk.mjs [port] [address]
//
// The address is for the link, if something else stands in front of the port.
//
// Its data goes to tests/run/, which Git ignores, and starts empty. So does the link that makes somebody its owner:
// tests/run/front-desk-<port>/setup-link. The key in it is public knowledge, 32 times the same byte.
import { spawn } from 'node:child_process'
import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { newSetup, setupLink, waitForDesk } from '../front-desk/scripts/link.mjs'

const [port = '8791', address = `http://127.0.0.1:${port}`] = process.argv.slice(2)
const folder = fileURLToPath(new URL('../front-desk/', import.meta.url))
const data = fileURLToPath(new URL(`run/front-desk-${port}`, import.meta.url))
if (!process.env.KEEP) rmSync(data, { recursive: true, force: true })
mkdirSync(data, { recursive: true })
const { secret, setting } = newSetup(Buffer.alloc(32, 2))
const wrangler = fileURLToPath(new URL('../front-desk/node_modules/wrangler/bin/wrangler.js', import.meta.url))
const child = spawn(
  process.execPath,
  [
    wrangler, 'dev', '--local', '--ip', '127.0.0.1', '--port', port,
    // Of its own, else two that start together want the same one.
    '--inspector-port', String(Number(port) + 1000), '--persist-to', data, '--show-interactive-dev-session=false',
    '--var', `SETUP:${setting}`,
  ],
  { cwd: folder, stdio: 'inherit', env: { ...process.env, WRANGLER_SEND_METRICS: 'false', CI: '1' } },
)
for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => child.kill())
child.on('exit', (code) => process.exit(code ?? 1))
const about = await waitForDesk(`http://127.0.0.1:${port}`, 60, setting)
if (about) writeFileSync(`${data}/setup-link`, setupLink(about.desk, secret, address))
console.log(about ? `Setup link: ${data}/setup-link` : 'The front desk does not answer.')
