import type { Account } from '@shared/types'
import { type From, type Item, type Reader, type Work, hash } from './service'
import { Later, SignedOut, type Web } from './web'

/** Hands batches to the engine and asks it what is known. */
export interface Door {
  hand(batch: object): Promise<void>
  known(ids: string[]): Promise<Record<string, string>>
}

/** Handed over together: this many items, or this many characters. */
const ITEMS = 60, CHARS = 1_000_000
/** Pictures and documents larger than this are left out, and smaller pictures say nothing. */
const MOST = 25 << 20, LEAST = 3000

const pattern = (s: string) => new RegExp(`^${s.trim().replace(/^#/, '').replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\?/g, '.')}$`, 'iu')

/** Has a reader read one account, from where it stopped last time. */
export async function work(r: Reader, account: Account, key: string, cursor: string, web: Web, door: Door, stop: AbortSignal): Promise<void> {
  const state = cursor ? JSON.parse(cursor) as { v: number; how: string; at: unknown } : null
  // other choices of the user, or a newer reader, start from the beginning
  const how = hash(account.days, account.keep, account.skip, account.with)
  const fresh = !state || state.v !== r.version || state.how !== how
  const only = account.keep.map(pattern), not = account.skip.map(pattern)

  let items: object[] = [], keep: { name: string; data: string }[] = [], same: string[] = [], gone: string[] = [], warnings: string[] = [], progress: [number, number] | undefined, size = 0
  let line: Promise<void> = Promise.resolve()
  const flush = (more: object = {}): Promise<void> => {
    const b = { items, keep, same, gone, warnings, ...(progress ? { progress } : {}), ...more }
    items = []; keep = []; same = []; gone = []; warnings = []; progress = undefined; size = 0
    line = line.then(() => door.hand(b))
    return line
  }
  const full = async () => { if (items.length >= ITEMS || size >= CHARS || same.length >= 2000) await flush() }

  /** Hosts that want a longer pause, but do not belong to the service. */
  const shut = new Set<string>()
  /** Fetches something that goes with an item. Both go in one batch: `put` follows at once. */
  const fetched = async (name: string, from: From, fits: (b: Buffer) => boolean) => {
    const host = typeof from === 'string' ? URL.parse(from)?.host ?? '' : ''
    if (shut.has(host)) return null
    try {
      const b = Buffer.from(await (typeof from === 'string' ? web.bytes(from) : from()) ?? [])
      if (b.length > MOST || !fits(b)) return null
      keep.push({ name, data: b.toString('base64') })
      size += b.length
      return name
    } catch (e) {
      if (stop.aborted) throw e
      if (!(e instanceof SignedOut || e instanceof Later)) return null
      // a stranger that wants a sign-in or a pause has no say over the reading
      if (!host || web.signs(host) || r.window?.hosts.test(host)) throw e
      if (e instanceof Later) shut.add(host)
      return null
    }
  }
  const w: Work = {
    account, web, key, cursor: fresh ? null : state.at,
    since: account.days ? Date.now() - account.days * 86_400_000 : 0,
    known: async ids => new Map(fresh || !ids.length ? [] : Object.entries(await door.known(ids))),
    put: async (...all: Item[]) => {
      for (const i of all) {
        const { url, ...rest } = i
        items.push({ ...rest, url: url ?? '', title: i.title || 'Untitled', version: i.version ?? hash(i), created: round(i.created), modified: round(i.modified) })
        size += (i.text?.length ?? 0) + (i.parts ?? []).reduce((n, p) => n + (p.text?.length ?? 0), 0) + 200
        await full()
      }
    },
    same: async (...ids) => { same.push(...ids); await full() },
    gone: async (...ids) => { gone.push(...ids); await full() },
    picture: (name, from) => fetched(name, from, b => b.length >= LEAST && isPicture(b)),
    file: (name, from) => fetched(name, from, b => b.length > 0 && !isPage(b)),
    keep: async at => { await flush({ cursor: JSON.stringify({ v: r.version, how, at }) }) },
    progress: (done, all) => { progress = [Math.round(done), Math.round(all)] },
    warn: what => { warnings.push(what) },
    wanted: (...names) => {
      const n = names.filter(Boolean).map(x => x.replace(/^#/, ''))
      return (!only.length || only.some(p => n.some(x => p.test(x)))) && !not.some(p => n.some(x => p.test(x)))
    },
    get stopped() { return stop.aborted },
  }
  // the engine wants to hear something now and then, also while a service lets Crowler wait
  const beat = setInterval(() => { if (!items.length && !keep.length) void flush().catch(() => {}) }, 45_000)
  try {
    const done = await r.read(w as Work<never>)
    await flush({ done: stop.aborted ? 'part' : done })
  } catch (e) {
    // stopped, or asked to come back later: what there is stays, and the next reading goes on
    if (stop.aborted) { await flush({ done: 'part' }).catch(() => {}); return }
    if (e instanceof Later) { warnings.push(e.message); await flush({ done: 'part' }); return }
    await flush().catch(() => {})
    throw e
  } finally {
    clearInterval(beat)
  }
}
const round = (t: number | undefined) => (t === undefined ? null : Math.round(t))

/** A page to sign in on, in the place of the document. */
const isPage = (b: Buffer) => /^\s*<(!doctype html|html)/i.test(b.subarray(0, 200).toString('latin1'))
function isPicture(b: Buffer): boolean {
  const h = b.subarray(0, 12).toString('latin1')
  return h.startsWith('\xff\xd8') || h.startsWith('\x89PNG') || h.startsWith('GIF8') || (h.startsWith('RIFF') && h.endsWith('WEBP')) || /^.{4}ftyp(heic|avif|mif1)/s.test(h)
}
