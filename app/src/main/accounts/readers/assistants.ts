import { type Item, type Turn, type Work, hash, putSession, session, titleOf } from '../service'
import { Refused } from '../web'
import { Changed } from './form'
import { DAY } from './some'

// What ChatGPT and Claude have in common: lists of conversations, the last used first, and each conversation in one answer.

export interface Entry { id: string; title: string; at: number; made?: number | undefined; place: string; starred: boolean; url: string }
/** Kept from one reading to the next. */
export interface Kept {
  /** Every conversation that was read, with what tells whether it changed. */
  chats: Record<string, string>
  /** When all of them were last gone through. */
  looked: number
}
export interface Told { title?: string | undefined; turns: Turn[]; extra?: Item['extra'] }

const mark = (e: Entry) => hash(e.at, e.title, e.place, e.starred)

export async function conversations<E extends Entry>(w: Work<never>, service: string, c: Kept, o: {
  /** Pages of conversations, newest first. */
  lists: (() => AsyncIterable<E[]>)[]
  /** Null when it is no longer there. */
  read(e: Pick<E, 'id'> & Partial<E>): Promise<Told | null>
  keep(): Promise<void>
}): Promise<void> {
  const now = Date.now(), all = now - c.looked > DAY, met = new Map<string, E>(), news: E[] = []
  for (const list of o.lists) {
    for await (const page of list()) {
      if (w.stopped) return
      const fresh = page.filter(e => !met.has(e.id) && c.chats[e.id] !== mark(e))
      for (const e of page) if (!met.has(e.id)) met.set(e.id, e)
      news.push(...fresh)
      if (!all && !fresh.length) break
    }
  }
  if (all && !met.size) w.warn(`${service} showed no conversations. If there are some, it may have changed: a newer version of Crowler may help.`)

  // one that is missing from the list is only gone when the service says so itself
  const missing = all ? Object.keys(c.chats).filter(id => !met.has(id)).slice(0, 200) : []
  let n = 0, good = 0, bad = 0, why: Error | undefined
  try {
    for (const e of news.sort((a, b) => b.at - a.at)) {
      if (w.stopped) return
      w.progress(n, news.length + missing.length)
      if (e.at >= w.since && w.wanted(e.title, e.place)) {
        try {
          const told = await o.read(e)
          if (told) await put(w, service, e, told); else await gone(w, e.id, 0)
          good++
        } catch (x) {
          if (!(x instanceof Refused || x instanceof Changed)) throw x
          why ??= x
          if (++bad >= 5 && !good) throw x
          // tried again at the next look when the service had trouble, and else when the conversation changes
          if (x instanceof Refused && x.status >= 500) continue
        }
      }
      if (w.stopped) return
      c.chats[e.id] = mark(e)
      if (++n % 10 === 0) await o.keep()
    }
    for (const id of missing) {
      if (w.stopped) return
      w.progress(n++, news.length + missing.length)
      const there = await o.read({ id } as Pick<E, 'id'> & Partial<E>).catch(x => { if (x instanceof Refused || x instanceof Changed) return true; throw x })
      if (!there) { await gone(w, id, 0); delete c.chats[id] }
    }
    if (all) c.looked = now
  } finally {
    await o.keep()
  }
  if (why) w.warn(`${bad === 1 ? 'One conversation' : `${bad} conversations`} with ${service} could not be read. ${why.message}`)
}

async function put(w: Work<never>, service: string, e: Entry, told: Told): Promise<void> {
  const turns = together(told.turns)
  if (!turns.length) return await gone(w, e.id, 0)
  const i = { id: e.id, title: told.title || e.title || titleOf(turns[0]!.text) || service, url: e.url, place: e.place || service, starred: e.starred, created: e.made ?? turns[0]!.at, modified: e.at, ...(told.extra ? { extra: told.extra } : {}) }
  await putSession(w, i, service, turns)
  await gone(w, e.id, session(i, service, turns).length)
}
/** Takes out the parts of a conversation after so many: it became shorter, or is gone. */
async function gone(w: Work<never>, id: string, after: number): Promise<void> {
  const had = await w.known(Array.from({ length: 60 }, (_, n) => (n ? `${id}#${n + 1}` : id)).slice(after))
  if (had.size) await w.gone(...had.keys())
}
/** An answer often comes as several messages in a row. */
function together(all: Turn[]): Turn[] {
  const out: Turn[] = []
  for (const t of all.filter(t => t.text.trim() || t.pictures?.length)) {
    const last = out.at(-1)
    if (last?.who === t.who) { last.text = [last.text, t.text].map(s => s.trim()).filter(Boolean).join('\n\n'); last.pictures = [...last.pictures ?? [], ...t.pictures ?? []] } else out.push({ ...t })
  }
  return out.map(t => ({ ...t, text: t.text.trim() || 'A picture' }))
}
