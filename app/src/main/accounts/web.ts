import { saysInside } from '../inside'

/** Asks once. An answer that points elsewhere (302 and the like) is handed back as it is. */
export type Fetch = (url: string, init: Ask) => Promise<Response>
export interface Ask { method: string; headers: Record<string, string>; body?: string; signal?: AbortSignal }

export interface Req {
  method?: string
  headers?: Record<string, string>
  /** Sent as JSON. */
  body?: unknown
  /** Sent as a form. */
  form?: Record<string, string>
  /** Answers that are no fault here, such as 404 for what may be gone: `json` then gives null. */
  allow?: number[]
}

/** The sign-in has ended, or a key is no longer valid: nothing more is read until the user signs in again. */
export class SignedOut extends Error {
  constructor() { super('The sign-in has ended. Sign in again in Settings, under Accounts.') }
}
/** The service wants to be left alone for longer than one reading lasts. What was read so far is kept. */
export class Later extends Error {}
/** The service refused one request. */
export class Refused extends Error {
  readonly status: number
  constructor(status: number, host: string) { super(`${host} refused a request (error ${status}).`); this.status = status }
}

/** Larger than anything Crowler reads. */
export class TooLarge extends Error {
  constructor() { super('This is too large.') }
}

/** What only a window of the service can do. Not there for services read with a key. */
export interface Window {
  /** Runs code in the service's own page, and gives back what it returns. */
  run<T>(page: string, code: string): Promise<T>
  cookie(url: string, name: string): Promise<string | null>
}

/** Longest wait that a service may ask for before a reading ends. */
const PATIENCE = 180_000
const wait = (ms: number, stop?: AbortSignal) => new Promise<void>((go, no) => {
  const t = setTimeout(() => { stop?.removeEventListener('abort', off); go() }, ms)
  const off = () => { clearTimeout(t); no(new DOMException('Stopped.', 'AbortError')) }
  if (stop?.aborted) off(); else stop?.addEventListener('abort', off, { once: true })
})

/** Asks a service, one request at a time and each a moment after the last, and waits when it says so. */
export class Web {
  readonly #signs: [RegExp, Record<string, string>][] = []
  readonly #fetch: Fetch
  readonly #pause: number
  readonly #stop: AbortSignal | undefined
  readonly #window: Window | undefined
  #line: Promise<unknown> = Promise.resolve()
  #next = 0

  constructor(fetch: Fetch, pause: number, stop?: AbortSignal, window?: Window) {
    this.#fetch = fetch
    this.#pause = pause
    this.#stop = stop
    this.#window = window
  }
  get window(): Window {
    if (!this.#window) throw new Error('This service is not read through a window.')
    return this.#window
  }

  /** From now on these headers go with every request to these hosts, and to no others: a key is nobody else's business. */
  sign(hosts: RegExp, headers: Record<string, string>): void { this.#signs.push([hosts, headers]) }
  /** Whether this host is one the key is for. */
  signs(host: string): boolean { return this.#signs.some(([h]) => h.test(host)) }
  #signed(host: string): Record<string, string> { return Object.assign({}, ...this.#signs.filter(([h]) => h.test(host)).map(([, h]) => h)) as Record<string, string> }

  async ask(url: string, r: Req = {}): Promise<Response> {
    let body = r.form ? new URLSearchParams(r.form).toString() : r.body === undefined ? undefined : JSON.stringify(r.body)
    let method = r.method ?? (body === undefined ? 'GET' : 'POST'), at = new URL(url), own = r.headers ?? {}
    for (let tries = 0, led = 0; ; tries++) {
      const host = at.host
      const headers = { accept: 'application/json', ...this.#signed(host), ...(body === undefined ? {} : { 'content-type': r.form ? 'application/x-www-form-urlencoded; charset=UTF-8' : 'application/json' }), ...own }
      let a: Response
      try {
        a = await this.#turn(() => this.#fetch(at.href, { method, headers, ...(body === undefined ? {} : { body }), ...(this.#stop ? { signal: this.#stop } : {}) }))
      } catch (e) {
        if (this.#stop?.aborted || e instanceof TooLarge) throw e
        if (tries < 2) { await wait(1500 * 3 ** tries, this.#stop); continue }
        throw new Error(`${host} could not be reached.`)
      }
      if (a.ok || r.allow?.includes(a.status)) return a
      const to = a.status > 300 && a.status < 309 ? URL.parse(a.headers.get('location') ?? '', at) : null
      if (to) {
        // never from a secure line to one that is not, and to another host only with what belongs to that host
        if (++led > 8 || (to.protocol !== 'https:' && to.protocol !== at.protocol)) throw new Refused(a.status, host)
        if (to.origin !== at.origin) own = r.headers?.accept ? { accept: r.headers.accept } : {}
        if (a.status < 307 && method !== 'HEAD') { method = 'GET'; body = undefined }
        at = to
        tries = -1
        continue
      }
      if (a.status === 401) throw new SignedOut()
      const said = Number(a.headers.get('retry-after')), full = a.status === 429 || (a.status === 403 && (said > 0 || a.headers.get('x-ratelimit-remaining') === '0'))
      if (full || a.status >= 500) {
        const back = Number(a.headers.get('x-ratelimit-reset')) * 1000 - Date.now()
        const ms = said > 0 ? said * 1000 : full && back > 0 ? back + 1000 : (full ? 8000 : 1500) * 2 ** tries
        if (ms > PATIENCE || tries >= (full ? 5 : 2)) { if (full) throw new Later(`${host} asks for a longer pause. Crowler goes on later.`); throw new Refused(a.status, host) }
        await wait(ms, this.#stop)
        continue
      }
      throw new Refused(a.status, host)
    }
  }

  async json<T>(url: string, r?: Req): Promise<T> {
    const a = await this.ask(url, r)
    if (!a.ok) return null as T
    try { return await a.json() as T } catch { throw new Error(`${new URL(url).host} answered in a form Crowler does not know.`) }
  }
  async text(url: string, r?: Req): Promise<string> { return (await this.ask(url, { ...r, headers: { accept: '*/*', ...r?.headers } })).text() }
  async bytes(url: string, r?: Req): Promise<Buffer> { return Buffer.from(await (await this.ask(url, { ...r, headers: { accept: '*/*', ...r?.headers } })).arrayBuffer()) }

  /** One after the other, with the pause between. */
  #turn<T>(f: () => Promise<T>): Promise<T> {
    const mine = this.#line.then(async () => {
      const ms = this.#next - Date.now()
      if (ms > 0) await wait(ms, this.#stop)
      // not like clockwork: a little more or less each time
      this.#next = Date.now() + this.#pause * (0.7 + Math.random() * 0.6)
      return f()
    })
    this.#line = mine.catch(() => {})
    return mine
  }
}

/**
 * Where a server may be, from what was typed, the likeliest first: "example.org/cloud/apps" is a page of the one at
 * example.org, or of one in a folder there. Only a server at home may do without the secure line.
 */
export function serversOf(typed: string): string[] {
  const u = URL.parse(/^https?:\/\//i.test(typed) ? typed : `https://${typed}`)
  if (!u?.hostname) throw new Error('This is not the address of a server.')
  if (u.protocol === 'http:' && !saysInside(u)) u.protocol = 'https:'
  const folders = u.pathname.split('/').filter(Boolean).slice(0, 3)
  return [u.origin, ...folders.map((_, n) => `${u.origin}/${folders.slice(0, n + 1).join('/')}`)]
}
