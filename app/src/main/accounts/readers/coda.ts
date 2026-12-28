import { type Work, reader, time, titleOf } from '../service'
import { Refused, type Web } from '../web'
import { type Draft, WEEK, away, day, hand, part, unique } from './some'

interface Doc { id: string; name: string; browserLink: string; ownerName: string; createdAt: string; updatedAt: string; folder?: { name?: string }; workspace?: { name?: string } }
interface Person { name?: string }
interface Page { id: string; name: string; subtitle?: string; browserLink: string; contentType: string; parent?: { id: string }; authors?: Person[]; createdAt?: string; updatedAt?: string; createdBy?: Person }
interface Line { itemContent?: { style: string; content: string; lineLevel?: number } }
interface Table { id: string; name: string; tableType: string; browserLink: string; parent?: { name?: string } }
interface Column { id: string; name: string; display?: boolean; format: { type: string } }
interface Row { id: string; name: string; browserLink: string; createdAt: string; updatedAt: string; values: Record<string, unknown> }
interface Comment { id: string; state: string; createdAt: string | null; updatedAt: string | null; createdBy?: Person; anchor?: string | null; content?: string; replies?: { content: string; createdBy?: Person; createdAt: string | null }[]; location?: { pageId?: string; rowId?: string } }
interface List<T> { items: T[]; nextPageToken?: string; nextSyncToken?: string }

/** Of each document when it last changed, its pages and comments, and for each table where its changes go on. And when all was last gone through. */
interface Cursor { docs: Record<string, { at: string; own: string[]; tables: Record<string, string> }>; whole: number }
type W = Work<Cursor>

// Coda is becoming a part of Superhuman, and its official description names the new address
const API = 'https://docs.superhuman.com/apis/v1'
const signIn = (web: Web, key: string) => web.sign(/^docs\.superhuman\.com$/, { authorization: `Bearer ${key}` })

async function* list<T>(w: W, path: string, more: Record<string, string> = {}): AsyncGenerator<List<T>> {
  for (let next = ''; ;) {
    const a = await w.web.json<List<T>>(`${API}${path}?${new URLSearchParams({ ...more, limit: '100', ...(next ? { pageToken: next } : {}) })}`)
    yield a
    if (!a.nextPageToken || w.stopped) return
    next = a.nextPageToken
  }
}
async function all<T>(w: W, path: string, more?: Record<string, string>): Promise<T[]> {
  const out: T[] = []
  for await (const l of list<T>(w, path, more)) out.push(...l.items)
  return out
}

export const coda = reader<Cursor>({
  // a hundred questions in six seconds, and four in six seconds for lists of documents
  id: 'coda', name: 'Coda', about: 'Documents you have opened: their pages, the rows of their tables, and comments', home: 'https://coda.io', colour: '#f46a54', version: 1, pause: 250,
  key: {
    steps: ['Open the page below, which shows the settings of your account, and go to “API settings”.', 'Press “Generate API token”, name it Crowler and add no restriction: a restricted token cannot list your documents.', 'Copy the token, which is shown only once, and paste it here. Crowler only reads with it.'],
    link: 'https://coda.io/account', label: 'API token',
  },
  async who(web, key) {
    signIn(web, key)
    const me = await web.json<{ name: string; loginId: string }>(`${API}/whoami`)
    return { name: `${me.name} on Coda`, me: me.loginId }
  },

  async read(w) {
    signIn(w.web, w.key)
    const now = Date.now(), c: Cursor = w.cursor ?? { docs: {}, whole: 0 }, whole = now - c.whole > WEEK, seen = new Set<string>(), docs: Doc[] = []
    for (const d of await all<Doc>(w, '/docs')) if (w.wanted(d.name, d.folder?.name ?? '', d.workspace?.name ?? '')) {
      seen.add(d.id)
      if (time(d.updatedAt)! >= w.since && (whole || c.docs[d.id]?.at !== d.updatedAt)) docs.push(d)
    }
    if (w.stopped) return 'part'
    let complete = true
    for (const [n, d] of docs.entries()) {
      w.progress(n, docs.length)
      complete = await part(w, d.name || 'A document', async () => { complete = await document(w, c, d, whole) && complete }) && complete
      if (w.stopped) return 'part'
      await w.keep(c)
    }
    // the rows of a document that is gone are taken out when all is gone through
    for (const id of Object.keys(c.docs)) if (!seen.has(id)) { await w.gone(id, ...c.docs[id]!.own); delete c.docs[id] }
    await w.keep(whole && complete ? { ...c, whole: now } : c)
    return whole && complete ? 'whole' : 'part'
  },
})

/** Reads a document. False when a table of it was refused. */
async function document(w: W, c: Cursor, d: Doc, whole: boolean): Promise<boolean> {
  const place = unique([d.workspace?.name, d.folder?.name]).join(' / '), under = [place, d.name].filter(Boolean).join(' / '), had = c.docs[d.id], path = `/docs/${d.id}`, own = new Set<string>(), tables: Record<string, string> = {}
  let complete = true
  await hand(w, { id: d.id, kind: 'document', title: d.name, url: d.browserLink, place: place || 'Coda', author: d.ownerName, people: unique([d.ownerName]), created: time(d.createdAt), modified: time(d.updatedAt), version: `${d.updatedAt} ${d.name} ${place}`, parts: [{ text: d.name }] })

  const pages = await all<Page>(w, `${path}/pages`), of = new Map(pages.map(p => [p.id, p])), known = await w.known(pages.map(p => `${d.id}/${p.id}`))
  for (const p of pages) {
    if (w.stopped) return false
    const id = `${d.id}/${p.id}`, above: string[] = [], version = `${p.updatedAt} ${p.name}`
    for (let x = of.get(p.parent?.id ?? ''); x && above.length < 20; x = of.get(x.parent?.id ?? '')) above.unshift(x.name)
    own.add(id)
    if (p.updatedAt && known.get(id) === version) { await w.same(id); continue }
    const lines = p.contentType === 'canvas' ? await all<Line>(w, `${path}/pages/${p.id}/content`).catch(e => { if (e instanceof Refused) return []; throw e }) : [], author = p.createdBy?.name ?? p.authors?.[0]?.name ?? d.ownerName
    await hand(w, {
      id, kind: 'page', title: p.name || d.name, url: p.browserLink, place: [under, ...above].join(' / '), author, people: unique([author, ...(p.authors ?? []).map(a => a.name)]), created: time(p.createdAt), modified: time(p.updatedAt ?? d.updatedAt), version,
      parts: [{ text: [p.subtitle, ...lines.map(line)].filter(Boolean).join('\n') || p.name || d.name }],
    })
  }

  for (const t of await all<Table>(w, `${path}/tables`)) {
    // a view only shows rows of a table once more
    if (t.tableType === 'view') continue
    if (w.stopped) return false
    const read = await part(w, `${d.name} / ${t.name}`, async () => { tables[t.id] = await rows(w, d, t, under, whole ? '' : had?.tables[t.id] ?? '') })
    if (!read && had?.tables[t.id]) tables[t.id] = had.tables[t.id]!
    complete &&= read
  }

  for (const m of await w.web.json<List<Comment> | null>(`${API}${path}/comments?limit=100`, { allow: [400, 403, 404] }).then(a => a?.items ?? [])) {
    const id = `${d.id}/comment:${m.id}`, version = `${m.updatedAt} ${m.state}`
    if (w.stopped) return false
    own.add(id)
    if ((await w.known([id])).get(id) === version) { await w.same(id); continue }
    const s = await w.web.json<Comment | null>(`${API}${path}/comments/${m.id}`, { allow: [404] }), page = of.get(s?.location?.pageId ?? '')
    if (!s?.content?.trim()) { own.delete(id); continue }
    const said = [s, ...s.replies ?? []].map(x => ({ who: x.createdBy?.name ?? 'Someone', text: x.content!.trim(), at: x.createdAt }))
    await hand(w, {
      id, kind: 'message', title: titleOf(s.content), url: page?.browserLink ?? d.browserLink, place: page ? `${under} / ${page.name}` : under, author: said[0]!.who, people: unique(said.map(x => x.who)), created: time(s.createdAt), modified: time(s.updatedAt ?? s.createdAt), version,
      parts: [...(s.anchor?.trim() ? [{ text: s.anchor.trim(), place: 'About' }] : []), ...said.map(x => ({ text: `${x.who}: ${x.text}`, place: day(x.at) }))], extra: { status: s.state === 'Resolved' ? 'resolved' : 'open' },
    })
  }
  if (w.stopped) return false
  await w.gone(...(had?.own ?? []).filter(id => !own.has(id)))
  c.docs[d.id] = { at: d.updatedAt, own: [...own], tables }
  return complete
}

const MARK: Record<string, string> = { h1: '# ', h2: '## ', h3: '### ', h4: '#### ', bulletedList: '- ', numberedList: '- ', checkboxList: '- ', collapsibleList: '- ', blockQuote: '> ', pullQuote: '> ' }
const line = ({ itemContent: i }: Line) => (i?.content.trim() ? '  '.repeat(i.lineLevel ?? 0) + (MARK[i.style] ?? '') + i.content.trim() : '')

/** Hands in the rows of a table, or only those that changed since the mark Coda gave the last time. Gives the next mark. */
async function rows(w: W, d: Doc, t: Table, under: string, mark: string): Promise<string> {
  const path = `/docs/${d.id}/tables/${encodeURIComponent(t.id)}`, columns = await all<Column>(w, `${path}/columns`)
  let next = ''
  const go = async (more: Record<string, string>) => { for await (const l of list<Row>(w, `${path}/rows`, { valueFormat: 'simpleWithArrays', ...more })) {
    await hand(w, ...l.items.map(r => row(d, t, columns, r, `${under} / ${t.name}`)))
    next = l.nextSyncToken ?? next
  } }
  // a mark that is too old is refused: then all rows are asked for
  try { await go(mark ? { syncToken: mark } : {}) } catch (e) { if (!mark || !(e instanceof Refused)) throw e; await go({}) }
  return next
}

function row(d: Doc, t: Table, columns: Column[], r: Row, place: string): Draft {
  const at: Record<string, string> = {}, lines: string[] = []
  for (const c of columns) {
    const v = r.values[c.id], { type } = c.format
    if (/^image/.test(type)) { for (const [n, url] of [v].flat().entries()) if (typeof url === 'string' && away(url)) at[`${r.id}/${c.id}-${n}`] = url } else if (!/^(button|reaction|attachments)$/.test(type)) {
      const text = [v].flat(3).map(x => shown(x, type)).filter(Boolean).join(', ')
      if (text) lines.push(`${c.name}: ${text}`)
    }
  }
  const title = titleOf(r.name || lines[0] || t.name)
  return { id: `${d.id}/${r.id}`, kind: 'note', title, url: r.browserLink, place, created: time(r.createdAt), modified: time(r.updatedAt), parts: [{ text: lines.join('\n') || title }, ...Object.keys(at).map(picture => ({ picture }))], at }
}

function shown(v: unknown, type: string): string {
  if (v === true) return 'yes'
  if (typeof v === 'number') return type === 'percent' ? `${Number((v * 100).toFixed(2))} %` : String(v)
  if (typeof v !== 'string') return ''
  if (type === 'date') return day(v)
  return type === 'dateTime' ? v.replace(/T(\d\d:\d\d).*/, ' $1') : v.trim()
}
