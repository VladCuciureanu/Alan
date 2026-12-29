// What the programs in the trial do, on Windows and in the containers. Each command prints one line.
//
//     listen <name> <tcp|udp>:<port>...   a server for the commands below; ends by itself after 10 minutes
//     find <own address>                  who answers OpenTTD's question by broadcast: "<address> after <n> ms, ..."
//     game <address>                      OpenTTD's server information by TCP
//     open <tcp|udp> <address> <port>     "open <name>" or "closed"
//     rtt <address> <port>                median time of a small message by TCP
//     speed <address> <port> <down|up> <MB>
//     browse <program> <folder> <url>     the text of the page in Edge or Chrome without a window, or the browser's error
//     page <port>                         a web page, in plain http
import dgram from 'node:dgram'
import http from 'node:http'
import net from 'node:net'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { join } from 'node:path'

const [command, ...args] = process.argv.slice(2)
const wait = (ms) => new Promise((done) => setTimeout(done, ms))
const connect = async (address, port) => {
  const socket = net.connect({ host: address, port: Number(port), noDelay: true })
  const late = setTimeout(() => socket.destroy(new Error('timeout')), 4000)
  await once(socket, 'connect').finally(() => clearTimeout(late))
  socket.on('error', () => {})
  return socket
}
/** The first `length` bytes that arrive, or all if the other side ends. */
const read = async (socket, length = 1) => {
  const parts = []
  for await (const part of socket.iterator({ destroyOnReturn: false })) {
    parts.push(part)
    if ((length -= part.length) <= 0) break
  }
  return Buffer.concat(parts)
}

function serve(name, socket) {
  let mode = ''
  let left = 0
  socket.setNoDelay(true).on('error', () => {})
  socket.on('data', (data) => {
    if (!mode) {
      const [what, size] = data.toString('latin1').split('\n')[0].split(' ')
      if (what === 'who') return socket.end(name)
      mode = what
      left = Number(size)
      if (mode === 'down') return socket.end(Buffer.alloc(left, 'x'))
      return socket.write('ready')
    }
    if (mode === 'echo') return socket.write(data)
    if ((left -= data.length) <= 0) socket.end('done')
  })
}

const commands = {
  async listen(name, ...ports) {
    for (const [protocol, port] of ports.map((one) => one.split(':'))) {
      if (protocol === 'tcp') await once(net.createServer((socket) => serve(name, socket)).listen(Number(port), '0.0.0.0'), 'listening')
      else {
        const socket = dgram.createSocket('udp4')
        socket.on('message', (data, from) => {
          // To a player who looks for servers, this is one of OpenTTD.
          const answer = data.equals(Buffer.from([3, 0, 0])) ? Buffer.from([3, 0, 1]) : name
          socket.send(answer, from.port, from.address)
        })
        socket.bind(Number(port), '0.0.0.0')
        await once(socket, 'listening')
      }
    }
    setTimeout(() => process.exit(), 600_000)
    return 'listening'
  },
  async find(own) {
    const socket = dgram.createSocket('udp4')
    socket.bind(0, own)
    await once(socket, 'listening')
    socket.setBroadcast(true)
    const start = performance.now()
    const found = new Map()
    socket.on('message', (data, from) => {
      if (data.equals(Buffer.from([3, 0, 1])) && from.port === 3979 && !found.has(from.address)) found.set(from.address, performance.now() - start)
    })
    socket.send(Buffer.from([3, 0, 0]), 3979, '10.213.255.255')
    await wait(2500)
    return [...found].map(([address, ms]) => `${address} after ${ms.toFixed(1)} ms`).join(', ') || 'nobody'
  },
  async game(address) {
    const socket = await connect(address, 3979)
    socket.write(Buffer.from([3, 0, 7]))
    const answer = await read(socket, 20)
    if (answer[2] !== 6) throw new Error(`unexpected answer ${answer.toString('hex')}`)
    return (answer.toString('latin1').match(/[ -~]{4,}/g) ?? []).join(' | ')
  },
  async open(protocol, address, port) {
    if (protocol === 'udp') {
      const socket = dgram.createSocket('udp4')
      socket.on('error', () => {})
      const answer = once(socket, 'message').then(([data]) => `open ${data}`, () => 'closed')
      for (let i = 0; i < 3; i++) setTimeout(() => socket.send('who', Number(port), address), i * 400)
      return Promise.race([answer, wait(2500).then(() => 'closed')])
    }
    const socket = await connect(address, port).catch(() => null)
    if (!socket) return 'closed'
    socket.write('who\n')
    return `open ${await read(socket)}`
  },
  async rtt(address, port) {
    const socket = await connect(address, port)
    socket.write('echo\n')
    await read(socket, 5)
    const times = []
    for (let i = 0; i < 30; i++) {
      const start = performance.now()
      socket.write('0123456789')
      await read(socket, 10)
      times.push(performance.now() - start)
      await wait(20)
    }
    times.sort((a, b) => a - b)
    return `${times[15].toFixed(1)} ms (${times[0].toFixed(1)} to ${times[29].toFixed(1)})`
  },
  async speed(address, port, direction, megabytes) {
    const size = megabytes * 1e6
    const socket = await connect(address, port)
    socket.write(`${direction} ${size}\n`)
    if (direction === 'up') await read(socket, 5)
    const start = performance.now()
    let got = 0
    if (direction === 'up') {
      socket.write(Buffer.alloc(size, 'x'))
      await read(socket, 4)
      got = size
    } else for await (const part of socket) got += part.length
    if (got !== size) throw new Error(`only ${got} bytes`)
    return `${((size * 8) / 1000 / (performance.now() - start)).toFixed(0)} Mbit/s`
  },
  async browse(program, prefix, url) {
    const folder = mkdtempSync(`${prefix}-`)
    // A private window: otherwise Edge signs in with the PC's Microsoft account by itself and syncs into the folder.
    const hidden = /msedge/i.test(program) ? '--inprivate' : '--incognito'
    const options = ['--headless=new', hidden, `--user-data-dir=${folder}`, '--no-first-run', '--no-default-browser-check', '--remote-debugging-port=0']
    const browser = spawn(program, [...options, 'about:blank'], { stdio: 'ignore' })
    let id = 0
    const ask = (socket, method, params) =>
      new Promise((done) => {
        const own = ++id
        const listen = ({ data }) => {
          const message = JSON.parse(data)
          if (message.id !== own) return
          socket.removeEventListener('message', listen)
          done(message.result)
        }
        socket.addEventListener('message', listen)
        socket.send(JSON.stringify({ id: own, method, params }))
      })
    const open = async (address) => {
      const socket = new WebSocket(address)
      await once(socket, 'open')
      return socket
    }
    let whole
    try {
      const file = join(folder, 'DevToolsActivePort')
      for (let i = 0; i < 100 && !(existsSync(file) && readFileSync(file, 'utf8').includes('\n')); i++) await wait(100)
      const [port] = readFileSync(file, 'utf8').split('\n')
      const about = await (await fetch(`http://127.0.0.1:${port}/json/version`)).json()
      whole = await open(about.webSocketDebuggerUrl)
      if (/msedge/i.test(program) !== /Edg/.test(about['User-Agent'])) throw new Error(`another browser answered: ${about.Browser}`)
      const tabs = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()
      const page = await open(tabs.find((tab) => tab.type === 'page').webSocketDebuggerUrl)
      const { errorText } = await ask(page, 'Page.navigate', { url })
      if (errorText) return errorText
      const expression = "new Promise((done) => document.readyState === 'complete' ? done() : addEventListener('load', done)).then(() => `${location} ${document.body.innerText}`)"
      return (await ask(page, 'Runtime.evaluate', { expression, awaitPromise: true })).result.value.replaceAll('\n', ' ')
    } finally {
      // Started by an administrator, Edge goes on in a process that is not our child: only the browser itself can end that.
      if (whole) await Promise.race([ask(whole, 'Browser.close'), wait(3000)])
      else browser.kill()
      for (let i = 0; i < 50 && existsSync(folder); i++) {
        await wait(200)
        try { rmSync(folder, { recursive: true, force: true }) } catch {}
      }
      if (existsSync(folder)) throw new Error(`the browser did not end: ${folder}`)
    }
  },
  async page(port) {
    const text = '<!doctype html><title>Trial</title><p>The page of the trial</p>'
    http.createServer((_, answer) => answer.setHeader('content-type', 'text/html').end(text)).listen(Number(port), '0.0.0.0')
    return 'listening'
  },
}

try {
  console.log(await commands[command](...args))
  if (command !== 'listen' && command !== 'page') process.exit()
} catch (error) {
  console.log(`error: ${error.message}`)
  process.exit(1)
}
