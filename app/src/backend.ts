import { Channel, invoke } from '@tauri-apps/api/core'
import type { AdminChange, Failure, Hello, Request, State } from './model.ts'

export type Message = { kind: 'state'; state: State } | { kind: 'link' | 'file'; text: string } | { kind: 'bad_file' | 'gone' | 'closing' | 'press' }

/** The menu next to the clock. */
export interface Tray {
  tip: string
  open: string
  power: string | null
  quit: string
  on: boolean
  /** Of the icon: its top and its bottom, each as red, green and blue. */
  colors: number[][]
}

interface Backend {
  connect(listen: (message: Message) => void): Promise<Hello>
  request<T>(request: Request): Promise<T>
  /** One of the changes that need admin rights: Windows asks for them. */
  adminChange(change: AdminChange): Promise<void>
  openName(name: string, https: boolean): Promise<void>
  /** Puts a link into a file in the folder for downloads, and answers with the file's name. */
  saveLink(name: string, link: string): Promise<string>
  /** The system's accent color, as `#rrggbb`. */
  accent(): Promise<string | null>
  /** `close` asks for the message `closing`, and `hide` does it. */
  titleBar(act: 'drag' | 'minimize' | 'close' | 'hide' | 'quit'): Promise<void>
  tray(texts: Tray): Promise<void>
  /** Answers once a newer version is ready, or at once with nothing if this Alan has no updates. `now`: he is too old. */
  updateReady(now: boolean): Promise<string | null>
  /** Windows asks, and then Alan ends and the installer starts him again. */
  updateInstall(): Promise<void>
}

const tauri: Backend = {
  connect: (listen) => invoke('connect', { messages: new Channel(listen) }),
  request: (request) => invoke('request', { request }),
  adminChange: (change) => invoke('admin_change', { change }),
  openName: (name, https) => invoke('open_name', { name, https }),
  saveLink: (name, link) => invoke('save_link', { name, link }),
  accent: () => invoke('accent'),
  titleBar: (act) => invoke('title_bar', { act }),
  tray: (texts) => invoke('tray', { texts }),
  updateReady: (now) => invoke('update_ready', { now }),
  updateInstall: () => invoke('update_install'),
}

/** In a browser, for work on the window: the development server passes everything on to the stand-in service. */
function browser(hot: NonNullable<ImportMeta['hot']>): Backend {
  const waiting = new Map<number, { resolve: (value: any) => void; reject: (failure: Failure) => void }>()
  let listener: (message: Message) => void = () => {}
  let next = 1
  const send = <T>(request: object) => {
    const answer = Promise.withResolvers<T>()
    waiting.set(next, answer)
    hot.send('alan:request', { ...request, id: next++ })
    return answer.promise
  }
  hot.on('alan:message', (message) => {
    if (message.event === 'state') return listener({ kind: 'state', state: message })
    const answer = waiting.get(message.id)
    waiting.delete(message.id)
    if (message.ok) answer?.resolve(message)
    else answer?.reject({ code: message.error, message: message.message } satisfies Failure)
  })
  hot.on('alan:closed', () => {
    for (const answer of waiting.values()) answer.reject({ code: 'service_missing', message: 'cargo run --example fake-service' })
    waiting.clear()
    listener({ kind: 'gone' })
  })
  return {
    async connect(listen) {
      listener = () => {}
      const query = new URLSearchParams(location.search)
      hot.send('alan:open', {})
      await send({ do: 'scenario', name: query.get('scenario') ?? 'friends', on: query.has('on') })
      const hello = await send<Hello>({ do: 'hello', protocol: 2 })
      listener = listen
      // `?link=` and `?file=` are what Alan was opened with
      const [link, file] = [query.get('link'), query.get('file')]
      if (link) listen({ kind: 'link', text: link })
      if (file) listen({ kind: 'file', text: file })
      if (query.has('badfile')) listen({ kind: 'bad_file' })
      return hello
    },
    request: send,
    adminChange: send,
    openName: async (name, https) => console.info(`open ${https ? 'https' : 'http'}://${name}/`),
    async saveLink(name, link) {
      console.info(`save ${JSON.stringify({ name, link })}`)
      return `${name}.alan`
    },
    accent: async () => new URLSearchParams(location.search).get('accent'),
    titleBar: async (act) => {
      console.info(`window ${act}`)
      if (act === 'close') listener({ kind: 'closing' })
    },
    tray: async (texts) => console.info(`tray ${JSON.stringify(texts)}`),
    // `?update=0.4.0` has one ready, and `&answer=` with a code is what comes of it
    async updateReady(now) {
      console.info(`update ready? ${now ? 'now' : 'some time'}`)
      return new URLSearchParams(location.search).get('update')
    },
    async updateInstall() {
      console.info('update install')
      const code = new URLSearchParams(location.search).get('answer')
      await new Promise((done) => setTimeout(done, 300))
      if (code) throw { code, message: '' } satisfies Failure
    },
  }
}

export const backend = import.meta.hot && !('__TAURI_INTERNALS__' in window) ? browser(import.meta.hot) : tauri
