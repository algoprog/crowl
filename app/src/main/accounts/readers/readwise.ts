import { type Work, plain, reader, time, titleOf } from '../service'
import type { Web } from '../web'
import { type Draft, HOUR, WEEK, hand, part, some, unique, words } from './some'

interface Tag { name: string }
interface Highlight { id: number; is_deleted?: boolean; is_discard?: boolean; is_favorite?: boolean; text: string; note: string | null; location: number | null; location_type: string | null; highlighted_at: string | null; created_at: string | null; updated_at: string | null; tags?: Tag[] }
interface Book { user_book_id: number; is_deleted?: boolean; title: string | null; readable_title: string | null; author: string | null; source: string; category: string; document_note: string | null; summary: string | null; readwise_url: string; source_url: string | null; book_tags: Tag[] | null; highlights: Highlight[] }
interface Saved {
  id: string; url: string; source_url: string | null; title: string | null; author: string | null; category: string; location: string | null; tags: Record<string, { name?: string }> | null; site_name: string | null; created_at: string; saved_at: string | null; updated_at: string
  notes: string | null; summary: string | null; parent_id: string | null; html_content?: string | null
}

/** When both parts were last read, and when all was last gone through. */
interface Cursor { books: number; saved: number; whole: number }
type W = Work<Cursor>

const API = 'https://readwise.io/api'
/** Where the user keeps what they saved. Articles of feeds, which nobody saved, are in a place of their own. */
const PLACES: Record<string, string> = { new: 'Inbox', later: 'Later', shortlist: 'Shortlist', archive: 'Archive' }

const signIn = (web: Web, key: string) => web.sign(/^readwise\.io$/, { authorization: `Token ${key}` })

async function* pages<T>(w: W, path: string, q: Record<string, string>): AsyncGenerator<T[]> {
  for (let pageCursor = ''; ;) {
    const a = await w.web.json<{ results: T[]; nextPageCursor: string | number | null }>(`${API}${path}?${new URLSearchParams({ ...q, ...(pageCursor ? { pageCursor } : {}) })}`)
    yield a.results
    if (!a.nextPageCursor || w.stopped) return
    pageCursor = `${a.nextPageCursor}`
  }
}

export const readwise = reader<Cursor>({
  // saved documents may be asked for 20 times a minute, highlights 240 times
  id: 'readwise', name: 'Readwise and Reader', about: 'Highlights with their books, and the articles and documents saved in Reader', home: 'https://readwise.io', colour: '#f0b429', version: 1, pause: 3300,
  key: { steps: ['Open the page below and sign in.', 'Press “Get Access Token”, copy it, and paste it here. The same token opens Readwise and Reader.'], link: 'https://readwise.io/access_token', label: 'Access token' },
  async who(web, key) {
    signIn(web, key)
    // Readwise does not say whose key it is, only that it is valid
    await web.ask(`${API}/v2/auth/`)
    return { name: 'Readwise', me: '' }
  },

  async read(w) {
    signIn(w.web, w.key)
    const now = Date.now(), c: Cursor = w.cursor ?? { books: 0, saved: 0, whole: 0 }, whole = now - c.whole > WEEK
    let complete = await part(w, 'Highlights', () => books(w, whole ? 0 : c.books))
    if (complete && !w.stopped) await w.keep(Object.assign(c, { books: now }))
    complete = await part(w, 'Reader', () => saved(w, c.saved, whole)) && complete
    if (w.stopped) return 'part'
    if (complete) await w.keep({ books: now, saved: now, whole: whole ? now : c.whole })
    return whole && complete ? 'whole' : 'part'
  },
})

async function books(w: W, last: number): Promise<void> {
  if (!last) return putBooks(w, {})
  // a change only comes with the highlights that changed: those books are asked for again in full
  const changed = new Set<number>()
  for await (const l of pages<Book>(w, '/v2/export/', { updatedAfter: new Date(last - HOUR).toISOString(), includeDeleted: 'true' })) for (const b of l) changed.add(b.user_book_id)
  for (const ids of some([...changed], 50)) await putBooks(w, { ids: ids.join(',') }, ids)
}
async function putBooks(w: W, q: Record<string, string>, asked: number[] = []): Promise<void> {
  const all = new Map<number, Book>()
  // the highlights of one book may come on two pages
  for await (const l of pages<Book>(w, '/v2/export/', q)) for (const b of l) all.set(b.user_book_id, { ...b, highlights: [...all.get(b.user_book_id)?.highlights ?? [], ...b.highlights] })
  if (w.stopped) return
  const there = [...all.values()].map(b => ({ ...b, highlights: b.highlights.filter(h => !h.is_deleted && !h.is_discard && h.text.trim()) })).filter(b => !b.is_deleted && b.highlights.length && w.wanted(b.category, b.source, b.readable_title ?? '', ...(b.book_tags ?? []).map(t => t.name)))
  await hand(w, ...there.filter(b => b.highlights.some(h => when(h) >= w.since)).map(book))
  const still = new Set(there.map(b => b.user_book_id))
  await w.gone(...asked.filter(id => !still.has(id)).map(id => `book:${id}`))
}

const when = (h: Highlight) => time(h.highlighted_at) ?? time(h.created_at) ?? 0
function book(b: Book): Draft {
  const title = b.readable_title || b.title || 'Untitled', all = [...b.highlights].sort((x, y) => (x.location ?? 0) - (y.location ?? 0) || when(x) - when(y)), made = all.map(when).filter(Boolean)
  return {
    id: `book:${b.user_book_id}`, kind: 'document', title, url: b.readwise_url, place: `Highlights / ${b.category[0]?.toUpperCase()}${b.category.slice(1)}`, author: b.author ?? '', people: unique([b.author]), created: made.length ? Math.min(...made) : undefined, modified: made.length ? Math.max(...made) : undefined,
    starred: all.some(h => h.is_favorite),
    parts: [
      ...unique([b.document_note, b.summary]).map(text => ({ text })),
      ...all.map(h => ({ text: [plain(h.text), h.note ? `Note: ${h.note.trim()}` : '', h.tags?.length ? `Tags: ${h.tags.map(t => t.name).join(', ')}` : ''].filter(Boolean).join('\n'), ...(h.location_type === 'page' && h.location ? { place: `Page ${h.location}` } : {}) })),
    ],
    extra: { highlights: all.length, source: b.source, ...(b.book_tags?.length ? { labels: b.book_tags.map(t => t.name) } : {}), ...(/^https?:/.test(b.source_url ?? '') ? { link: b.source_url } : {}) },
  }
}

async function saved(w: W, last: number, whole: boolean): Promise<void> {
  const mine = (d: Saved) => !d.parent_id && !['highlight', 'note'].includes(d.category) && Date.parse(d.saved_at ?? d.created_at) >= w.since && w.wanted(PLACES[d.location ?? ''] ?? '', d.category, d.site_name ?? '', ...tags(d))
  let done = 0
  for (const location of Object.keys(PLACES)) {
    for await (const l of pages<Saved>(w, '/v3/list/', { location, withHtmlContent: 'true', limit: '50', ...(last ? { updatedAfter: new Date(last - HOUR).toISOString() } : {}) })) {
      await hand(w, ...l.filter(mine).map(document))
      w.progress(done += l.length, done + 1)
    }
    // which there are still, without their texts
    if (whole && last) for await (const l of pages<Saved>(w, '/v3/list/', { location })) await w.same(...l.filter(mine).map(d => `doc:${d.id}`))
  }
}

const tags = (d: Saved) => Object.entries(d.tags ?? {}).map(([key, t]) => t?.name ?? key)
function document(d: Saved): Draft {
  const text = plain(d.html_content ?? ''), all = tags(d)
  return {
    id: `doc:${d.id}`, kind: 'bookmark', title: d.title?.trim() || titleOf(words(d.summary) || text) || d.source_url || 'Untitled', url: d.url, place: `Reader / ${PLACES[d.location ?? ''] ?? 'Library'}`, author: d.author ?? '', people: unique([d.author]), created: time(d.saved_at ?? d.created_at),
    parts: [...(d.notes?.trim() ? [{ text: `Note: ${d.notes.trim()}` }] : []), ...unique([d.summary]).map(s => ({ text: s })), ...(text ? [{ text }] : [])],
    extra: { what: d.category, ...(d.site_name ? { site: d.site_name } : {}), ...(all.length ? { labels: all } : {}), ...(/^https?:/.test(d.source_url ?? '') ? { link: d.source_url } : {}) },
  }
}
