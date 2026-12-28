import { type Piece, type Work, reader, time, titleOf } from '../service'
import type { Web } from '../web'
import { type Draft, WEEK, away, newest, only, part, serverOf, some, unique } from './some'

interface Person { did: string; handle: string; displayName?: string }
interface Embed {
  $type?: string; images?: { fullsize: string; alt?: string }[]; items?: { fullsize?: string; alt?: string }[]; external?: { uri: string; title: string; description: string }; thumbnail?: string; alt?: string
  media?: Embed; record?: { author?: Person; value?: { text?: string }; record?: { author?: Person; value?: { text?: string } } }
}
interface Post {
  uri: string; cid: string; author: Person; indexedAt: string; editedAt?: string; embed?: Embed; viewer?: { like?: string; bookmarked?: boolean }
  record: { text?: string; createdAt?: string; tags?: string[]; reply?: object; facets?: { features?: { uri?: string; tag?: string }[] }[] }
}
interface Session { accessJwt: string; handle: string; did: string; didDoc?: { service?: { id: string; serviceEndpoint: string }[] } }

/** When all was last gone through. */
interface Cursor { whole: number }
type W = Work<Cursor>

/** Bluesky takes an app password only in exchange for a key that lasts a few hours. The account may lie at another host than the one people sign in at. */
async function signIn(web: Web, server: string, address: string, key: string): Promise<{ api: string; me: Session }> {
  const me = await web.json<Session>(`${server}/xrpc/com.atproto.server.createSession`, { body: { identifier: address.trim().replace(/^@/, ''), password: key.trim() } })
  const home = URL.parse(me.didDoc?.service?.find(s => s.id.endsWith('#atproto_pds'))?.serviceEndpoint ?? ''), api = home && away(home.href) ? home.origin : server
  web.sign(only(api), { authorization: `Bearer ${me.accessJwt}` })
  return { api: `${api}/xrpc`, me }
}
const nameOf = (p: Person) => p.displayName?.trim() || p.handle

export const bluesky = reader<Cursor>({
  // 3000 questions in five minutes, and 300 sign-ins a day
  id: 'bluesky', name: 'Bluesky', about: 'Your posts, saved posts and likes, and posts that answer, quote or mention you, with their pictures', home: 'https://bsky.app', colour: '#0085ff', version: 1, pause: 300,
  key: {
    steps: ['Open the page below, sign in, and press “Add App Password”.', 'Name it Crowler, leave out direct messages, and press “Next”.', 'Copy the app password and paste it here, with your handle. Do not use the password of your account itself.'],
    link: 'https://bsky.app/settings/app-passwords', label: 'App password', server: 'https://bsky.social', usual: 'https://bsky.social', address: 'you.bsky.social', called: 'Handle',
  },
  async who(web, key, { server, address }) {
    // the password of the account itself opens far more, and is not to be kept here
    if (!/^[a-z\d]{4}(-[a-z\d]{4}){3}$/i.test(key.trim())) throw new Error('This is not an app password: those look like “abcd-1234-efgh-5678”.')
    const { me } = await signIn(web, server, address, key)
    return { name: `@${me.handle} on Bluesky`, me: me.did }
  },

  async read(w) {
    const { api, me } = await signIn(w.web, serverOf(w), String(w.account.with.address ?? ''), w.key)
    const now = Date.now(), c: Cursor = w.cursor ?? { whole: 0 }, whole = now - c.whole > WEEK
    const lists: [string, AsyncGenerator<Draft[]>][] = [
      ['Your posts', feed(w, me.did, `${api}/app.bsky.feed.getAuthorFeed?actor=${me.did}&filter=posts_with_replies`, 'posts')],
      ['Your saved posts', feed(w, me.did, `${api}/app.bsky.bookmark.getBookmarks?`, 'bookmarks')],
      ['Your likes', feed(w, me.did, `${api}/app.bsky.feed.getActorLikes?actor=${me.did}`, 'likes')],
      ['Posts that mention you', feed(w, me.did, `${api}/app.bsky.notification.listNotifications?reasons=mention&reasons=reply&reasons=quote`, 'mentions', api)],
    ]
    let complete = true
    for (const [n, [what, all]] of lists.entries()) {
      w.progress(n, lists.length)
      complete = await part(w, what, () => newest(w, whole, all)) && complete
      if (w.stopped) return 'part'
      await w.keep(c)
    }
    if (whole && complete) await w.keep({ whole: now })
    return whole && complete ? 'whole' : 'part'
  },
})

interface Answer { cursor?: string; feed?: { post: Post; reason?: object }[]; bookmarks?: { item: Post | { uri: string; record?: undefined } }[]; notifications?: { uri: string }[] }
async function* feed(w: W, me: string, url: string, what: string, api = ''): AsyncGenerator<Draft[]> {
  for (let cursor = ''; ;) {
    const a = await w.web.json<Answer>(`${url}&limit=100${cursor && `&cursor=${encodeURIComponent(cursor)}`}`.replace('?&', '?'))
    let all: Post[] = []
    // a post that somebody passed on is not one of the user's own
    if (a.feed) all = a.feed.filter(f => what !== 'posts' || f.post.author.did === me).map(f => f.post)
    // one that was deleted since, or whose author blocks the user, comes without its text
    else if (a.bookmarks) all = a.bookmarks.flatMap(b => (b.item.record ? b.item as Post : []))
    else for (const l of some(unique((a.notifications ?? []).map(n => n.uri)), 25)) all.push(...(await w.web.json<{ posts: Post[] }>(`${api}/app.bsky.feed.getPosts?${l.map(u => `uris=${encodeURIComponent(u)}`).join('&')}`)).posts)
    yield all.map(p => post(me, p)).filter(i => (i.created ?? 0) >= w.since && w.wanted(String(i.place).split(' / ')[1]!, String(i.extra?.account)))
    if (w.since && what === 'posts' && all.length && Date.parse(all.at(-1)!.indexedAt) < w.since) return
    if (!a.cursor || a.cursor === cursor) return
    cursor = a.cursor
  }
}

function post(me: string, p: Post): Draft {
  const e = p.embed, media = e?.media ?? e, r = e?.record?.record ?? e?.record, text = p.record.text?.trim() ?? '', key = p.uri.split('/').at(-1)!
  const shown = [...media?.images ?? media?.items ?? [], ...(media?.thumbnail ? [{ fullsize: media.thumbnail, alt: media.alt }] : [])], at: Record<string, string> = {}
  const pieces = shown.map((s, n): Piece => {
    const name = `${key}/${p.cid.slice(-12)}-${n}.jpg`, alt = s.alt?.trim() ?? ''
    if (!s.fullsize || !away(s.fullsize)) return { text: alt }
    at[name] = s.fullsize
    return { picture: name, text: alt }
  }).filter(i => i.text || i.picture)
  // links are cut short in the text itself
  const urls = unique((p.record.facets ?? []).flatMap(f => (f.features ?? []).map(x => x.uri))).filter(u => u !== media?.external?.uri && !text.includes(u)), tags = unique([...p.record.tags ?? [], ...(p.record.facets ?? []).flatMap(f => (f.features ?? []).map(x => x.tag))])
  const place = p.author.did === me ? 'Your posts' : p.viewer?.bookmarked ? 'Saved' : p.viewer?.like ? 'Likes' : 'Mentions'
  return {
    id: p.uri, kind: 'post', title: titleOf(text) || titleOf(shown.find(s => s.alt)?.alt ?? '') || `Post by ${nameOf(p.author)}`, url: `https://bsky.app/profile/${p.author.did}/post/${key}`, place: `Bluesky / ${place}`, author: nameOf(p.author), people: unique([nameOf(p.author), r?.author && nameOf(r.author)]),
    created: Math.min(time(p.record.createdAt) ?? Infinity, time(p.indexedAt) ?? Date.now()), modified: time(p.editedAt), starred: Boolean(p.viewer?.bookmarked || p.viewer?.like), at,
    parts: [
      ...(text || urls.length ? [{ text: [text, ...urls].filter(Boolean).join('\n') }] : []),
      ...(r?.value?.text ? [{ text: `${r.author ? nameOf(r.author) : 'Someone'}: ${r.value.text}`, place: 'Quoted' }] : []),
      ...(media?.external ? [{ text: unique([media.external.title, media.external.description, media.external.uri]).join('\n'), place: 'Link' }] : []),
      ...pieces,
    ],
    extra: { account: `@${p.author.handle}`, ...(p.viewer?.bookmarked ? { bookmarked: true } : {}), ...(p.viewer?.like ? { favourite: true } : {}), ...(tags.length ? { labels: tags } : {}) },
  }
}
