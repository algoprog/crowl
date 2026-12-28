import { type Work, hash, reader } from '../service'
import { Refused, SignedOut, type Web } from '../web'
import { Changed, lenient } from './form'
import { type Attached, DAY, DOCUMENT, PICTURE, attach, hand, some, unique } from './some'

/** Text as Notion keeps it: pieces, each with its marks, such as a link or the person named there. */
type Rich = [string, [string, unknown?][]?][]
interface Block {
  id: string; type: string; alive?: boolean; content?: string[]; properties?: Record<string, Rich>; parent_id?: string; parent_table?: string; space_id?: string; is_template?: boolean
  created_time?: number; last_edited_time?: number; created_by_id?: string; last_edited_by_id?: string; discussions?: string[]; collection_id?: string; view_ids?: string[]
  format?: { collection_pointer?: { id: string }; table_block_column_order?: string[]; transclusion_reference_pointer?: { id: string }; alias_pointer?: { id: string } }
}
interface Collection { id: string; name?: Rich; description?: Rich; schema?: Record<string, { name?: string; type?: string }>; parent_id?: string; alive?: boolean }
interface User { id: string; name?: string; given_name?: string; family_name?: string }
interface Discussion { id: string; comments?: string[]; resolved?: boolean }
interface Comment { id: string; text?: Rich; created_by_id?: string; created_time?: number; alive?: boolean }
type Records = Partial<Record<string, Record<string, unknown>>>
interface Space { id: string; name: string; user: string; pages: string[]; starred: string[] }

interface Seen {
  /** Pages and databases that were read, each with what tells whether it changed. */
  pages: Record<string, string>
  /** Found, and not yet read. */
  todo: string[]
  /** Databases: the rows' own list and a view of it, by the page they are on. */
  bases: Record<string, [string, string]>
  /** The newest change there was, and when every page was last asked for. */
  mark: number
  looked: number
}
type Cursor = Record<string, Seen>
type W = Work<Cursor>

const HOSTS = ['app.notion.com', 'www.notion.so', 'www.notion.com']
/** Files of Notion's own. A picture from anywhere else is not fetched: its owner would learn that the page is read. */
const FILES = /(^|\.)(notion\.(so|com)|notion-static\.com|notionusercontent\.com|amazonaws\.com)$/
const PAGES = new Set(['page', 'collection_view_page', 'collection_view'])

/** Notion's page is at one of these hosts: there is where the sign-in is kept. */
async function home(web: Web): Promise<string> {
  for (const h of HOSTS) if (await web.window.cookie(`https://${h}`, 'token_v2')) return `https://${h}`
  return ''
}
/** Some records come in one box, some in two. */
function unbox<T>(v: unknown): T | null {
  let x = v as { value?: unknown; id?: unknown } | null
  while (x && typeof x === 'object' && !x.id && x.value) x = x.value as typeof x
  return x && typeof x === 'object' && x.id ? x as T : null
}
const records = <T>(r: Records | undefined, table: string) => Object.values(r?.[table] ?? {}).map(v => unbox<T>(v)).filter(v => v !== null)

/** Every workspace of everyone signed in here. */
async function spaces(web: Web, base: string): Promise<Space[]> {
  const a = await web.json<Record<string, Records>>(`${base}/api/v3/getSpaces`, { body: {} })
  return Object.entries(a ?? {}).flatMap(([user, r]) => records<{ id: string; name?: string }>(r, 'space').map(s => {
    // the lists beside the pages: private ones, shared ones, those of teams, and favourites
    const near = [s, ...['space_view', 'team'].flatMap(t => records<{ space_id?: string }>(r, t).filter(v => v.space_id === s.id))] as Record<string, unknown>[]
    const lists = (k: RegExp) => unique(near.flatMap(v => Object.entries(v).flatMap(([n, l]) => (k.test(n) && Array.isArray(l) ? l.filter(x => typeof x === 'string') : []))))
    return { id: s.id, name: s.name || 'Notion', user, pages: lists(/pages$/), starred: lists(/^bookmarked_pages$/) }
  }))
}

export const notionWindow = reader<Cursor>({
  id: 'notion-window', name: 'Notion, without a key', about: 'If you may not make a key: pages and databases of all workspaces, with comments, pictures and files', home: 'https://www.notion.com', colour: '#37352f', version: 1, pause: 700,
  window: { start: 'https://app.notion.com/login', hosts: /^(app|www)\.notion\.(com|so)$/ },
  async who(web) {
    const base = await home(web)
    if (!base) return null
    // signed in, whatever else has changed: then the first reading says what
    const all = await spaces(web, base).catch(e => { if (e instanceof SignedOut) throw e; return [] })
    const names = unique(all.map(s => s.name)), me = unique(all.map(s => s.user)).sort().join(' ') || await web.window.cookie(base, 'notion_user_id') || ''
    return { name: names.length > 3 ? `${names[0]} and ${names.length - 1} more` : names.join(', ') || 'Notion', me }
  },

  async read(all) {
    const { w, tell } = lenient(all, 'Notion'), base = await home(w.web)
    if (!base) throw new SignedOut()
    const mine = await spaces(w.web, base), c: Cursor = w.cursor ?? {}
    if (!mine.length) throw new Changed('Notion', 'workspaces')
    for (const s of mine) if (!w.stopped && (w.wanted(s.name) || w.account.keep.length)) await new Shelf(w, base, s, c).read()
    tell()
    return 'part'
  },
})

/** One workspace. */
class Shelf {
  readonly #w: W
  readonly #base: string
  readonly #s: Space
  readonly #c: Cursor
  readonly #k: Seen
  #lost = false
  readonly #users = new Map<string, string>()
  readonly #bases = new Map<string, Collection>()
  /** Pages met on the way, by name and with what they are in. */
  readonly #above = new Map<string, { title: string; in: string; page?: boolean }>()

  constructor(w: W, base: string, s: Space, c: Cursor) {
    this.#w = w; this.#base = base; this.#s = s; this.#c = c
    this.#k = c[s.id] ??= { pages: {}, todo: [], bases: {}, mark: 0, looked: 0 }
  }

  async #ask<T extends { recordMap?: Records }>(what: string, body: object): Promise<T> {
    const a = await this.#w.web.json<T>(`${this.#base}/api/v3/${what}`, { body, headers: { 'x-notion-active-user-header': this.#s.user, 'x-notion-space-id': this.#s.id } }), r = a?.recordMap
    for (const u of records<User>(r, 'notion_user')) this.#users.set(u.id, u.name || [u.given_name, u.family_name].filter(Boolean).join(' '))
    for (const b of records<Collection>(r, 'collection')) { this.#bases.set(b.id, b); this.#above.set(b.id, { title: this.#rich(b.name), in: b.parent_id ?? '' }) }
    for (const b of records<{ id: string; name?: string }>(r, 'team')) this.#above.set(b.id, { title: b.name ?? '', in: '' })
    for (const b of records<Block>(r, 'block')) this.#above.set(b.id, { title: b.type === 'page' ? this.#rich(b.properties?.title) : '', in: b.parent_id ?? '', page: PAGES.has(b.type) })
    return a
  }
  /** Records by their ids. What is gone, or not for this user, is missing. */
  async #get<T>(table: string, ids: string[]): Promise<T[]> {
    const got: T[] = []
    for (const part of some(ids, 100)) {
      if (this.#w.stopped) break
      const a = await this.#ask('syncRecordValuesMain', { requests: part.map(id => ({ pointer: { table, id, spaceId: this.#s.id }, version: -1 })) })
      if (!a?.recordMap && !this.#lost) { this.#lost = true; this.#w.warn(`Some pages of ${this.#s.name} are not whole: Notion answered in a form Crowler does not know (records).`) }
      got.push(...records<T>(a?.recordMap, table))
    }
    return got
  }
  async #search(field: string, direction: string): Promise<{ id: string; block: Block | null }[]> {
    const a = await this.#ask<{ results?: { id?: string }[]; recordMap?: Records }>('search', {
      type: 'BlocksInSpace', query: '', spaceId: this.#s.id, limit: 100, source: 'quick_find', sort: { field, direction },
      filters: { isDeletedOnly: false, excludeTemplates: true, navigableBlockContentOnly: true, requireEditPermissions: false, includePublicPagesWithoutExplicitAccess: false, ancestors: [], createdBy: [], editedBy: [], lastEditedTime: {}, createdTime: {}, inTeams: [], excludeSurrogateCollections: false, excludedParentCollectionIds: [] },
    })
    if (!Array.isArray(a?.results)) throw new Changed('Notion', 'search')
    return a.results.flatMap(r => (r.id ? [{ id: r.id, block: unbox<Block>(a.recordMap?.block?.[r.id]) }] : []))
  }

  async read(): Promise<void> {
    const w = this.#w, k = this.#k, now = Date.now(), first = !k.looked
    // what was changed last comes first
    const news = await this.#search('lastEdited', 'desc'), edited = (n: typeof news[number]) => n.block?.last_edited_time ?? now
    const fresh = news.filter(n => !(n.id in k.pages) || (n.block ? this.#mark(n.block) !== k.pages[n.id] : edited(n) > k.mark))
    const todo = new Set([...fresh.map(n => n.id), ...k.todo])
    if (first) {
      // Notion has no list of all pages. They are found from where each branch begins, and from several ends of the search.
      const more = [...news, ...await this.#search('created', 'asc'), ...await this.#search('lastEdited', 'asc')]
      for (const id of [...this.#s.pages, ...more.flatMap(n => [n.id, this.#top(n.id)])]) if (!(id in k.pages)) todo.add(id)
    } else if (now - k.looked > DAY || (news.length >= 100 && news.every(n => edited(n) > k.mark))) {
      try { for (const id of await this.#check()) todo.add(id) } catch (e) { if (!(e instanceof Refused || e instanceof Changed)) throw e; w.warn(`Notion did not say which pages of ${this.#s.name} are gone.`) }
    }
    if (w.stopped) return
    k.todo = [...todo]
    k.mark = Math.max(k.mark, ...news.map(n => n.block?.last_edited_time ?? 0))
    await w.keep(this.#c)

    let bad = 0, done = 0, why: Refused | undefined
    for (const id of todo) {
      if (w.stopped) return
      w.progress(done++, todo.size)
      try { for (const x of await this.#page(id)) if (!(x in k.pages)) todo.add(x) } catch (e) {
        if (!(e instanceof Refused)) throw e
        why = e
        if (++bad >= 5 && bad === done) throw e
        // it is tried again once it changes
        const b = news.find(n => n.id === id)?.block
        if (b && e.status < 500) k.pages[id] = this.#mark(b)
      }
      if (w.stopped) return
      todo.delete(id)
      if (done % 25 === 0) { k.todo = [...todo]; await w.keep(this.#c) }
    }
    if (why && bad > 0) w.warn(`${bad} pages of ${this.#s.name} could not be read: ${why.message}`)
    k.todo = []
    if (first) k.looked = now
    await w.keep(this.#c)
  }

  #mark(b: Block): string { return `${b.last_edited_time ?? 0} ${b.discussions?.length ?? 0}${this.#s.starred.includes(b.id) ? ' *' : ''}` }
  /** The first page of the branch this one is on, as far as it is known. */
  #top(id: string): string { let top = id; for (let at = this.#above.get(id)?.in, n = 0; at && n < 50; at = this.#above.get(at)?.in, n++) if (this.#above.get(at)?.page) top = at; return top }
  #path(id: string): string[] { const up: string[] = []; for (let at = this.#above.get(this.#above.get(id)?.in ?? ''), n = 0; at && n < 50; at = this.#above.get(at.in), n++) if (at.title && at.title !== up[0]) up.unshift(at.title); return up }

  /** Asks for every known page whether it changed, or is gone; and every database for new rows. */
  async #check(): Promise<string[]> {
    const k = this.#k, w = this.#w, ids = Object.keys(k.pages), now = Date.now()
    const there = new Map((await this.#get<Block>('block', ids)).map(b => [b.id, b])), news: string[] = []
    if (w.stopped) return []
    // when nothing at all comes back, it is the answer that is wrong and not the pages
    if (ids.length > 5 && !there.size) throw new Changed('Notion', 'pages')
    await this.#gone(ids.filter(id => (there.get(id)?.alive ?? false) === false))
    for (const [id, b] of there) if (id in k.pages && this.#mark(b) !== k.pages[id]) news.push(id)
    for (const [id, [base, view]] of Object.entries(k.bases)) if (id in k.pages && !news.includes(id) && !w.stopped) news.push(...await this.#rows(base, view).catch(e => { if (e instanceof Refused) return []; throw e }))
    if (!w.stopped) k.looked = now
    return news
  }
  async #gone(ids: string[]): Promise<void> {
    if (!ids.length) return
    const files = await this.#w.known(ids.flatMap(id => Array.from({ length: 30 }, (_, n) => `file:${id}.${n}`)))
    for (const id of ids) { delete this.#k.pages[id]; delete this.#k.bases[id] }
    await this.#w.gone(...ids, ...files.keys())
  }

  /** Reads one page and hands it in. Gives the pages found on it. */
  async #page(id: string): Promise<string[]> {
    const blocks = new Map<string, Block>(), talks = new Map<string, Discussion>(), said = new Map<string, Comment>()
    let cursor: { stack: unknown[] } = { stack: [] }
    for (let n = 0; n < 200; n++) {
      const a: { cursor?: { stack?: unknown[] }; recordMap?: Records } = await this.#ask('loadPageChunk', { page: { id, spaceId: this.#s.id }, limit: 100, cursor, chunkNumber: n, verticalColumns: false })
      if (!a?.recordMap) throw new Changed('Notion', 'a page')
      for (const b of records<Block>(a.recordMap, 'block')) blocks.set(b.id, b)
      for (const d of records<Discussion>(a.recordMap, 'discussion')) talks.set(d.id, d)
      for (const m of records<Comment>(a.recordMap, 'comment')) said.set(m.id, m)
      if (!a.cursor?.stack?.length || this.#w.stopped) break
      cursor = { stack: a.cursor.stack }
    }
    const page = blocks.get(id)
    if (!page || page.alive === false) { await this.#gone([id]); return [] }

    // what is folded away does not come by itself
    const inside = (b: Block | undefined): string[] => (!b || (b.id !== id && PAGES.has(b.type)) ? [] : [...b.content ?? [], ...[b.format?.transclusion_reference_pointer?.id ?? ''].filter(Boolean)].flatMap(x => [x, ...inside(blocks.get(x))]))
    let on = unique(inside(page))
    for (let n = 0, not = ['']; n < 20 && not.length && !this.#w.stopped; n++) {
      not = on.filter(x => !blocks.has(x))
      const got = not.length ? await this.#get<Block>('block', not) : []
      for (const b of got) blocks.set(b.id, b)
      if (!got.length) break
      on = unique(inside(page))
    }
    const here = [page, ...on.flatMap(x => blocks.get(x) ?? [])].filter(b => b.alive !== false), open = unique(here.flatMap(b => b.discussions ?? []))
    for (const d of await this.#get<Discussion>('discussion', open.filter(x => !talks.has(x)))) talks.set(d.id, d)
    const all = unique(open.flatMap(d => talks.get(d)?.comments ?? []))
    for (const m of await this.#get<Comment>('comment', all.filter(x => !said.has(x)))) said.set(m.id, m)
    await this.#meet(blocks, [...here.flatMap(b => [...b === page ? [b.created_by_id, b.last_edited_by_id] : [], ...Object.values(b.properties ?? {}).flatMap(named)]), ...all.flatMap(m => [said.get(m)?.created_by_id, ...named(said.get(m)?.text)])])
    if (this.#w.stopped) return []

    const found = here.filter(b => b !== page && b.type === 'page').map(b => b.id)
    const lines = this.#lines(page, blocks), comments = all.flatMap(m => said.get(m) ?? []).filter(m => m.alive !== false && m.text)
    for (const b of here) {
      const base = b.collection_id ?? b.format?.collection_pointer?.id, view = b.view_ids?.[0]
      if (!/^collection_view/.test(b.type) || !base || !view) continue
      this.#k.bases[b.id] = [base, view]
      found.push(...await this.#rows(base, view))
      if (b === page) lines.unshift(...this.#columns(base))
      else await this.#put(b, this.#columns(base), [], [])
    }
    await this.#put(page, [lines.join('\n'), comments.length ? `Comments:\n${comments.map(m => `${this.#who(m.created_by_id)}: ${this.#rich(m.text)}`).join('\n')}` : ''], files(here), comments.map(m => this.#who(m.created_by_id)))
    return found
  }

  /** The rows of a database. A row with nothing on its page is handed in at once; the others are named, to be read. */
  async #rows(base: string, view: string): Promise<string[]> {
    const spaceId = this.#s.id, limit = 1000
    const a = await this.#ask<{ allBlockIds?: string[]; result?: { reducerResults?: { collection_group_results?: { blockIds?: string[] } }; blockIds?: string[] }; recordMap?: Records }>('queryCollection', {
      source: { type: 'collection', id: base, spaceId }, collection: { id: base, spaceId }, collectionView: { id: view, spaceId },
      loader: { type: 'reducer', reducers: { collection_group_results: { type: 'results', limit } }, sort: [], searchQuery: '', userTimeZone: Intl.DateTimeFormat().resolvedOptions().timeZone },
    })
    const ids = unique([...a?.result?.reducerResults?.collection_group_results?.blockIds ?? a?.result?.blockIds ?? [], ...a?.allBlockIds ?? []])
    if (!ids.length && !a?.result) throw new Changed('Notion', 'a database')
    const rows = new Map(records<Block>(a.recordMap, 'block').map(b => [b.id, b]))
    for (const b of await this.#get<Block>('block', ids.filter(id => !rows.has(id)))) rows.set(b.id, b)
    const news = ids.flatMap(id => rows.get(id) ?? []).filter(b => b.alive !== false && !b.is_template && this.#k.pages[b.id] !== this.#mark(b))
    const small = news.filter(b => !b.content?.length && !b.discussions?.length)
    await this.#meet(rows, small.flatMap(b => [b.created_by_id, b.last_edited_by_id, ...Object.values(b.properties ?? {}).flatMap(named)]))
    for (const b of small) if (!this.#w.stopped) await this.#put(b, [], files([b]), [])
    return news.filter(b => !small.includes(b)).map(b => b.id)
  }
  #columns(id: string): string[] { const b = this.#bases.get(id), names = Object.values(b?.schema ?? {}).map(p => p.name).filter(Boolean); return [this.#rich(b?.description), names.length ? `Columns: ${names.join(', ')}` : ''].filter(Boolean) }

  async #put(page: Block, text: string[], at: File[], also: string[]): Promise<void> {
    const w = this.#w, up = this.#path(page.id), base = page.collection_id ?? page.format?.collection_pointer?.id, title = this.#rich(page.properties?.title) || (base && this.#rich(this.#bases.get(base)?.name)) || 'Untitled'
    const done = () => { this.#k.pages[page.id] = this.#mark(page) }
    if (page.is_template || (page.last_edited_time ?? w.since) < w.since || !w.wanted(this.#s.name, ...up, title)) { done(); return }
    const url = `https://app.notion.com/${page.id.replaceAll('-', '')}`, attached: Attached[] = [], all = at.filter(f => PICTURE.test(f.name) || DOCUMENT.test(f.name)).slice(0, 30)
    if (all.length) {
      const signed = await this.#ask<{ signedUrls?: (string | null)[]; recordMap?: Records }>('getSignedFileUrls', { urls: all.map(f => ({ permissionRecord: { table: 'block', id: f.on, spaceId: this.#s.id }, url: f.url })) }).catch(e => { if (e instanceof Refused) return null; throw e })
      for (const [n, f] of all.entries()) { const u = URL.parse(signed?.signedUrls?.[n] ?? ''); if (u?.protocol === 'https:' && FILES.test(u.host)) attached.push({ id: `${page.id}.${n}`, name: f.name, url: u.href, words: f.words || f.name, open: url }) }
    }
    const props = this.#props(page), names = at.map(f => f.name).filter(n => !PICTURE.test(n)), people = unique([this.#who(page.created_by_id), this.#who(page.last_edited_by_id), ...props.people, ...also])
    const parts = [props.lines.join('\n'), ...text, names.length ? `Files: ${names.join(', ')}` : ''].filter(Boolean).join('\n\n')
    await hand(w, ...attach({
      id: page.id, kind: 'note', title, url, place: [this.#s.name, ...up].join(' / '), author: people[0] ?? '', people, created: page.created_time, modified: page.last_edited_time,
      starred: this.#s.starred.includes(page.id), version: hash(title, up, parts, this.#mark(page)), parts: [{ text: parts || title }],
    }, attached))
    done()
  }

  #who(id: string | undefined): string { return this.#users.get(id ?? '') ?? '' }
  /** The names of people and pages that are mentioned, where they did not come along. */
  async #meet(blocks: Map<string, Block>, ids: (string | undefined)[]): Promise<void> {
    const not = unique(ids).filter(id => !this.#users.has(id) && !this.#above.has(id) && !blocks.has(id) && id !== this.#s.id)
    if (!not.length) return
    await this.#get('notion_user', not)
    for (const id of not) if (!this.#users.has(id)) this.#users.set(id, '')
  }
  #rich(v: Rich | undefined): string {
    return (Array.isArray(v) ? v : []).map(([s, marks]) => {
      for (const [kind, x] of marks ?? []) {
        if (kind === 'u') return `@${this.#who(x as string) || 'someone'}`
        if (kind === 'p') return this.#above.get(x as string)?.title || 'a page'
        if (kind === 'e') return String(x)
        if (kind === 'd') { const d = x as { start_date?: string; start_time?: string; end_date?: string; end_time?: string }; return [[d?.start_date, d?.start_time], [d?.end_date, d?.end_time]].map(t => t.filter(Boolean).join(' ')).filter(Boolean).join(' to ') }
      }
      return s === '‣' || s === '⁍' ? '' : s
    }).join('').trim()
  }

  /** What a row says in its columns. What Notion works out itself is not kept with the row. */
  #props(page: Block): { lines: string[]; people: string[] } {
    const schema = page.parent_table === 'collection' ? this.#bases.get(page.parent_id ?? '')?.schema : undefined, people: string[] = [], lines: string[] = []
    for (const [id, p] of Object.entries(schema ?? {})) {
      const v = page.properties?.[id]
      if (!v || p.type === 'title') continue
      if (p.type === 'person') people.push(...named(v).map(x => this.#who(x)))
      const said = p.type === 'checkbox' ? (v[0]?.[0] === 'Yes' ? 'yes' : 'no') : this.#rich(v).replace(/^@/, p.type === 'person' ? '' : '@')
      if (said) lines.push(`${p.name ?? 'Column'}: ${said}`)
    }
    return { lines, people }
  }

  /** The text of a page, a line for each block, indented as it is there. */
  #lines(page: Block, blocks: Map<string, Block>): string[] {
    const out: string[] = []
    const go = (ids: string[], deep: string) => {
      let n = 0
      for (const id of ids) {
        const b = blocks.get(id)
        if (!b || b.alive === false || out.length > 20_000) continue
        n = b.type === 'numbered_list' ? n + 1 : 0
        const p = b.properties ?? {}, t = this.#rich(p.title), base = b.collection_id ?? b.format?.collection_pointer?.id
        const line = b.type === 'table_row' ? (blocks.get(b.parent_id ?? '')?.format?.table_block_column_order ?? Object.keys(p)).map(c => this.#rich(p[c])).join('\t')
          : /^collection_view/.test(b.type) ? this.#rich(this.#bases.get(base ?? '')?.name)
          : b.type === 'alias' ? this.#above.get(b.format?.alias_pointer?.id ?? '')?.title ?? ''
          : [`${{ header: '# ', sub_header: '## ', sub_sub_header: '### ', header_4: '#### ', bulleted_list: '- ', numbered_list: `${n}. `, to_do: p.checked?.[0]?.[0] === 'Yes' ? '[x] ' : '[ ] ', quote: '> ' }[b.type] ?? ''}${t}`, b.type === 'bookmark' ? this.#rich(p.description) : '', b.type === 'bookmark' ? this.#rich(p.link) : '', this.#rich(p.caption)].filter(s => s.trim()).join('\n')
        if (line.trim()) out.push(deep + line.replaceAll('\n', `\n${deep}`))
        if (!PAGES.has(b.type)) go([...b.content ?? [], ...blocks.get(b.format?.transclusion_reference_pointer?.id ?? '')?.content ?? []], /^(column|column_list|table|transclusion_\w+|tab)$/.test(b.type) ? deep : `${deep}  `)
      }
    }
    go(page.content ?? [], '')
    return out
  }
}

/** The people and pages a text names. */
const named = (v: Rich | undefined): string[] => (Array.isArray(v) ? v : []).flatMap(([, marks]) => (marks ?? []).flatMap(([kind, x]) => (kind === 'u' ? [String(x)] : [])))

interface File { on: string; name: string; url: string; words: string }
/** Files kept at Notion: in blocks of their own, and in the columns of a row. */
function files(blocks: Block[]): File[] {
  const own = (url: string) => { if (url.startsWith('attachment:')) return true; const u = URL.parse(url); return u?.protocol === 'https:' && FILES.test(u.host) }
  const name = (url: string) => decodeURIComponent(/([^/:?]+)(\?.*)?$/.exec(url)?.[1] ?? '')
  return blocks.flatMap(b => {
    const p = b.properties ?? {}, url = p.source?.[0]?.[0] ?? '', words = (r?: Rich) => (r ?? []).map(x => x[0]).join('')
    // a picture often has no name, or one without an ending
    const block = /^(image|pdf|file)$/.test(b.type) && own(url) ? [{ on: b.id, url, words: words(p.caption), name: [words(p.title), name(url)].find(n => PICTURE.test(n) || DOCUMENT.test(n)) ?? (b.type === 'image' ? 'image.png' : b.type === 'pdf' ? 'document.pdf' : words(p.title) || name(url)) }] : []
    const cells = b.type === 'page' ? Object.values(p).flatMap(v => (Array.isArray(v) ? v : []).flatMap(([s, marks]) => (marks ?? []).flatMap(([kind, x]) => (kind === 'a' && typeof x === 'string' && own(x) && (PICTURE.test(s) || DOCUMENT.test(s)) ? [{ on: b.id, url: x, words: '', name: s }] : [])))) : []
    return [...block, ...cells]
  })
}
