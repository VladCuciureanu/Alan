// A front desk with https, for a virtual machine: test-admin.ps1 has made the address, its name and the certificate.
//
//     node desk.mjs <IPv4> <https address>
import { readFileSync } from 'node:fs'
import { connect } from 'node:net'
import { createServer } from 'node:tls'

const PORT = '8787'
const [ip, address] = process.argv.slice(2)
process.argv.splice(2, 2, PORT, address)
const options = { pfx: readFileSync(new URL('../desk.pfx', import.meta.url)), passphrase: 'trial', ALPNProtocols: ['http/1.1'] }
createServer(options, (from) => {
  const to = connect(Number(PORT), '127.0.0.1')
  for (const [a, b] of [[from, to], [to, from]]) {
    a.pipe(b)
    a.on('error', () => b.destroy()).on('close', () => b.destroy())
  }
}).on('tlsClientError', (error) => console.log('tls', error.message)).listen(443, ip)
await import('../tests/front-desk.mjs')
