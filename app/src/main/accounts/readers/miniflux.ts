import { type Work, hash, plain, reader, time, titleOf } from '../service'
import type { Web } from '../web'
import { type Draft, HOUR, WEEK, hand, only, part, serverOf } from './some'

interface Entry { id: number; status: string; title: string; url: string; published_at: string; changed_at: string; content: string; author: string; starred: boolean; tags?: string[] | null; feed?: { title: string; category?: { title: string } } }

/** When changes were last read, and when all was last gone through. */
interface Cursor { at: number; whole: number }

const signIn = (web: Web, server: string, key: string) => web.sign(only(server), { 'x-auth-token': key })

async function* list(w: Work<Cursor>, which: Record<string, string>): AsyncGenerator<Entry[]> {
  for (let offset = 0; !w.stopped; offset += 100) {
    // what changes meanwhile is met twice rather than missed
    const { entries, total } = await w.web.json<{ total: number; entries: Entry[] | null }>(`${serverOf(w)}/v1/entries?${new URLSearchParams({ ...which, order: 'changed_at', direction: 'desc', limit: '100', offset: `${offset}` })}`)
    yield entries ?? []
    if (offset + 100 >= total) return
  }
}

export const miniflux = reader<Cursor>({
  id: 'miniflux', name: 'Miniflux', about: 'The articles you have read or starred, with their text', home: 'https://miniflux.app', colour: '#3366cc', version: 1, pause: 200,
  key: {
    steps: ['In Miniflux open “Settings”, then “API Keys”.', 'Press “Create a new API key”, name it Crowler and save it.', 'Copy the key and paste it here with the address you open Miniflux with.'],
    label: 'API key', server: 'https://news.example.org',
  },
  async who(web, key, { server }) {
    signIn(web, server, key)
    const me = await web.json<{ id: number; username: string }>(`${server}/v1/me`)
    return { name: `${me.username} on ${new URL(server).host}`, me: `${me.id}` }
  },

  async read(w) {
    const now = Date.now(), c: Cursor = w.cursor ?? { at: 0, whole: 0 }, whole = now - c.whole > WEEK, seen = new Set<number>()
    signIn(w.web, serverOf(w), w.key)
    const take = async (l: Entry[]) => {
      const kept = l.filter(e => e.starred || e.status === 'read'), had = await w.known(l.map(e => `${e.id}`))
      // no longer starred, or marked as unread again
      await w.gone(...l.filter(e => !kept.includes(e) && had.has(`${e.id}`)).map(e => `${e.id}`))
      await hand(w, ...kept.filter(e => !seen.has(e.id) && time(e.published_at)! >= w.since && w.wanted(e.feed?.title ?? '', e.feed?.category?.title ?? '')).map(article))
      for (const e of l) seen.add(e.id)
    }
    const complete = await part(w, 'Articles', async () => {
      if (!whole) for await (const l of list(w, { changed_after: `${Math.floor((c.at - HOUR) / 1000)}` })) await take(l)
      else for (const which of [{ starred: 'true' }, { status: 'read' }] as Record<string, string>[]) for await (const l of list(w, which)) await take(l)
    })
    if (w.stopped || !complete) return 'part'
    await w.keep({ at: now, whole: whole ? now : c.whole })
    return whole ? 'whole' : 'part'
  },
})

function article(e: Entry): Draft {
  const text = plain(e.content), title = e.title.trim() || titleOf(text) || e.url
  const i: Draft = {
    id: `${e.id}`, kind: 'bookmark', title, url: e.url, place: [e.feed?.category?.title, e.feed?.title].filter(Boolean).join(' / ') || 'Miniflux', author: e.author ?? '', created: time(e.published_at), starred: e.starred,
    parts: [{ text: text || title }], ...(e.tags?.length ? { extra: { labels: e.tags } } : {}),
  }
  return { ...i, modified: time(e.changed_at), version: hash(i) }
}
