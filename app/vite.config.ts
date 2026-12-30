import { connect, type Socket } from 'node:net'
import { defineConfig, type Plugin } from 'vite'

/** Lets a browser look at the window: each page gets its own connection to the stand-in service (fake-service.rs). */
function standIn(): Plugin {
  const path = process.env.ALAN_PIPE ?? (process.platform === 'win32' ? '\\\\.\\pipe\\alan-dev' : '/tmp/alan-dev.sock')
  return {
    name: 'stand-in',
    apply: 'serve',
    configureServer(server) {
      const pipes = new Map<unknown, Socket>()
      server.ws.on('alan:open', (_, client) => {
        pipes.get(client.socket)?.destroy()
        const pipe = connect(path)
        pipes.set(client.socket, pipe)
        let rest = ''
        pipe.setEncoding('utf8').on('data', (text: string) => {
          const lines = (rest + text).split('\n')
          rest = lines.pop() ?? ''
          for (const line of lines) client.send('alan:message', JSON.parse(line))
        })
        pipe.on('error', () => {})
        pipe.on('close', () => {
          if (pipes.get(client.socket) === pipe) client.send('alan:closed', {})
        })
        client.socket.once('close', () => {
          pipes.delete(client.socket)
          pipe.destroy()
        })
      })
      server.ws.on('alan:request', (request, client) => {
        pipes.get(client.socket)?.write(JSON.stringify(request) + '\n')
      })
    },
  }
}

export default defineConfig({
  clearScreen: false,
  plugins: [standIn()],
  server: { port: 5174, strictPort: true, watch: { ignored: ['**/src-tauri/**'] } },
  // The web views that Tauri uses: WebView2, WebKitGTK 4.1, Safari 16.4
  // Without files inside the style sheet: the window's rules forbid fonts from there.
  build: { target: ['chrome120', 'safari16.4'], assetsInlineLimit: 0, modulePreload: { polyfill: false } },
})
