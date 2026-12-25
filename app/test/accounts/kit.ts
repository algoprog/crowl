import type { Account } from '../../src/shared/types'
import type { Item, Reader } from '../../src/main/accounts/service'
import { type Fetch, Web, type Window } from '../../src/main/accounts/web'
import { work } from '../../src/main/accounts/work'

export interface Asked { url: URL; method: string; headers: Record<string, string>; body: string; json: Record<string, unknown> }
/** What a made-up service answers: a value sent as JSON, or a whole `Response`. */
export type Answer = (a: Asked) => unknown

/** A made-up service. It notes everything it is asked. */
export function service(answer: Answer): { fetch: Fetch; asked: Asked[] } {
  const asked: Asked[] = []
  return {
    asked,
    fetch: async (url, init) => {
      init.signal?.throwIfAborted()
      const body = init.body ?? ''
      const a: Asked = { url: new URL(url), method: init.method, headers: init.headers, body, json: body.startsWith('{') ? JSON.parse(body) : Object.fromEntries(new URLSearchParams(body)) }
      asked.push(a)
      const v = await answer(a)
      return v instanceof Response ? v : v === undefined ? new Response('', { status: 404 }) : Response.json(v)
    },
  }
}

/** The engine's side: keeps what a reader hands in, as the engine does. */
export class Shelf {
  items = new Map<string, Item & { version: string }>()
  pictures = new Map<string, Buffer>()
  cursor = ''
  warnings: string[] = []
  /** What the last reading put, named and took out. */
  put: string[] = []
  same: string[] = []
  gone: string[] = []
  done = ''

  async read(r: Reader, fetch: Fetch, o: { account?: Partial<Account>; key?: string; window?: Window; stop?: AbortSignal } = {}): Promise<this> {
    Object.assign(this, { put: [], same: [], gone: [], warnings: [], done: '' })
    const account: Account = { id: 'a1', service: r.id, name: 'Test', on: true, every_minutes: 30, days: 0, keep: [], skip: [], with: {}, ...o.account }
    const stop = o.stop ?? new AbortController().signal
    await work(r, account, o.key ?? '', this.cursor, new Web(fetch, 0, stop, o.window), {
      hand: async b => this.#take(JSON.parse(JSON.stringify(b))),
      known: async ids => Object.fromEntries(ids.flatMap(id => { const i = this.items.get(id); return i ? [[id, i.version]] : [] })),
    }, stop)
    return this
  }

  #take(b: { items: (Item & { version: string })[]; keep: { name: string; data: string }[]; same: string[]; gone: string[]; warnings: string[]; cursor?: string; done?: string }): void {
    for (const k of b.keep) this.pictures.set(k.name, Buffer.from(k.data, 'base64'))
    for (const i of b.items) {
      if (!i.id || !(i.kind || i.file) || !i.title || !i.version) throw new Error(`an item that is not whole: ${JSON.stringify(i).slice(0, 300)}`)
      for (const p of i.parts ?? []) if (p.picture && !b.keep.some(k => k.name === p.picture)) throw new Error(`${i.id} shows ${p.picture}, which did not come with it`)
      if (i.file && !b.keep.some(k => k.name === i.file)) throw new Error(`${i.id} is made of ${i.file}, which did not come with it`)
      this.items.set(i.id, i)
      this.put.push(i.id)
    }
    this.same.push(...b.same)
    for (const g of b.gone) { this.items.delete(g); this.gone.push(g) }
    this.warnings.push(...b.warnings)
    if (b.cursor !== undefined) this.cursor = b.cursor
    if (b.done) {
      this.done = b.done
      if (b.done === 'whole') for (const id of this.items.keys()) if (!this.put.includes(id) && !this.same.includes(id)) { this.items.delete(id); this.gone.push(id) }
    }
  }

  item(id: string): Item {
    const i = this.items.get(id)
    if (!i) throw new Error(`no ${id} among ${[...this.items.keys()].join(', ')}`)
    return i
  }
  text(id: string): string { const i = this.item(id); return [i.text, ...(i.parts ?? []).map(p => p.text)].filter(Boolean).join('\n') }
}

/** A picture large enough to count as one. */
export const picture = () => new Response(Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47]), Buffer.alloc(5000, 7)]))
