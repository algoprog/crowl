import type { Work } from '../service'
import { type Req, SignedOut, Web, type Window } from '../web'

/** How much of the pause between two requests is kept. Tests of a made-up service need none. */
export const pace = { part: 1 }

/** Runs in the page. Only what is needed comes back. */
const CODE = `async (url, init) => {
  const a = await fetch(url, { ...init, credentials: 'include', signal: AbortSignal.timeout(90000) }), headers = {}
  for (const n of ['content-type', 'retry-after', 'x-ratelimit-remaining', 'x-ratelimit-reset', 'cf-mitigated']) { const v = a.headers.get(n); if (v) headers[n] = v }
  return { status: a.status, headers, body: await a.text() }
}`

/**
 * Requests made by a page of the service itself. Some have a guard before them that lets in nobody else. The page is a
 * small one, such as robots.txt, so that the app does not start out of sight. The guard is never tricked: when it
 * wants to see a person, the reading ends and the user hears why.
 */
export class Inside {
  readonly #name: string
  readonly #web: Web
  #guarded = false

  constructor(name: string, page: string, window: Window, pause = 0, stop?: AbortSignal) {
    this.#name = name
    this.#web = new Web(async (url, { method, headers, body }) => {
      const a = await window.run<{ status: number; headers: Record<string, string>; body: string }>(page, `(${CODE})(${JSON.stringify(url)}, ${JSON.stringify({ method, headers, ...(body === undefined ? {} : { body }) })})`)
        // this page never sends one on to sign in: it did not open
        .catch(e => { throw e instanceof SignedOut ? new Error('The page did not open.') : e })
      this.#guarded = Boolean(a.headers['cf-mitigated']) || (a.status === 403 && /html/.test(a.headers['content-type'] ?? ''))
      return new Response(a.status === 204 ? null : a.body, { status: this.#guarded ? 403 : a.status, headers: a.headers })
    }, pause * pace.part, stop, window)
  }

  sign(hosts: RegExp, headers: Record<string, string>): void { this.#web.sign(hosts, headers) }

  async json<T>(url: string, r?: Req): Promise<T> {
    try { return await this.#web.json<T>(url, r) } catch (e) {
      if (this.#guarded) throw new Error(`${this.#name} first wants to see that a person is there. Sign in again in Settings, under Accounts: that shows its page.`)
      throw e
    }
  }
}

/** Reads with requests made in a page of the service. They end when the reading is to end. */
export async function inside<T>(w: Work<never>, name: string, page: string, pause: number, read: (i: Inside) => Promise<T>): Promise<T> {
  const stop = new AbortController(), watch = setInterval(() => { if (w.stopped) stop.abort() }, 300)
  try { return await read(new Inside(name, page, w.web.window, pause, stop.signal)) } finally { clearInterval(watch) }
}
