import { type Piece, reader, titleOf } from '../service'
import { Refused, SignedOut } from '../web'
import { Changed, lenient } from './form'
import { Inside, inside } from './inside'
import { DAY, type Draft, hand, some } from './some'

interface Shown { u?: string; x?: number }
/** A post or a comment, as Reddit names its fields. */
interface Thing {
  name?: string; author?: string; subreddit?: string; subreddit_name_prefixed?: string; permalink?: string; created_utc?: number; saved?: boolean; likes?: boolean | null; num_comments?: number
  title?: string; selftext?: string; url?: string; url_overridden_by_dest?: string; is_self?: boolean; is_gallery?: boolean; link_flair_text?: string | null; crosspost_parent_list?: Thing[]
  preview?: { images?: { source?: { url?: string }; resolutions?: { url?: string; width?: number }[] }[] }
  media_metadata?: Record<string, { p?: Shown[]; s?: Shown } | null> | null; gallery_data?: { items?: { media_id?: string; caption?: string }[] } | null
  body?: string; link_title?: string; link_author?: string; link_permalink?: string
}
interface Listing { data?: { children?: { kind?: string; data?: Thing }[]; after?: string | null } }
/** What is in each list, in its order, and when they were last gone through whole. */
interface Cursor { lists: Record<string, string[]>; looked: number }

const NAME = 'Reddit', HOME = 'https://www.reddit.com', PAGE = `${HOME}/robots.txt`
/** What the user did with it, by the name of the list. */
const LISTS = { saved: 'saved', submitted: 'my post', comments: 'my comment', upvoted: 'upvoted' }
/** Reddit shows no more than the last thousand of a list. Older ones that were read before are kept. */
const MOST = 900
const OWN = /^https:\/\/(i|preview|external-preview)\.redd\.it\//

const me = (i: Inside) => i.json<{ data?: { name?: string; id?: string } }>(`${HOME}/api/me.json?raw_json=1`)

export const reddit = reader<Cursor>({
  id: 'reddit', name: NAME, about: 'Posts and comments you saved, upvoted or wrote', home: HOME, colour: '#ff4500', version: 1, pause: 800,
  window: { start: `${HOME}/login/`, hosts: /^www\.reddit\.com$/, forbids: true },
  async who(web) {
    const a = await me(new Inside(NAME, PAGE, web.window))
    return a?.data?.name ? { name: `u/${a.data.name}`, me: a.data.id ?? a.data.name } : null
  },

  read: own => inside(own as never, NAME, PAGE, 2000, async i => {
    const user = (await me(i))?.data?.name
    if (!user) throw new SignedOut()
    const { w, tell } = lenient(own, NAME), c: Cursor = { lists: {}, looked: 0, ...w.cursor }, now = Date.now(), all = now - c.looked > DAY
    let good = 0, n = 0, why: Error | undefined
    for (const [what, did] of Object.entries(LISTS)) {
      if (w.stopped) return 'part' as const
      const had = new Set(c.lists[what]), there: string[] = []
      let whole = false
      try {
        for (let after: string | null | undefined = '', page = 0; page < 20; page++) {
          const a: Listing | null = await i.json(`${HOME}/user/${encodeURIComponent(user)}/${what}.json?limit=100&raw_json=1&sort=new${after ? `&after=${after}` : ''}`)
          if (!Array.isArray(a?.data?.children)) throw new Changed(NAME, what)
          const things = a.data.children.flatMap(x => (x?.data?.name && x.data.permalink ? [x.data] : []))
          if (a.data.children.length && !things.length) throw new Changed(NAME, what)
          for (const part of some(things, 20)) {
            const drafts = part.filter(t => (t.created_utc ?? 0) * 1000 >= w.since && w.wanted(t.subreddit ?? '', t.subreddit_name_prefixed ?? '')).map(t => draft(t, did))
            await hand(w, ...drafts)
            if (w.stopped) return 'part' as const
          }
          there.push(...things.map(t => t.name!))
          w.progress(n += things.length, n + (a.data.after ? 100 : 0))
          after = a.data.after
          if (!after) { whole = true; break }
          // the last ones come first: from here on all is known
          if (!all && things.some(t => had.has(t.name!))) break
        }
        good++
      } catch (e) {
        if (!(e instanceof Refused || e instanceof Changed)) throw e
        // some accounts keep what they upvoted to themselves, also from this list
        if (what !== 'upvoted') { why ??= e; w.warn(`What Reddit lists as “${what}” could not be read. ${e.message}`) }
        continue
      }
      const gone = whole ? left(c.lists[what] ?? [], there) : []
      const here = new Set([...there, ...gone])
      c.lists[what] = [...there, ...(c.lists[what] ?? []).filter(id => !here.has(id))]
      const still = new Set(Object.values(c.lists).flat())
      await w.gone(...gone.filter(id => !still.has(id)))
      await w.keep(c)
    }
    if (!good && why) throw why
    if (all) { c.looked = now; await w.keep(c) }
    tell()
    return 'part' as const
  }),
})

/** Those of the last look that were taken out of the list since, and did not just fall off its end. */
function left(before: string[], now: string[]): string[] {
  const there = new Set(now), last = Math.max(now.length, before.length) < MOST ? before.length : before.findLastIndex(id => there.has(id))
  return before.slice(0, Math.max(0, last)).filter(id => !there.has(id))
}

function draft(t: Thing, did: string): Draft {
  const url = new URL(t.permalink!, HOME).href, made = (t.created_utc ?? 0) * 1000 || undefined, author = t.author ? `u/${t.author}` : ''
  const all = { id: t.name!, kind: 'post' as const, url, place: t.subreddit_name_prefixed ?? '', author, people: author ? [author] : [], created: made, modified: made, starred: t.saved === true || did === 'saved' }
  if (t.body !== undefined) return { ...all, title: t.link_title || titleOf(t.body) || 'Comment', parts: [{ text: t.body }], extra: { comment: true } }

  // what was passed on from elsewhere has its text and pictures there
  const from = t.crosspost_parent_list?.[0], at: Record<string, string> = {}, x = from ?? t
  const link = t.url_overridden_by_dest ?? t.url ?? '', out = !t.is_self && link && !/^https:\/\/(\w+\.)?redd(it\.com|\.it)\//.test(link) ? link : ''
  const text = [t.selftext, from?.selftext, out, t.link_flair_text ? `Flair: ${t.link_flair_text}` : ''].filter(Boolean).join('\n\n')
  const pictures: Piece[] = shown(x).slice(0, 20).map((p, n) => { const name = `${t.name}.${n}`; at[name] = p.url; return { picture: name, text: p.words } })
  return { ...all, title: t.title || 'Post', parts: [...(text ? [{ text }] : []), ...pictures], at, ...(from?.subreddit_name_prefixed ? { extra: { from: from.subreddit_name_prefixed } } : {}) }
}
/** Its pictures, as Reddit keeps them, in a size that can be read. */
function shown(t: Thing): { url: string; words: string }[] {
  const all = t.gallery_data?.items?.length
    ? t.gallery_data.items.map(g => { const m = t.media_metadata?.[g.media_id ?? '']; return { url: m?.p?.at(-1)?.u ?? m?.s?.u ?? '', words: g.caption ?? '' } })
    : (t.preview?.images ?? []).slice(0, 1).map(p => ({ url: p.resolutions?.at(-1)?.url ?? p.source?.url ?? '', words: '' }))
  return all.filter(p => OWN.test(p.url))
}
