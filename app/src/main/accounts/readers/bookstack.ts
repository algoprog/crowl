import { type Work, hash, plain, reader, time } from '../service'
import type { Web } from '../web'
import { DOCUMENT, type Draft, HOUR, WEEK, away, day, hand, only, part, serverOf, unique } from './some'

interface Person { name: string }
interface Book { id: number; name: string; slug: string; description: string; created_at: string; updated_at: string }
interface Chapter extends Book { book_id: number; book_slug?: string }
interface Listed { id: number; book_id: number; chapter_id: number | null; name: string; slug: string; draft: boolean; template: boolean; updated_at: string; book_slug?: string }
interface Comment { comment: { html: string; created_by: Person | null; created_at: string }; children?: Comment[] }
interface File { id: number; name: string; extension: string; uploaded_to: number; external: boolean; created_at: string; updated_at: string }
interface Page extends Listed { html: string; created_at: string; created_by: Person | null; updated_by: Person | null; owned_by?: Person | null; tags?: { name: string; value: string }[]; comments?: { active?: Comment[]; archived?: Comment[] } }

/** When changes were last read, and when all was last gone through. */
interface Cursor { at: number; whole: number }
type W = Work<Cursor>

/** The token has two parts, which BookStack shows one below the other. */
const signIn = (web: Web, server: string, id: unknown, secret: string) => web.sign(only(server), { authorization: `Token ${String(id ?? '').trim()}:${secret.trim()}` })
/** A time as BookStack compares it, which is kept without a zone in UTC. */
const from = (n: number) => new Date(n).toISOString().slice(0, 19).replace('T', ' ')

async function* list<T>(w: W, what: string, more: Record<string, string> = {}, allow: number[] = []): AsyncGenerator<T[]> {
  for (let offset = 0; !w.stopped; offset += 100) {
    const a = await w.web.json<{ data: T[]; total: number } | null>(`${serverOf(w)}/api/${what}?${new URLSearchParams({ count: '100', offset: `${offset}`, ...more })}`, { allow })
    yield a?.data ?? []
    if (!a || offset + 100 >= a.total || !a.data.length) return
  }
}

export const bookstack = reader<Cursor>({
  // 180 questions a minute
  id: 'bookstack', name: 'BookStack', about: 'Pages with their pictures, files, tags and comments, books and chapters', home: 'https://www.bookstackapp.com', colour: '#206ea7', version: 1, pause: 370,
  key: {
    steps: ['In BookStack click your name, open “My Account” and there “Access & Security”. Under “API Tokens” press “Create Token”. If you do not see it, whoever runs the server has to give your role the right “Access system API”.', 'Name it Crowler, choose a date when it ends, and press “Save”.', 'Copy the “Token ID” and the “Token Secret”, which is shown only once, and paste both here.'],
    label: 'Token secret', server: 'https://wiki.example.org', address: '32 letters and digits', called: 'Token ID',
  },
  async who(web, key, { server, address }) {
    signIn(web, server, address, key)
    // BookStack does not say whose token it is
    await web.json(`${server}/api/books?count=1`)
    const a = await web.json<{ app_name?: string } | null>(`${server}/api/system`, { allow: [403, 404] })
    return { name: `${a?.app_name || 'BookStack'} on ${new URL(server).host}`, me: '' }
  },

  async read(w) {
    const server = serverOf(w), now = Date.now(), c: Cursor = w.cursor ?? { at: 0, whole: 0 }, whole = now - c.whole > WEEK, last = Math.max(w.since, whole ? 0 : c.at - HOUR)
    signIn(w.web, server, w.account.with.address, w.key)
    const books = new Map<number, Book>(), chapters = new Map<number, Chapter>(), seen = new Set<number>()
    const news = { sort: '-updated_at', ...(last ? { 'filter[updated_at:gt]': from(last) } : {}) }
    const placed = (p: { book_id: number; chapter_id?: number | null }) => unique([books.get(p.book_id)?.name, chapters.get(p.chapter_id ?? 0)?.name])
    let complete = await part(w, 'Books', async () => {
      for await (const l of list<Book>(w, 'books')) for (const b of l) books.set(b.id, b)
      for await (const l of list<Chapter>(w, 'chapters')) for (const x of l) chapters.set(x.id, x)
      await hand(w, ...[...books.values()].filter(b => w.wanted(b.name)).map(b => shelf(`book:${b.id}`, `${server}/books/${b.slug}`, 'Books', b)),
        ...[...chapters.values()].filter(x => w.wanted(...placed(x), x.name)).map(x => shelf(`chapter:${x.id}`, `${server}/books/${books.get(x.book_id)?.slug ?? x.book_slug}/chapter/${x.slug}`, placed(x).join(' / '), x)))
    })
    const take = async (id: number) => {
      const p = seen.has(id) || w.stopped ? null : await w.web.json<Page | null>(`${server}/api/pages/${id}`, { allow: [403, 404] })
      if (p && !p.template && !p.draft && w.wanted(...placed(p))) await page(w, server, p, placed(p).join(' / '), `${server}/books/${books.get(p.book_id)?.slug ?? p.book_slug}/page/${p.slug}`)
      seen.add(id)
    }
    complete = await part(w, 'Pages', async () => {
      for await (const l of list<Listed>(w, 'pages', news)) {
        const had = await w.known(l.map(p => `page:${p.id}`))
        for (const p of l) {
          if (w.stopped) return
          if (had.get(`page:${p.id}`)?.startsWith(stamp(p, placed(p).join(' / ')))) { if (!p.draft && w.wanted(...placed(p))) await w.same(`page:${p.id}`) } else await take(p.id)
        }
        await w.keep(c)
      }
      // a comment does not count as a change of its page. Older servers cannot list them
      for await (const l of list<{ commentable_id: number; commentable_type: string }>(w, 'comments', { sort: '-updated_at', 'filter[updated_at:gt]': from(c.at ? c.at - HOUR : now) }, [403, 404])) for (const m of l) if (m.commentable_type === 'page') await take(m.commentable_id)
    }) && complete
    complete = await part(w, 'Attached files', async () => {
      for await (const l of list<File>(w, 'attachments', news, [403, 404])) {
        const had = await w.known(l.map(f => `file:${f.id}`))
        for (const f of l) {
          const id = `file:${f.id}`, version = hash(f.updated_at, f.name), name = f.name.toLowerCase().endsWith(`.${f.extension.toLowerCase()}`) ? f.name : `${f.name}.${f.extension}`, file = `${f.id}/${name.replaceAll('/', '-')}`
          if (w.stopped) return
          if (had.get(id) === version) { await w.same(id); continue }
          const p = !f.external && DOCUMENT.test(name) ? await w.web.json<Page | null>(`${server}/api/pages/${f.uploaded_to}`, { allow: [403, 404] }) : null
          if (!p || p.template || p.draft || !w.wanted(...placed(p))) continue
          // it comes as text inside an answer
          const get = async () => Buffer.from((await w.web.json<{ content?: string }>(`${server}/api/attachments/${f.id}`)).content ?? '', 'base64')
          await hand(w, { id, kind: 'file', title: f.name, url: `${server}/attachments/${f.id}`, place: [...placed(p), p.name].join(' / '), created: time(f.created_at), modified: time(f.updated_at), version, file, at: { [file]: get } })
        }
      }
    }) && complete
    if (w.stopped || !complete) return 'part'
    await w.keep({ at: now, whole: whole ? now : c.whole })
    return whole ? 'whole' : 'part'
  },
})

const shelf = (id: string, url: string, place: string, b: Book): Draft => ({ id, kind: 'folder', title: b.name, url, place, created: time(b.created_at), modified: time(b.updated_at), version: hash(b.name, b.description, place), parts: [{ text: b.description?.trim() || b.name }] })
/** The part of a version that a list of pages tells already. */
const stamp = (p: Listed, place: string) => `${hash(p.updated_at, p.name, place)} `
const said = (all: Comment[] = []): Comment['comment'][] => all.flatMap(c => [c.comment, ...said(c.children)])

async function page(w: W, server: string, p: Page, place: string, url: string): Promise<void> {
  const id = `page:${p.id}`, comments = [...said(p.comments?.active), ...said(p.comments?.archived)].sort((a, b) => a.created_at.localeCompare(b.created_at)), tags = (p.tags ?? []).map(t => [t.name, t.value].filter(Boolean).join(': '))
  const version = stamp(p, place) + hash(comments, tags)
  if ((await w.known([id])).get(id) === version) return w.same(id)
  const pictures: { picture: string; text: string }[] = []
  for (const [tag, src] of p.html.matchAll(/<img\b[^>]*\bsrc="([^"]+)"[^>]*>/gi)) {
    const u = URL.parse(src!.replaceAll('&amp;', '&'), server), name = `${p.id}/${hash(u?.href).slice(0, 12)}`
    if (!u || pictures.length >= 20 || pictures.some(x => x.picture === name) || w.stopped) continue
    const own = u.origin === new URL(server).origin
    if (!own && !away(u.href)) continue
    // where pictures are kept behind the sign-in, they are only given to a token in another way
    const kept = own ? await w.picture(name, u.href) ?? (u.pathname.includes('/uploads/images/') ? await w.picture(name, `${server}/api/image-gallery/url/data?url=${encodeURIComponent(u.href)}`) : null) : null
    if (kept) pictures.push({ picture: kept, text: /\balt="([^"]*)"/i.exec(tag)?.[1] ?? '' })
  }
  if (w.stopped) return
  await w.put({
    id, kind: 'document', title: p.name, url, place, author: p.created_by?.name ?? '', people: unique([p.created_by?.name, p.updated_by?.name, ...comments.map(c => c.created_by?.name)]), created: time(p.created_at), modified: time(p.updated_at), version,
    parts: [{ text: plain(p.html) || p.name }, ...comments.map(c => ({ text: `${c.created_by?.name ?? 'Someone'}: ${plain(c.html)}`, place: day(c.created_at) })), ...pictures], ...(tags.length ? { extra: { labels: tags } } : {}),
  })
}
