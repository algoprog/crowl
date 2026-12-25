import { pace } from '../../../src/main/accounts/readers/inside'
import type { Fetch, Window } from '../../../src/main/accounts/web'

pace.part = 0

/** A small page of a service, where the reader's requests are made. As in a browser, it reaches no other host. */
export function page(home: string, fetch: Fetch) {
  const o = { opens: true, opened: [] as string[] }
  const run = async (at: string, code: string) => {
    o.opened.push(at)
    if (!o.opens) throw new Error('offline')
    return new Function('fetch', `return ${code}`)(async (url: string, init: { method: string; headers: Record<string, string>; body?: string }) => {
      if (new URL(url).origin !== home) throw new TypeError('Failed to fetch')
      return fetch(url, { method: init.method, headers: init.headers, ...(init.body === undefined ? {} : { body: init.body }) })
    })
  }
  const window: Window = { run: run as Window['run'], cookie: async () => null }
  return Object.assign(o, { window })
}
/** The guard before a service, which wants to see a person first. */
export const guard = () => new Response('<!doctype html><title>Just a moment…</title>', { status: 403, headers: { 'content-type': 'text/html', 'cf-mitigated': 'challenge' } })
