import { type Piece, type Work, plain, reader, time, titleOf } from '../service'
import type { Web } from '../web'
import { type Draft, WEEK, away, newest, only, part, serverOf, unique } from './some'

interface Person { id: string; username: string; acct: string; display_name: string }
interface Media { id: string; type: string; url: string | null; preview_url: string | null; description: string | null }
interface Status {
  id: string; uri: string; url: string | null; created_at: string; edited_at: string | null; account: Person; content: string; visibility: string; spoiler_text: string; media_attachments: Media[]; mentions: { id: string; acct: string }[]; tags: { name: string }[]
  card: { url: string; title: string; description: string } | null; poll?: { options: { title: string }[] } | null; quote?: { quoted_status?: Status | null } | null; favourited?: boolean; bookmarked?: boolean
}

/** When all was last gone through. */
interface Cursor { whole: number }
type W = Work<Cursor>

const signIn = (web: Web, server: string, key: string) => web.sign(only(server), { authorization: `Bearer ${key}` })
const whoAmI = (web: Web, server: string) => web.json<Person>(`${server}/api/v1/accounts/verify_credentials`)
const nameOf = (p: Person) => p.display_name.replace(/:\w+:/g, '').trim() || p.username

export const mastodon = reader<Cursor>({
  // 300 questions in five minutes
  id: 'mastodon', name: 'Mastodon', about: 'Your posts, bookmarks and favourites, and posts that mention you, with their pictures', home: 'https://joinmastodon.org', colour: '#6364ff', version: 1, pause: 1100,
  key: {
    steps: ['In Mastodon, open “Preferences”, then “Development”, and press “New application”.', 'Name it Crowler. Under “Scopes” tick only “read”, untick what else is ticked, and press “Submit”.', 'Click on Crowler in the list, copy “Your access token”, and paste it here.'],
    label: 'Access token', server: 'https://mastodon.social',
  },
  async who(web, key, { server }) {
    signIn(web, server, key)
    const me = await whoAmI(web, server)
    return { name: `@${me.username}@${new URL(server).host}`, me: me.id }
  },

  async read(w) {
    const server = serverOf(w), now = Date.now(), c: Cursor = w.cursor ?? { whole: 0 }, whole = now - c.whole > WEEK
    signIn(w.web, server, w.key)
    const me = await whoAmI(w.web, server), api = `${server}/api/v1`
    const lists: [string, string][] = [
      ['Your posts', `${api}/accounts/${me.id}/statuses?limit=40&exclude_reblogs=true`], ['Your bookmarks', `${api}/bookmarks?limit=40`], ['Your favourites', `${api}/favourites?limit=40`], ['Posts that mention you', `${api}/notifications?limit=80&types[]=mention`],
    ]
    let complete = true
    for (const [n, [what, url]] of lists.entries()) {
      w.progress(n, lists.length)
      complete = await part(w, what, () => newest(w, whole, pages(w, server, me, url))) && complete
      if (w.stopped) return 'part'
      // from here on what is kept already is passed over, also when this is stopped
      await w.keep(c)
    }
    if (whole && complete) await w.keep({ whole: now })
    return whole && complete ? 'whole' : 'part'
  },
})

async function* pages(w: W, server: string, me: Person, first: string): AsyncGenerator<Draft[]> {
  for (let url = first; url;) {
    const a = await w.web.ask(url), l = await a.json() as (Status | { type: string; status?: Status | null })[]
    const all = l.flatMap(x => ('content' in x ? x : x.status ?? []))
    yield all.map(s => post(server, me, s)).filter(i => (i.created ?? 0) >= w.since && w.wanted(...String(i.place).split(' / '), String(i.extra?.account)))
    // own posts come in the order they were written
    if (w.since && first.includes('/accounts/') && all.length && Date.parse(all.at(-1)!.created_at) < w.since) return
    const next = /<([^>]+)>;\s*rel="next"/.exec(a.headers.get('link') ?? '')?.[1]
    url = next && URL.parse(next)?.origin === new URL(server).origin && next !== url ? next : ''
  }
}

function post(server: string, me: Person, s: Status): Draft {
  const text = plain(s.content), at: Record<string, string> = {}, shown: Piece[] = [], quoted = s.quote?.quoted_status
  for (const m of s.media_attachments) {
    const url = m.type === 'image' ? m.url ?? m.preview_url : m.preview_url, name = `${m.id}.jpg`
    // pictures lie at a host of their own, which the server names
    if (url && (away(url) || url.startsWith(`${server}/`))) { at[name] = url; shown.push({ picture: name, text: m.description?.trim() ?? '' }) } else if (m.description?.trim()) shown.push({ text: m.description.trim() })
  }
  const place = s.account.id === me.id ? 'Your posts' : s.bookmarked ? 'Bookmarks' : s.favourited ? 'Favourites' : 'Mentions'
  return {
    id: s.id, kind: 'post', title: titleOf(s.spoiler_text || text) || titleOf(s.media_attachments.find(m => m.description)?.description ?? '') || `Post by ${nameOf(s.account)}`, url: s.url ?? s.uri, place: `${new URL(server).host} / ${place}`, author: nameOf(s.account), people: unique([nameOf(s.account), ...s.mentions.map(m => `@${m.acct}`)]),
    created: time(s.created_at), modified: time(s.edited_at ?? s.created_at), starred: Boolean(s.bookmarked || s.favourited), at,
    parts: [
      { text: [s.spoiler_text, text, ...(s.poll?.options ?? []).map(o => `- ${o.title}`)].filter(Boolean).join('\n') },
      ...(quoted ? [{ text: `${nameOf(quoted.account)}: ${plain(quoted.content)}`, place: 'Quoted' }] : []),
      ...(s.card ? [{ text: unique([s.card.title, s.card.description, s.card.url]).join('\n'), place: 'Link' }] : []),
      ...shown,
    ].filter(p => p.text || 'picture' in p),
    extra: { account: `@${s.account.acct}`, ...(s.bookmarked ? { bookmarked: true } : {}), ...(s.favourited ? { favourite: true } : {}), ...(s.visibility === 'direct' ? { private: true } : {}), ...(s.tags.length ? { labels: s.tags.map(t => t.name) } : {}) },
  }
}
