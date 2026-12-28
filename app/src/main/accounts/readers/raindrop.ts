import { type Work, hash, reader, time, titleOf } from '../service'
import type { Web } from '../web'
import { DAY, DOCUMENT, type Draft, WEEK, away, hand, part } from './some'

interface Collection { _id: number; title: string; parent?: { $id: number } | null }
interface Raindrop {
  _id: number; title: string; link: string; excerpt?: string; note?: string; cover?: string; created: string; lastUpdate: string; domain?: string; type: string; tags?: string[]; important?: boolean; collection?: { $id: number }
  highlights?: { text: string; note?: string }[]; file?: { name: string; size?: number; type?: string }; creatorRef?: { fullName?: string }
}

/** When the reader last looked, and when all was last gone through. */
interface Cursor { at: number; whole: number }
type W = Work<Cursor>

const API = 'https://api.raindrop.io/rest/v1', TRASH = -99

const signIn = (web: Web, key: string) => web.sign(/^api\.raindrop\.io$/, { authorization: `Bearer ${key}` })

export const raindrop = reader<Cursor>({
  // 120 questions a minute
  id: 'raindrop', name: 'Raindrop.io', about: 'Bookmarks with their notes, highlights, covers and collections', home: 'https://app.raindrop.io', colour: '#0b7ed0', version: 1, pause: 600,
  key: {
    steps: ['Open the page below and sign in. Under “For Developers” press “Create new app”, name it Crowler, agree to the terms, and press “Create”.', 'Click on Crowler in the list, press “Create test token”, and say yes. “Test” only means that it is for your own account: it does not end.', 'Copy the test token and paste it here.'],
    link: 'https://app.raindrop.io/settings/integrations', label: 'Test token',
  },
  async who(web, key) {
    signIn(web, key)
    const { user } = await web.json<{ user: { _id: number; fullName: string } }>(`${API}/user`)
    return { name: `${user.fullName} on Raindrop.io`, me: `${user._id}` }
  },

  async read(w) {
    signIn(w.web, w.key)
    const now = Date.now(), c: Cursor = w.cursor ?? { at: 0, whole: 0 }, whole = now - c.whole > WEEK
    const where = new Map<number, Collection>()
    for (const path of ['collections', 'collections/childrens']) for (const i of (await w.web.json<{ items: Collection[] }>(`${API}/${path}`)).items) where.set(i._id, i)
    // a search knows days only
    const search = whole ? '' : `lastUpdate:>${new Date(c.at - 2 * DAY).toISOString().slice(0, 10)}`
    let done = 0
    const complete = await part(w, 'Bookmarks', async () => {
      for await (const { items, count } of pages(w, 0, search)) {
        await hand(w, ...items.map(r => ({ r, path: pathOf(where, r) })).filter(({ r, path }) => (time(r.created) ?? 0) >= w.since && w.wanted(...path, ...r.tags ?? [])).map(({ r, path }) => bookmark(r, path)))
        w.progress(done += items.length, Math.max(count, done))
      }
      if (!whole) for await (const { items } of pages(w, TRASH, search)) await w.gone(...items.map(r => `${r._id}`))
    })
    if (w.stopped || !complete) return 'part'
    await w.keep({ at: now, whole: whole ? now : c.whole })
    return whole ? 'whole' : 'part'
  },
})

async function* pages(w: W, collection: number, search: string): AsyncGenerator<{ items: Raindrop[]; count: number }> {
  for (let page = 0; ; page++) {
    const a = await w.web.json<{ items: Raindrop[]; count: number }>(`${API}/raindrops/${collection}?${new URLSearchParams({ perpage: '50', page: `${page}`, sort: 'created', ...(search ? { search } : {}) })}`)
    yield a
    if (a.items.length < 50 || w.stopped) return
  }
}

/** The collections a bookmark is in, from the outermost. */
function pathOf(where: Map<number, Collection>, r: Raindrop): string[] {
  const path: string[] = []
  for (let i = where.get(r.collection?.$id ?? -1); i && path.length < 20; i = where.get(i.parent?.$id ?? -1)) path.unshift(i.title)
  return path.length ? path : ['Unsorted']
}

function bookmark(r: Raindrop, path: string[]): Draft {
  // something the user put in as a file lies at Raindrop.io itself
  const own = URL.parse(r.link)?.host === 'api.raindrop.io', file = own && r.file && DOCUMENT.test(r.file.name) && (r.file.size ?? 0) <= 25 << 20 ? `${r._id}/${r.file.name.replaceAll('/', '-')}` : ''
  const shown = own && r.file?.type?.startsWith('image/') ? r.link : away(r.cover) ? r.cover! : '', cover = shown && `${r._id}/${hash(shown)}.jpg`
  return {
    id: `${r._id}`, kind: 'bookmark', title: r.title || titleOf(r.excerpt || r.note || '') || r.link, url: own ? `https://app.raindrop.io/my/${r.collection?.$id ?? 0}/item/${r._id}/preview` : r.link, place: path.join(' / '), author: r.creatorRef?.fullName ?? '', created: time(r.created), modified: time(r.lastUpdate), starred: Boolean(r.important),
    parts: [
      { text: [r.excerpt, r.note && `Note: ${r.note}`].filter(Boolean).join('\n') || r.title || r.link },
      ...(r.highlights ?? []).filter(h => h.text.trim()).map(h => ({ text: [h.text.trim(), h.note && `Note: ${h.note.trim()}`].filter(Boolean).join('\n'), place: 'Highlight' })),
      ...(cover ? [{ picture: cover }] : []),
    ],
    at: { ...(cover ? { [cover]: shown } : {}), ...(file ? { [file]: r.link } : {}) }, ...(file ? { file } : {}),
    extra: { what: r.type, ...(r.domain && !own ? { site: r.domain } : {}), ...(r.tags?.length ? { labels: r.tags } : {}) },
  }
}
