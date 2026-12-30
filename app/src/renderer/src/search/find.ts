import { useCallback, useEffect, useRef, useState } from 'react'
import type { Answer, Bit, Cited, Filter, Group, Hit, Request, Sifted, Told, Whole } from '@shared/types'
import { away, config, get, post, useTold, wrong } from '../lib/app'
import { total } from '../lib/say'

export interface Time { id: string; name: string; after: number | null; before: number | null }
const DAY = 86_400_000
/** The times that can be picked. Counted from now, each time the list is opened. */
export function times(now = new Date()): Time[] {
  const today = new Date(now).setHours(0, 0, 0, 0), y = now.getFullYear()
  return [
    { id: '', name: 'Any time', after: null, before: null },
    { id: 'today', name: 'Today', after: today, before: null },
    { id: 'yesterday', name: 'Yesterday', after: today - DAY, before: today },
    { id: 'week', name: 'Last 7 days', after: today - 6 * DAY, before: null },
    { id: 'month', name: 'Last 30 days', after: today - 29 * DAY, before: null },
    { id: 'year', name: String(y), after: new Date(y, 0, 1).getTime(), before: null },
    { id: 'year1', name: String(y - 1), after: new Date(y - 1, 0, 1).getTime(), before: new Date(y, 0, 1).getTime() },
  ]
}

/** What others are compared with: something kept here, or a file that was dropped or pasted, by its path if it has one. */
export type Given = { id: number } | { path: string } | { file: File }

export interface Look { text: string; tab: Group | null; time: Time | null; source: string | null; /** Collections by id, and folders by path. None: everything. */ within: string[]; picture: string | null; /** Instead of words: what is like this. */ like: Given | null; only: number[]; looks: boolean; limit: number }

export interface Found {
  answer: Answer | null
  /** Of all tabs, also while one is picked. */
  groups: [Group, number][]
  took: number
  /** Only words were compared so far: search by meaning is still starting. */
  half: boolean
  error: string
  /** This is still the answer to the question before. */
  late: boolean
}

/** A file without a path, as the engine takes it. */
async function handed(f: File) {
  if (f.size > 100 << 20) throw new Error('It is too large to be handed over like this. Save it in a folder, and drop it from there.')
  const data = await new Promise<string>((go, no) => { const r = new FileReader(); r.onload = () => go(String(r.result).split(',')[1] ?? ''); r.onerror = () => no(new Error('It cannot be read.')); r.readAsDataURL(f) })
  return { file: { name: f.name, data } }
}
/** Things like the one given, as an answer to a search. */
async function alike(given: Given, filter: Filter, limit: number, signal: AbortSignal): Promise<Answer> {
  const results = await post<Hit[]>('/v1/similar', { ...('file' in given ? await handed(given.file) : given), filter, limit: Math.min(limit, 100) }, signal)
  const n = new Map<Group, number>()
  for (const h of results) n.set(h.group, (n.get(h.group) ?? 0) + 1)
  return { results, groups: [...n], sources: [], understood: { filter: {}, remarks: [], guessed: [], asks: false }, took: [0, 0, 0] }
}

/** Searches while the user types. What was found stays until there is something new. */
export function useFind(l: Look, on: boolean): Found {
  const [found, setFound] = useState<Omit<Found, 'late'> & { of: string }>({ answer: null, groups: [], took: 0, half: false, error: '', of: '' })
  const [round, setRound] = useState(0)
  const last = useRef(0), pause = useRef(0), before = useRef(''), due = useRef<ReturnType<typeof setTimeout>>(undefined)
  const given = l.like && ('file' in l.like ? [l.like.file.name, l.like.file.size, l.like.file.lastModified] : l.like)
  const key = JSON.stringify([l.text, l.tab, l.time?.id, l.source, l.within, l.picture, given, l.only, l.looks, l.limit])
  // a file that was given is not read again and again while something else is taken in
  const turn = l.like && !('id' in l.like) ? 0 : round
  useEffect(() => {
    if (!on) return
    const again = before.current === key
    before.current = key
    const stop = new AbortController()
    let timer: ReturnType<typeof setTimeout>
    const rest: Filter = { ...(l.source ? { sources: [l.source] } : {}), ...(l.within.length ? { collections: l.within } : {}), ...(l.time?.id ? { after: l.time.after, before: l.time.before } : {}), ...(l.looks ? { looks: true } : {}) }
    const r: Request = { text: l.text, typing: !/\s$/.test(l.text), limit: l.limit, only: l.only, filter: rest, ...(l.picture ? { picture: l.picture } : {}), ...(again ? { again } : {}) }
    const go = async (tries: number) => {
      const t = performance.now()
      try {
        if (l.like) {
          const answer = await alike(l.like, l.tab ? { ...rest, groups: [l.tab] } : rest, l.limit, stop.signal)
          setFound(f => ({ answer, groups: l.tab ? f.groups : answer.groups, took: performance.now() - t, half: false, error: '', of: key }))
          last.current = Date.now()
          return
        }
        const [answer, all] = await Promise.all([
          post<Answer>('/v1/search', l.tab ? { ...r, filter: { ...rest, groups: [l.tab] } } : r, stop.signal),
          // the other tabs keep their counts while one is picked
          l.tab ? post<Answer>('/v1/search', { ...r, limit: 1 }, stop.signal) : null,
        ])
        const half = answer.took[1] < 0
        setFound({ answer, groups: (all ?? answer).groups, took: answer.took.reduce((a, b) => a + Math.max(0, b), 0) || performance.now() - t, half, error: '', of: key })
        last.current = Date.now()
        pause.current = answer.results.length < 5 ? 400 : 2500
        if (half && tries < 60) timer = setTimeout(() => void go(tries + 1), 350)
      } catch (e) {
        // (what was shown before is no answer to what cannot be compared)
        if (!stop.signal.aborted) setFound(f => ({ ...f, ...(l.like ? { answer: null } : {}), error: wrong(e), of: key }))
      }
    }
    void go(0)
    return () => { stop.abort(); clearTimeout(timer) }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, on, turn])
  // what was just indexed joins: a short list soon, a long one now and then, so that it is not restless. While the
  // window is put away it waits.
  const stale = useRef(false)
  useTold(useCallback((t: Told) => {
    if (t.what !== 'index' && t.what !== 'shown') return
    if (t.what === 'index') stale.current = true
    clearTimeout(due.current)
    due.current = setTimeout(() => {
      if (!stale.current || away.now) return
      stale.current = false
      setRound(n => n + 1)
    }, Math.max(0, last.current + pause.current - Date.now()))
  }, []))
  useEffect(() => () => clearTimeout(due.current), [])
  return { ...found, late: found.of !== key }
}

export const count = (f: Found, tab: Group | null) => (tab ? f.groups.find(g => g[0] === tab)?.[1] ?? 0 : total(f.groups))

/** The tabs that have something, in the user's order or Crowler's. */
export function tabsOf(f: Found): Group[] {
  const own = (config.now?.look.tabs ?? []) as Group[]
  const order: Group[] = own.length ? own : ['files', 'messages', 'mail', 'web', 'pictures', 'notes', 'sessions', 'people', 'apps']
  const n = new Map(f.groups)
  return order.filter(g => n.get(g))
}

/** Whether words ask something: one alone names a thing. (Some languages have no space between them.) */
const asks = (text: string) => (text.match(/[\p{L}\p{N}]+/gu) ?? []).length > 1 || [...text].length > 5 && /[\u0e00-\u0eff\u3040-\u9fff]/u.test(text)
export interface Answering { bits: Map<number, Bit[]>; error: string }
const NO_BITS: Answering = { bits: new Map(), error: '' }
/** So many of the first results are looked through, once nobody typed for so long. */
const LOOKED = 10, REST = 600
/**
 * Of the first results the sentences that answer what was typed: Naget's context filter picks them, when the user wants
 * that. Nothing goes there while they still type.
 */
export function useAnswering(text: string, hits: Hit[], on: boolean): Answering {
  const c = config.use(), [found, setFound] = useState<Answering & { of: string }>({ ...NO_BITS, of: '' })
  const wanted = on && !!c?.naget.filter.results && !!c.web.key && asks(text)
  const items = hits.filter(h => h.text.join('') && h.item.kind !== 'app' && h.item.kind !== 'folder' && c?.naget.filter.of[h.group] !== false).slice(0, LOOKED).map(h => h.item.id)
  const key = wanted && items.length ? JSON.stringify([text.trim(), items]) : ''
  useEffect(() => {
    if (!key) return
    const stop = new AbortController(), [q, ids] = JSON.parse(key) as [string, number[]]
    const t = setTimeout(() => post<Sifted[]>('/v1/sift', { text: q, items: ids }, stop.signal).then(
      all => setFound({ bits: new Map(all.map(x => [x.item, x.bits])), error: '', of: key }),
      e => { if (!stop.signal.aborted) setFound({ ...NO_BITS, error: wrong(e), of: key }) },
    ), REST)
    return () => { clearTimeout(t); stop.abort() }
  }, [key])
  return key && found.of === key ? found : NO_BITS
}

const wholes = new Map<number, Promise<Whole>>()
/** An item with its text, from the passage found on; a film with all its moments. Kept for a while, so that going up and down is instant. */
export function whole(id: number, near: number, film = false): Promise<Whole> {
  const from = film ? 0 : Math.floor(Math.max(0, near - 6) / 20)
  const key = id * 1000 + from
  let w = wholes.get(key)
  if (!w) {
    w = get<Whole>(`/v1/item/${id}?from=${from * 20}&most=${film ? 300 : 60}`)
    wholes.set(key, w)
    w.catch(() => wholes.delete(key))
    if (wholes.size > 60) wholes.delete(wholes.keys().next().value!)
  }
  return w
}
export const forgetWholes = () => wholes.clear()

export function useWhole(h: Hit | Cited | null, ord: number): Whole | null {
  const id = h?.item.id, film = h?.item.kind === 'video'
  const [w, setW] = useState<Whole | null>(null)
  useEffect(() => {
    if (id === undefined) { setW(null); return }
    let on = true
    whole(id, ord, film).then(x => { if (on) setW(x) }, () => { if (on) setW(null) })
    return () => { on = false }
  }, [id, ord, film])
  return w && w.item.id === id ? w : null
}
