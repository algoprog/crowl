import { reader, time } from '../service'
import type { Web } from '../web'
import { type Draft, HOUR, WEEK, hand, only, part, serverOf } from './some'

interface Bookmark { id: number; url: string; title: string; description: string; notes: string; website_title?: string | null; website_description?: string | null; preview_image_url?: string | null; is_archived: boolean; unread: boolean; tag_names: string[]; date_added: string; date_modified: string }

/** When changes were last read, and when all was last gone through. */
interface Cursor { at: number; whole: number }

const signIn = (web: Web, server: string, key: string) => web.sign(only(server), { authorization: `Token ${key}` })

export const linkding = reader<Cursor>({
  id: 'linkding', name: 'Linkding', about: 'Bookmarks with their descriptions, notes and tags, the archived ones too', home: 'https://linkding.link', colour: '#5856e0', version: 1, pause: 150,
  key: {
    steps: ['In Linkding open “Settings”, then “Integrations”.', 'Under “REST API” press “Create API token”, name it Crowler, and copy the token, which is shown only once.', 'Paste it here with the address you open Linkding with.'],
    label: 'API token', server: 'https://links.example.org',
  },
  async who(web, key, { server }) {
    signIn(web, server, key)
    // Linkding does not say whose token it is
    await web.json(`${server}/api/user/profile/`)
    return { name: `Linkding on ${new URL(server).host}`, me: '' }
  },

  async read(w) {
    const server = serverOf(w), now = Date.now(), c: Cursor = w.cursor ?? { at: 0, whole: 0 }, whole = now - c.whole > WEEK
    signIn(w.web, server, w.key)
    let complete = true
    for (const path of ['bookmarks', 'bookmarks/archived']) complete = await part(w, path === 'bookmarks' ? 'Bookmarks' : 'Archived bookmarks', async () => {
      for (let offset = 0; !w.stopped; offset += 100) {
        const a = await w.web.json<{ next: string | null; results: Bookmark[] }>(`${server}/api/${path}/?${new URLSearchParams({ limit: '100', offset: `${offset}`, ...(whole ? {} : { modified_since: new Date(c.at - HOUR).toISOString() }) })}`)
        await hand(w, ...a.results.filter(b => time(b.date_added)! >= w.since && w.wanted(hostOf(b), ...b.tag_names)).map(b => bookmark(server, b)))
        if (!a.next) return
      }
    }) && complete
    if (w.stopped || !complete) return 'part'
    await w.keep({ at: now, whole: whole ? now : c.whole })
    return whole ? 'whole' : 'part'
  },
})

const hostOf = (b: Bookmark) => URL.parse(b.url)?.hostname.replace(/^www\./, '') ?? ''

function bookmark(server: string, b: Bookmark): Draft {
  // the server may give its own address wrongly when it stands behind another one, so only the way on it is taken
  const seen = URL.parse(b.preview_image_url ?? '', server), picture = seen && b.preview_image_url ? `${b.id}/${seen.pathname.split('/').at(-1)}` : '', title = b.title || b.website_title || b.url
  return {
    id: `${b.id}`, kind: 'bookmark', title, url: b.url, place: hostOf(b), created: time(b.date_added), modified: time(b.date_modified),
    parts: [{ text: (b.description || b.website_description || '').trim() || title }, ...(b.notes?.trim() ? [{ text: b.notes.trim(), place: 'Note' }] : []), ...(picture ? [{ picture }] : [])],
    ...(picture ? { at: { [picture]: `${server}${seen!.pathname}` } } : {}), extra: { ...(b.tag_names.length ? { labels: b.tag_names } : {}), ...(b.is_archived ? { status: 'archived' } : b.unread ? { status: 'unread' } : {}) },
  }
}
