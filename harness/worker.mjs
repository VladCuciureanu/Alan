// Runs the control service on this PC for tests, with the public keys that the tests use.
//
//     node worker.mjs [port] [Alan key] [admin ids]
//
// It signs addresses with a key that the tests know, and prints the public half.
//
// Its data goes to harness/run/, which Git ignores, and starts empty.
import { spawn } from 'node:child_process'
import { createPrivateKey, createPublicKey } from 'node:crypto'
import { rmSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

const [port = '8791', alan, admins] = process.argv.slice(2)
const folder = fileURLToPath(new URL('../worker/', import.meta.url))
const data = fileURLToPath(new URL(`run/worker-${port}`, import.meta.url))
if (!process.env.KEEP) rmSync(data, { recursive: true, force: true })
// The tests' keys are public knowledge: 32 times the same byte. The service gets their public halves.
const publicHalf = (byte) => {
  const pkcs8 = Buffer.concat([Buffer.from('302e020100300506032b657004220420', 'hex'), Buffer.alloc(32, byte)])
  const key = createPublicKey(createPrivateKey({ key: pkcs8, format: 'der', type: 'pkcs8' }))
  return key.export({ format: 'der', type: 'spki' }).subarray(-32).toString('hex')
}
const ADDRESS = 0x31
const testAlan = publicHalf(2)
const testAdmins = [11, 12, 13, 14, 15].map(publicHalf).join(',')
console.log(`ALAN_ADDRESS_KEY=${publicHalf(ADDRESS)}`)
const wrangler = fileURLToPath(new URL('../worker/node_modules/wrangler/bin/wrangler.js', import.meta.url))
const child = spawn(
  process.execPath,
  [
    wrangler, 'dev', '--local', '--ip', '127.0.0.1', '--port', port, '--persist-to', data, '--show-interactive-dev-session=false',
    '--var', `ALAN_KEY:${alan ?? testAlan}`, '--var', `ADMIN_IDS:${admins ?? testAdmins}`,
    '--var', `ADDRESS_KEY:${Buffer.alloc(32, ADDRESS).toString('hex')}`,
  ],
  { cwd: folder, stdio: 'inherit', env: { ...process.env, WRANGLER_SEND_METRICS: 'false', CI: '1' } },
)
for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => child.kill())
child.on('exit', (code) => process.exit(code ?? 1))
