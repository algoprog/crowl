import { type Work, hash, reader, time, unescape } from '../service'
import { Later, Refused, type Req, type Web } from '../web'
import { Changed, lenient } from './form'
import { type Attached, DAY, DOCUMENT, type Files, HOUR, PICTURE, attach, away, day, hand, handWith, some, still, unique, without } from './some'

interface Rich { plain_text: string }
interface Person { id: string; name?: string | null }
/** What something is in. The name of its type is also that of the field with the number. */
type Up = { type: string } & Record<string, unknown>
/** What a row says in one column. The name of its type is also that of the field with the value. */
type Value = { type: string } & Record<string, unknown>
interface Hosted { name?: string; file?: { url: string }; external?: { url: string } }
/** A page, a row (which is a page in a table), or a table: Notion calls that a data source. */
interface Thing {
  object: string; id: string; url?: string; in_trash?: boolean; created_time: string; last_edited_time: string; created_by?: Person; last_edited_by?: Person
  parent: Up; properties: Record<string, Value>
  /** Only tables and databases have these. */
  title?: Rich[]; description?: Rich[]; database_parent?: Up
}
interface List<T> { results: T[]; has_more: boolean; next_cursor: string | null; request_status?: { type: string } }
interface Markdown { markdown: string; truncated: boolean; unknown_block_ids: string[] }
interface Comment { id: string; created_time: string; last_edited_time: string; created_by: Person; rich_text: Rich[]; display_name?: { type: string; resolved_name: string | null }; attachments?: { category: string; file: { url: string } }[] }
interface Self { id: string; bot?: { owner?: { user?: Person }; workspace_name?: string | null; workspace_id?: string } }

interface Cursor {
  /** Everything met so far: its title, and what it is in. This gives the place of a page, and says what to ask for when all is gone through. */
  tree: Record<string, [title: string, up: string]>
  /** When a row of each table last changed, and when the table was last asked. */
  tables: Record<string, [changed: number, asked: number]>
  /** The names of people, as far as Notion tells them. */
  people: Record<string, string>
  files: Files
  /** Found, and not yet read. */
  todo: string[]
  /** Up to when changes are known, and when all was last gone through. */
  seen: number
  whole: number
}
type W = Work<Cursor>

const API = 'https://api.notion.com/v1'
const signIn = (web: Web, key: string) => web.sign(/^api\.notion\.com$/, { authorization: `Bearer ${key}`, 'notion-version': '2026-12-01' })
const self = (web: Web) => web.json<Self>(`${API}/users/me`)

export const notion = reader<Cursor>({
  // most plans allow 180 questions a minute, and one workspace shares them with other programs: this is about 90
  id: 'notion', name: 'Notion', about: 'Pages and databases of a workspace, with comments, pictures and files', home: 'https://www.notion.com', colour: '#37352f', version: 1, pause: 650,
  key: {
    steps: [
      'Open the page below, press “New token” and name it Crowler. A token is for one workspace: choose the one you want to search, and add this account once more for another.',
      'Under capabilities choose “Notion API” and nothing else, and let it expire after 1 year.',
      'Press “Create token”, copy it, as it is shown only once, and paste it here. Crowler only reads with it.',
      'If you are not allowed to make a token, choose “Notion, without a key” instead.',
    ],
    link: 'https://www.notion.so/developers/tokens', label: 'Token',
  },
  async who(web, key) {
    signIn(web, key)
    const me = await self(web).catch(e => { throw e instanceof Refused && e.status === 403 ? new Error('This token may not read pages. Make one with the capability “Notion API”.') : e }), own = me.bot?.owner?.user
    return { name: me.bot?.workspace_name || (own?.name ? `${own.name} on Notion` : 'Notion'), me: `${me.bot?.workspace_id ?? ''} ${own?.id ?? me.id}`.trim() }
  },

  async read(all) {
    signIn(all.web, all.key)
    const { w, tell } = lenient(all, 'Notion'), me = await self(w.web), own = me.bot?.owner?.user
    const c: Cursor = w.cursor ?? { tree: {}, tables: {}, people: {}, files: {}, todo: [], seen: 0, whole: 0 }
    if (own?.name) c.people[own.id] = own.name
    const done = await new Shelf(w, c, me.bot?.workspace_name || 'Notion').read()
    tell()
    return done
  },
})

/** Changes show up in Notion's lists with some delay. */
const LATE = 2 * HOUR
const FRESH = 14 * DAY
/** So many pages that no list named are asked for one by one, each time all is gone through. */
const ONE_BY_ONE = 500

/** What Notion gives, told apart by the page's own time and what it is in. Notion keeps times to the minute. */
const mark = (t: Thing) => `${t.last_edited_time} ${String(t.parent[t.parent.type]).slice(0, 8)} `
const edited = (t: Thing) => time(t.last_edited_time) ?? 0
const rich = (r: unknown) => (Array.isArray(r) ? r as Rich[] : []).map(x => x.plain_text).join('').trim()
const titled = (t: Thing) => rich(t.title ?? Object.values(t.properties ?? {}).find(p => p.type === 'title')?.title).replace(/\s+/g, ' ')
/** The part of a page's version that says which comments it had. */
const talk = (all: Comment[]) => hash(all.map(m => [m.id, m.last_edited_time]))

/** One workspace. */
class Shelf {
  readonly #w: W
  readonly #c: Cursor
  readonly #space: string
  /** What Notion listed this time, and of that what was looked at already. */
  readonly #met = new Map<string, Thing>()
  readonly #judged = new Set<string>()
  readonly #out = new Set<string>()
  /** Whether a number is that of a page, a table, a database or a block, as it was named where it was met. */
  readonly #kinds = new Map<string, string>()
  #failed = 0
  #mute = false

  constructor(w: W, c: Cursor, space: string) { this.#w = w; this.#c = c; this.#space = space }

  async #ask<T>(path: string, r: Req): Promise<T | null> {
    // Notion's own word for "too much to do just now": it is not the fault of a page
    try { return await this.#w.web.json<T | null>(`${API}${path}`, r) } catch (e) { throw e instanceof Refused && e.status === 529 ? new Later('Notion is very busy just now. Crowler goes on later.') : e }
  }
  /** Asks for one thing. Null when it is not there, or not for this user. */
  #get<T>(path: string, allow = [404]): Promise<T | null> { return this.#ask<T>(path, { allow }) }
  /** Goes through a list: asked for with a body, or without. */
  async* #list<T>(path: string, body?: object): AsyncGenerator<List<T>> {
    for (let next: string | null = null, n = 0; n < 2000 && !this.#w.stopped; n++) {
      const a: List<T> | null = await this.#ask<List<T>>(`${path}${!body && next ? `&start_cursor=${next}` : ''}`, body ? { body: { ...body, page_size: 100, ...(next ? { start_cursor: next } : {}) } } : {})
      if (!Array.isArray(a?.results)) throw new Changed('Notion', 'a list')
      yield a
      if (!a.has_more || !a.next_cursor) return
      next = a.next_cursor
    }
  }

  async read(): Promise<'whole' | 'part'> {
    const w = this.#w, c = this.#c, now = Date.now(), whole = now - c.whole > DAY, from = whole ? 0 : c.seen - LATE
    await this.#search(from)
    await this.#bin(from)
    // a table where something happens is asked each time, the others when all is gone through
    const busy = Object.entries(c.tables).filter(([, [changed]]) => now - changed < FRESH).sort((a, b) => b[1][0] - a[1][0]).slice(0, 60)
    for (const [id] of whole ? Object.entries(c.tables) : busy) if (!w.stopped) await this.#rows(id, from)
    if (whole) await this.#missing(now)
    if (w.stopped) return 'part'

    const todo = new Set([...await this.#judge(whole), ...c.todo])
    let bad = 0, done = 0, why: Refused | undefined
    try {
      for (;;) {
        for (const id of todo) {
          if (w.stopped) return 'part'
          w.progress(done, done + todo.size)
          done++
          try { for (const x of await this.#page(id)) todo.add(x) } catch (e) {
            if (!(e instanceof Refused)) throw e
            why = e
            if (++bad >= 5 && bad === done) throw e
            // it is tried again when all is gone through
            await still(w, c.files, id)
          }
          if (w.stopped) return 'part'
          todo.delete(id)
          // with very many pages this is much to write, so less often then
          if (done % Math.max(25, todo.size >> 6) === 0) { c.todo = [...todo]; await w.keep(c) }
        }
        if (w.stopped) return 'part'
        // tables that only a page led to
        const more = Object.keys(c.tables).filter(id => !c.tables[id]![1])
        if (!more.length) break
        for (const id of more) if (!w.stopped) await this.#rows(id, 0)
        for (const id of await this.#judge(false)) todo.add(id)
      }
      c.seen = now
      if (whole) c.whole = now
    } finally {
      // what is still to be read may be named by no list, so it is kept also when Notion ends this early
      c.todo = [...todo]
      await w.keep(c)
    }
    if (why) w.warn(bad === 1 ? `A page in Notion could not be read: ${why.message}` : `${bad} pages in Notion could not be read: ${why.message}`)
    if (this.#failed) w.warn(this.#failed === 1 ? 'The rows of a database in Notion could not be listed.' : `The rows of ${this.#failed} databases in Notion could not be listed.`)
    // where nothing at all was listed, it is the list that is wrong and not the pages
    return whole && !this.#failed && this.#met.size ? 'whole' : 'part'
  }

  // ---- what there is

  /** Pages and tables, those that changed last first: all that Notion lists, or those since then. */
  async #search(from: number): Promise<void> {
    for (const direction of ['descending', 'ascending']) {
      let cut = false
      for await (const a of this.#list<Thing>('/search', { sort: { timestamp: 'last_edited_time', direction } })) {
        this.#meet(a.results)
        cut ||= a.request_status?.type === 'incomplete'
        if (a.results.length && a.results.every(t => edited(t) < from)) return
      }
      // a list that is too long is cut off: then the other end of it is read too
      if (!cut) return
    }
  }

  /** The rows of a table that changed since then. Notion names ten thousand at most, so for more it is asked again, for those made before the last of them. */
  async #rows(id: string, from: number): Promise<void> {
    const table = this.#c.tables[id]!, now = Date.now()
    if (!table[1]) from = 0
    try {
      for (let before = ''; ;) {
        let last = '', cut = false
        const and = [...(from ? [{ timestamp: 'last_edited_time', last_edited_time: { on_or_after: new Date(from).toISOString() } }] : []), ...(before ? [{ timestamp: 'created_time', created_time: { on_or_before: before } }] : [])]
        for await (const a of this.#list<Thing>(`/data_sources/${id}/query`, { sorts: [{ timestamp: 'created_time', direction: 'descending' }], archive_status: 'all', ...(and.length ? { filter: { and } } : {}) })) {
          this.#meet(a.results)
          for (const r of a.results) { table[0] = Math.max(table[0], edited(r)); last = r.created_time ?? last }
          cut ||= a.request_status?.type === 'incomplete'
        }
        if (!cut || !last || last === before) break
        before = last
      }
    } catch (e) {
      if (!(e instanceof Refused)) throw e
      if (e.status === 404) await this.#gone(id)
      else this.#failed++
    }
    table[1] = now
  }

  /** What was put in the bin, and with it what is inside. */
  async #bin(from: number): Promise<void> {
    const w = this.#w, c = this.#c, ids: string[] = []
    try {
      let n = 0
      for await (const a of this.#list<Thing>('/search', { filter: { in_trash: true }, sort: { timestamp: 'last_edited_time', direction: 'descending' } })) {
        ids.push(...a.results.map(t => t.id).filter(id => !this.#met.has(id)))
        if (++n >= 5 || a.results.every(t => edited(t) < from)) break
      }
    } catch (e) { if (!(e instanceof Refused)) throw e; return }
    const there = ids.filter(id => id in c.tree)
    if (!there.length || w.stopped) return
    const bin = new Set(there)
    await this.#gone(...there, ...Object.keys(c.tree).filter(id => !this.#met.has(id) && this.#above(id).some(x => bin.has(x))))
  }
  /** The numbers of what something is in, the nearest first. */
  #above(id: string): string[] {
    const up: string[] = []
    for (let at = this.#c.tree[id]?.[1]; at && at !== id && !up.includes(at); at = this.#c.tree[at]?.[1]) up.push(at)
    return up
  }

  /** What is kept, but was in no list this time: Notion is asked whether it is still there. */
  async #missing(now: number): Promise<void> {
    const w = this.#w, c = this.#c, all: string[] = []
    for (const ids of some(Object.keys(c.tree).filter(id => !this.#met.has(id)), 500)) all.push(...(await w.known(ids)).keys())
    // what is gone takes with it what is inside, so what is on top is asked for first
    const up = new Map(all.map(id => [id, this.#above(id)]))
    all.sort((a, b) => up.get(a)!.length - up.get(b)!.length)
    // when there are very many, others have their turn each day
    const at = all.length > ONE_BY_ONE ? Math.floor(now / DAY) * ONE_BY_ONE % all.length : 0, turn = [...all.slice(at), ...all.slice(0, at)]
    for (const id of turn.splice(0, ONE_BY_ONE)) {
      if (w.stopped) return
      if (up.get(id)!.some(x => this.#out.has(x))) { await this.#gone(id); continue }
      try {
        const t = await this.#get<Thing>(`/${id in c.tables ? 'data_sources' : 'pages'}/${id}`)
        if (!t || t.in_trash) await this.#gone(id)
        else this.#meet([t])
      } catch (e) { if (!(e instanceof Refused)) throw e; await still(w, c.files, id) }
    }
    await still(w, c.files, ...turn)
  }

  #meet(all: Thing[]): void {
    for (const t of all) {
      if (!t.parent || !t.last_edited_time || t.in_trash) continue
      const up = this.#up(t.database_parent ?? t.parent)
      // the page that shows it says better where it is than the block it lies in
      this.#c.tree[t.id] = [titled(t), t.parent.type === 'block_id' && this.#c.tree[t.id]?.[1] || up]
      if (t.object === 'data_source') this.#c.tables[t.id] ??= [edited(t), 0]
      this.#met.set(t.id, t)
    }
  }
  #up(p: Up | undefined): string {
    const id = p?.[p.type]
    if (typeof id !== 'string' || p?.type === 'agent_id') return ''
    this.#kinds.set(id, p!.type)
    return id
  }
  async #gone(...ids: string[]): Promise<void> {
    await without(this.#w as Work, this.#c.files, ...ids)
    for (const id of ids) { delete this.#c.tree[id]; delete this.#c.tables[id]; this.#out.add(id) }
  }

  /** The titles of what something is in, the first at the top. */
  async #path(id: string): Promise<string[]> {
    const tree = this.#c.tree, up: string[] = [], been = new Set([id])
    for (let at = tree[id]?.[1] ?? ''; at && !been.has(at);) {
      been.add(at)
      if (!tree[at]) {
        const kind = ({ data_source_id: 'data_sources', database_id: 'databases', block_id: 'blocks' } as Record<string, string>)[this.#kinds.get(at) ?? ''] ?? 'pages', t = await this.#get<Thing>(`/${kind}/${at}`, [400, 403, 404])
        tree[at] = t ? [titled(t), this.#up(t.database_parent ?? t.parent)] : ['', '']
      }
      const [title, next] = tree[at]!
      if (title && title !== up[0]) up.unshift(title)
      at = next
    }
    return up
  }
  async #wants(t: Thing): Promise<boolean> {
    const { keep, skip } = this.#w.account
    if (edited(t) < this.#w.since) return false
    return !keep.length && !skip.length ? true : this.#w.wanted(this.#space, ...await this.#path(t.id), titled(t))
  }

  /** Names what did not change, hands in the tables, and gives the pages to be read, those that changed last first. */
  async #judge(whole: boolean): Promise<string[]> {
    const w = this.#w, news: Thing[] = [], quiet: [Thing, string][] = []
    for (const all of some([...this.#met.values()].filter(t => !this.#judged.has(t.id)), 500)) {
      const had = await w.known(all.map(t => t.id)), same: string[] = []
      for (const t of all) {
        if (w.stopped) return []
        this.#judged.add(t.id)
        if (!(await this.#wants(t))) continue
        const version = had.get(t.id)
        if (t.object === 'data_source') await this.#table(t)
        else if (!version?.startsWith(mark(t))) news.push(t)
        else { same.push(t.id); quiet.push([t, version]) }
      }
      await still(w as Work, this.#c.files, ...same)
    }
    // a comment alone may not count as a change of its page
    if (whole) for (const [t, version] of quiet.filter(([t]) => Date.now() - edited(t) < FRESH).sort((a, b) => edited(b[0]) - edited(a[0])).slice(0, 200)) {
      if (w.stopped) return []
      if (!version.endsWith(talk(await this.#comments(t.id)))) news.push(t)
    }
    return news.sort((a, b) => edited(b) - edited(a)).map(t => t.id)
  }

  // ---- what they say

  async #table(t: Thing): Promise<void> {
    const text = [rich(t.description), `Columns: ${Object.keys(t.properties).join(', ')}`].filter(Boolean).join('\n'), title = titled(t) || 'Untitled', who = this.#who(t.created_by)
    await hand(this.#w as Work, {
      id: t.id, kind: 'note', title, url: t.url ?? `https://app.notion.com/${String(t.parent.database_id ?? t.id).replaceAll('-', '')}`, place: [this.#space, ...await this.#path(t.id)].join(' / '), author: who, people: unique([who]),
      created: time(t.created_time), modified: time(t.last_edited_time), version: hash(title, text, mark(t)), parts: [{ text }],
    })
  }

  /** Reads one page and hands it in. Gives the pages found on it that no list named. */
  async #page(id: string): Promise<string[]> {
    const w = this.#w, c = this.#c, now = Date.now()
    let t = this.#met.get(id) ?? null
    // of a row the lists tell only the title
    if (!t || t.parent.type === 'data_source_id') t = await this.#get<Thing>(`/pages/${id}`)
    if (!t || t.in_trash) { await this.#gone(id); return [] }
    this.#meet([t])
    this.#judged.add(id)
    if (!(await this.#wants(t))) return []
    const first = await this.#markdown(id)
    if (first === null) { await this.#gone(id); return [] }

    const texts: string[] = [], shown: Shown[] = [], blocks: string[] = [], found: string[] = [], folders = [{ id, title: '' }]
    for (const f of folders) {
      // a folder is no page of its own: what is in it is told with the page it is on
      const text = f.id === id ? first : await this.#markdown(f.id)
      if (text === null || w.stopped) continue
      const s = said(text, url => (/^user:/.test(url) ? c.people[idOf(url)] : c.tree[idOf(url)]?.[0]) ?? '')
      texts.push([f.title, s.text].filter(Boolean).join('\n'))
      shown.push(...s.files)
      blocks.push(...s.blocks)
      Object.assign(c.people, s.people)
      for (const x of s.inside) {
        if (x.kind === 'database') { await this.#database(x.id, x.table); continue }
        if (x.id === id) continue
        if (!c.tree[x.id] || this.#met.get(x.id)?.parent.type === 'block_id') c.tree[x.id] = [x.title, f.id]
        if (x.kind === 'page') found.push(x.id)
        else if (folders.length < 50 && !folders.some(o => o.id === x.id)) folders.push({ id: x.id, title: x.title })
      }
    }

    const own = await this.#comments(id), others: Comment[] = []
    // with the number of a page come only the comments on the whole of it. Those on its text are asked for at the block they are on
    for (const b of unique(blocks).filter(b => b !== id).slice(0, 20)) others.push(...await this.#comments(b))
    const comments = [...new Map([...own, ...others].map(m => [m.id, m])).values()].sort((a, b) => a.created_time.localeCompare(b.created_time))
    for (const m of comments) for (const a of m.attachments ?? []) shown.push(fileAt(a.category === 'image' ? 'image' : 'file', a.file.url, ''))
    if (w.stopped) return []

    const lines: string[] = [], people = [this.#who(t.created_by), this.#who(t.last_edited_by)]
    for (const [name, v] of Object.entries(t.properties)) {
      if (v.type === 'title') continue
      if (v.type === 'people') people.push(...(v.people as Person[] ?? []).map(p => this.#who(p)))
      if (v.type === 'files') for (const f of v.files as Hosted[] ?? []) { const url = f.file?.url ?? f.external?.url; if (url) shown.push({ url, name: PICTURE.test(f.name ?? '') || DOCUMENT.test(f.name ?? '') ? f.name! : fileAt('file', url, '').name, words: f.name ?? '' }) }
      const value = this.#value(v)
      if (value) lines.push(`${name}: ${value}`)
    }
    const speaker = (m: Comment) => m.display_name?.resolved_name || this.#who(m.created_by)
    people.push(...comments.map(speaker))

    const title = titled(t) || 'Untitled', url = t.url ?? `https://app.notion.com/${id.replaceAll('-', '')}`, status = Object.values(t.properties).find(v => v.type === 'status')?.status as { name?: string } | null | undefined
    const attached = shown.filter(f => away(f.url)).map((f): Attached => ({ id: `${id}.${hash(SIGNED.test(f.url) ? f.url.split('?')[0] : f.url)}`, name: f.name, url: f.url, words: f.words || f.name, open: url }))
    const text = [lines.join('\n'), ...texts].filter(Boolean).join('\n\n')
    await handWith(w as Work, c.files, attach({
      id, kind: 'note', title, url, place: [this.#space, ...await this.#path(id)].join(' / '), author: people[0] ?? '', people: unique(people), created: time(t.created_time), modified: time(t.last_edited_time),
      // Notion's time does not show a second change in the same minute, so a page that was still being written is read once more
      version: `${now - edited(t) < 120_000 ? `early ${hash(text)} ` : ''}${mark(t)}${talk(own)}`, parts: [{ text: text || title }, ...comments.filter(m => rich(m.rich_text)).map(m => ({ text: `${speaker(m) || 'Someone'}: ${rich(m.rich_text)}`, place: day(m.created_time) }))], ...(status?.name ? { extra: { status: status.name } } : {}),
    }, attached))

    const had = await w.known(found)
    return found.filter(x => !had.has(x) && !this.#met.has(x))
  }

  /** The text of a page or a folder. A very long page comes without some of its parts, and names them. Null when it is not there. */
  async #markdown(id: string): Promise<string | null> {
    const get = (x: string, allow?: number[]) => this.#get<Markdown>(`/pages/${x}/markdown?include_transcript=true`, allow), a = await get(id)
    if (!a) return null
    if (typeof a.markdown !== 'string') throw new Changed('Notion', 'a page')
    let text = a.markdown, n = 0
    const not = new Set(a.truncated ? a.unknown_block_ids : [])
    for (const x of not) {
      if (++n > 100 || this.#w.stopped) break
      // what this user may not see is named in the same way
      const more = await get(x, [400, 403, 404]), gap = new RegExp(`<unknown\\b[^>]*${x.replaceAll('-', '')}[^>]*>`)
      if (!more) continue
      text = gap.test(text) ? text.replace(gap, () => more.markdown) : `${text}\n\n${more.markdown}`
      if (more.truncated) for (const y of more.unknown_block_ids) not.add(y)
    }
    return text
  }

  /** A database on a page. Search may not have named its tables. */
  async #database(id: string, table: string): Promise<void> {
    const tables = table ? [table] : (await this.#get<{ data_sources?: { id: string }[] }>(`/databases/${id}`, [400, 403, 404]))?.data_sources?.map(d => d.id) ?? []
    for (const x of tables) {
      if (x in this.#c.tables || this.#out.has(x)) continue
      const t = await this.#get<Thing>(`/data_sources/${x}`, [400, 403, 404])
      if (t) this.#meet([t]); else this.#out.add(x)
    }
  }

  async #comments(id: string): Promise<Comment[]> {
    const all: Comment[] = []
    if (this.#mute) return all
    try { for await (const a of this.#list<Comment>(`/comments?block_id=${id}&page_size=100`)) all.push(...a.results) } catch (e) {
      if (!(e instanceof Refused)) throw e
      if (e.status === 403) { this.#mute = true; this.#w.warn('Notion did not let Crowler read comments.') }
    }
    for (const m of all) if (m.display_name?.type === 'user' && m.display_name.resolved_name) this.#c.people[m.created_by.id] = m.display_name.resolved_name
    return all
  }

  /** Someone's name. Mostly Notion gives only a number, so a name is remembered from wherever it was told. */
  #who(p: Person | undefined): string {
    if (p?.name) this.#c.people[p.id] = p.name
    return this.#c.people[p?.id ?? ''] ?? ''
  }

  #value(v: Value): string {
    const x = v[v.type]
    if (x === null || x === undefined) return ''
    const each = <T>(f: (one: T) => string) => unique((x as T[]).map(f)).slice(0, 100).join(', ')
    switch (v.type) {
      case 'rich_text': case 'title': return rich(x)
      case 'number': case 'string': case 'url': case 'email': case 'phone_number': return String(x)
      case 'checkbox': case 'boolean': return x ? 'yes' : 'no'
      case 'select': case 'status': return (x as { name?: string }).name ?? ''
      case 'multi_select': case 'files': return each<{ name?: string }>(o => o.name ?? '')
      case 'people': return each<Person>(p => this.#who(p))
      case 'date': { const d = x as { start?: string; end?: string | null }; return [d.start, d.end].filter(Boolean).join(' to ') }
      case 'formula': case 'rollup': return this.#value(x as Value)
      case 'array': return each<Value>(o => this.#value(o))
      // only their numbers are told: the titles are known once the pages were listed
      case 'relation': return each<{ id: string }>(o => this.#c.tree[o.id]?.[0] ?? '')
      case 'unique_id': { const u = x as { prefix?: string | null; number?: number | null }; return [u.prefix, u.number].filter(s => s !== null && s !== undefined && s !== '').join('-') }
      case 'place': { const p = x as { name?: string | null; address?: string | null }; return unique([p.name, p.address]).join(', ') }
      case 'verification': { const s = (x as { state?: string }).state ?? ''; return s === 'unverified' ? '' : s }
      default: return ''
    }
  }
}

// ---- Notion's own kind of Markdown

interface Shown { url: string; name: string; words: string }
interface Said {
  text: string
  /** Pages, folders and databases that are on it. Of a database also the table in it, where it is told. */
  inside: { kind: 'page' | 'folder' | 'database'; id: string; table: string; title: string }[]
  files: Shown[]
  /** The blocks where there are comments on the text. */
  blocks: string[]
  people: Record<string, string>
}

/** The address of a file that is let out for an hour. */
const SIGNED = /[?&](X-Amz-\w+|signature)=/i
/** The number at the end of an address, as Notion writes it elsewhere. */
const idOf = (url: string) => /([\da-f]{8})-?([\da-f]{4})-?([\da-f]{4})-?([\da-f]{4})-?([\da-f]{12})\/?$/i.exec(url.split(/[?#]/)[0]!)?.slice(1).join('-').toLowerCase() ?? ''
const attr = (tag: string, name: string) => unescape(new RegExp(`(?:^|\\s)${name}="([^"]*)"`).exec(tag)?.[1] ?? '')
const bare = (s: string) => unescape(s.replace(/(?<!\\)<[^>]*>/g, '').replace(/\\([\\<>*_`[\]])/g, '$1')).replace(/\s+/g, ' ').trim()

function fileAt(kind: string, url: string, words: string): Shown {
  let name = url.split(/[?#]/)[0]!.split('/').at(-1)!
  try { name = decodeURIComponent(name) } catch { /* it stays as it was written */ }
  if (kind === 'image' && !PICTURE.test(name)) name = `${name || 'image'}.png`
  if (kind === 'pdf' && !DOCUMENT.test(name)) name = `${name || 'document'}.pdf`
  return { url, name, words }
}

/** Tags that only say how something looks, or what it is a part of. Any other that is not named below is text. */
const LOOKS = new Set(['b', 'i', 's', 'u', 'span', 'p', 'ul', 'ol', 'callout', 'columns', 'column', 'tabs', 'tab', 'meeting-notes', 'meeting-notes-section-notes', 'meeting-notes-section-summary', 'meeting-notes-section-transcript', 'synced-block', 'synced-block-reference', 'equation', 'table-of-contents', 'custom-block', 'external_object_instance', 'unknown'])

/** What a page says, without the marks that are for programs, and what it shows and leads to. `named` gives the name of a person or a page. */
export function said(markdown: string, named: (url: string) => string): Said {
  const s: Said = { text: '', inside: [], files: [], blocks: [], people: {} }, code: string[] = []
  const aside = (t: string) => `\u0000${code.push(t) - 1}\u0000`, back = (t: string) => t.replace(/\u0000(\d+)\u0000/g, (_, n: string) => code[Number(n)]!)
  const show = (kind: string, source: string, words: string) => {
    const f = fileAt(kind, source, words)
    if (/^(image|pdf|file)$/.test(kind)) s.files.push(f)
    return kind === 'image' ? words : unique([SIGNED.test(source) ? f.name : source, words]).join(' ')
  }
  const text = markdown.replaceAll('\u0000', '')
    // what is code is meant as it stands
    .replace(/^([ \t]*)(`{3,})[^\n]*\n(?:[\s\S]*?\n)??[ \t]*\2`*[ \t]*$/gm, aside).replace(/(?<!\\)<code>([\s\S]*?)<\/code>/g, (_, t: string) => aside(t))
    .replace(/(?<!\\)<table(?=[\s>])[\s\S]*?<\/table>/g, t => [...t.matchAll(/<tr\b[^>]*>([\s\S]*?)<\/tr>/g)].map(r => `| ${[...r[1]!.matchAll(/<t([dh])\b[^>]*?(?:\/>|>([\s\S]*?)<\/t\1>)/g)].map(c => (c[2] ?? '').replace(/<br\s*\/>|\s+/g, ' ').trim()).join(' | ')} |`).join('\n'))
    .replace(/(?<!\\)!\[((?:\\.|[^\]\\])*)\]\(<?((?:[^()\s<>]|\([^()\s]*\))+)>?\)/g, (_, words: string, url: string) => show('image', unescape(url), bare(back(words))))
    .replace(/(?<!\\)<(page|folder|database|image|pdf|file|audio|video|bookmark|embed|mention)(?=[\s/>])((?:[^>"]|"[^"]*")*?)(?:\/>|>([\s\S]*?)<\/\1>)/g, (_, kind: string, tag: string, inner = '') => {
      const url = attr(tag, 'url'), words = bare(back(inner))
      if (kind === 'mention') {
        if (!/^user:/.test(url)) return words || named(url)
        if (words) s.people[idOf(url)] = words.replace(/^@/, '')
        return `@${words.replace(/^@/, '') || named(url) || 'someone'}`
      }
      if (kind !== 'page' && kind !== 'folder' && kind !== 'database') return show(kind, attr(tag, 'source'), words)
      if (idOf(url)) s.inside.push({ kind, id: idOf(url), table: idOf(attr(tag, 'data-source-url')), title: words })
      return words
    })
    .replace(/(?<!\\)<(\/?)([a-z][\w-]*)((?:\s(?:[^>"]|"[^"]*")*)?)\/?>(\s*)/g, (all, end: string, tag: string, more: string, space: string) => {
      if (tag === 'span' && !end) for (const u of attr(more, 'discussion-urls').split(',')) { const b = idOf(u.trim().split('/').slice(0, -1).join('/')); if (b) s.blocks.push(b) }
      if (LOOKS.has(tag)) return space
      if (tag === 'br') return '\n'
      if (/^(h[1-4]|li|todo|quote|toggle)$/.test(tag)) {
        if (end) return space
        const size = Number((tag === 'toggle' ? attr(more, 'heading') : tag)[1])
        return tag === 'li' ? '- ' : tag === 'todo' ? `- [${attr(more, 'checked') === 'true' ? 'x' : ' '}] ` : tag === 'quote' ? '> ' : size ? `${'#'.repeat(size)} ` : ''
      }
      if (tag === 'date') return [['start', 'start-time'], ['end', 'end-time']].map(t => t.map(n => attr(more, n)).filter(Boolean).join(' ')).filter(Boolean).join(' to ') + space
      if (tag === 'link-preview') return attr(more, 'url') + space
      if (tag === 'mail') return end ? space : `${attr(more, 'subject')}\n`
      return all
    })
  s.text = back(unescape(text.replace(/\\\n/g, '\n').replace(/\\([\\`*_{}[\]()#+\-.!<>|~$])/g, '$1'))
    // an address that opens a file for whoever has it is not for keeping
    .replace(/\?(?=[^\s)"<>]*(?:X-Amz-|signature=))[^\s)"<>]*/gi, '')
    .replace(/[ \t]+$/gm, '').replace(/\n{3,}/g, '\n\n').trim())
  return s
}
