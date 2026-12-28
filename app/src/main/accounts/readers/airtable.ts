import { type Piece, type Work, hash, reader, time, titleOf } from '../service'
import type { Web } from '../web'
import { DAY, type Draft, type Files, HOUR, WEEK, attach, day, hand, handWith, part, still, unique } from './some'

interface Base { id: string; name: string; permissionLevel: string }
interface Kind { type: string; options?: { precision?: number; symbol?: string; linkedTableId?: string; result?: Kind | null } }
interface Field extends Kind { id: string; name: string }
interface Table { id: string; name: string; description?: string; primaryFieldId: string; fields: Field[] }
interface Entry { id: string; createdTime: string; fields: Record<string, unknown>; commentCount?: number }
interface File { id: string; filename: string; url: string; type: string; size?: number; thumbnails?: { large?: { url: string } } }
interface Comment { text: string; createdTime: string; author: { name?: string; email: string }; mentioned?: Record<string, { displayName?: string }> }

/** When changes in each table were last read, when changes were last looked for, and when all was last gone through. */
interface Cursor { at: Record<string, number>; daily: number; whole: number; files: Files }
type W = Work<Cursor>

const API = 'https://api.airtable.com/v0', LONG = 200
const signIn = (web: Web, key: string) => web.sign(/^api\.airtable\.com$/, { authorization: `Bearer ${key}` })

export const airtable = reader<Cursor>({
  // five questions a second for each base. In the free plan also a thousand a month for each workspace, so changes are read once a day
  id: 'airtable', name: 'Airtable', about: 'The rows of your tables with their files and comments', home: 'https://airtable.com', colour: '#fcb400', version: 1, pause: 300,
  key: {
    steps: ['Open the page below and press “Create new token”. Name it Crowler.', 'Under “Scopes” add data.records:read, data.recordComments:read and schema.bases:read. They only let Crowler read.', 'Under “Access” add the bases Crowler may read, or all of them. Press “Create token”, copy it and paste it here.'],
    link: 'https://airtable.com/create/tokens', label: 'Personal access token',
  },
  async who(web, key) {
    signIn(web, key)
    const me = await web.json<{ id: string; email?: string }>(`${API}/meta/whoami`)
    if (!await web.json(`${API}/meta/bases`, { allow: [403] })) throw new Error('This token may not see your bases. In Airtable, add the scope schema.bases:read to it, and the bases Crowler may read.')
    return { name: me.email ? `${me.email} on Airtable` : 'Airtable', me: me.id }
  },

  async read(w) {
    signIn(w.web, w.key)
    const now = Date.now(), c: Cursor = w.cursor ?? { at: {}, daily: 0, whole: 0, files: {} }, whole = now - c.whole > WEEK
    if (!whole && now - c.daily < DAY - HOUR) return 'part'
    const bases: Base[] = []
    for (let offset: string | undefined = ''; offset !== undefined;) {
      const a: { bases: Base[]; offset?: string } = await w.web.json(`${API}/meta/bases${offset && `?offset=${encodeURIComponent(offset)}`}`)
      bases.push(...a.bases.filter(b => !['none', 'interfaceOnly'].includes(b.permissionLevel)))
      offset = a.offset
    }
    let complete = true
    for (const [n, b] of bases.entries()) {
      w.progress(n, bases.length)
      complete = await part(w, b.name, async () => {
        const { tables } = await w.web.json<{ tables: Table[] }>(`${API}/meta/bases/${b.id}/tables`)
        for (const t of tables) {
          if (w.stopped) return
          if (!w.wanted(b.name, t.name)) continue
          await hand(w, about(b, t))
          const start = Date.now(), id = `${b.id}/${t.id}`
          complete = await part(w, `${b.name} / ${t.name}`, async () => {
            await table(w, c.files, b, t, Math.max(w.since, whole ? 0 : (c.at[id] ?? HOUR) - HOUR))
            if (!w.stopped) c.at[id] = start
          }) && complete
          await w.keep(c)
        }
      }) && complete
      if (w.stopped) return 'part'
    }
    await w.keep({ ...c, daily: now, ...(whole && complete ? { whole: now } : {}) })
    return whole && complete ? 'whole' : 'part'
  },
})

/** All rows of a table, or those changed since. They are taken in one go: Airtable forgets where it was when the next page is asked for too late. */
async function rows(w: W, b: Base, t: Table, since: number, more: string[][]): Promise<Entry[]> {
  const out: Entry[] = [], at = `DATETIME_PARSE("${new Date(since).toISOString()}")`
  const q = new URLSearchParams([['returnFieldsByFieldId', 'true'], ['recordMetadata[]', 'commentCount'], ...more, ...(since ? [['filterByFormula', `OR(IS_AFTER(LAST_MODIFIED_TIME(), ${at}), IS_AFTER(CREATED_TIME(), ${at}))`]] : [])])
  for (;;) {
    const a = await w.web.json<{ records: Entry[]; offset?: string }>(`${API}/${b.id}/${t.id}?${q}`)
    out.push(...a.records)
    if (!a.offset || w.stopped) return out
    q.set('offset', a.offset)
  }
}

async function table(w: W, files: Files, b: Base, t: Table, since: number): Promise<void> {
  const all = await rows(w, b, t, since, []), linked = t.fields.filter(f => f.type === 'multipleRecordLinks')
  // a link to another row comes as a mark that says nothing: its name is only given when the cells are asked for as text
  const named = new Map(linked.length && all.some(r => linked.some(f => r.fields[f.id])) ? (await rows(w, b, t, since, [['cellFormat', 'string'], ['timeZone', 'utc'], ['userLocale', 'en-gb'], ...linked.map(f => ['fields[]', f.id])])).map(r => [r.id, r.fields]) : [])
  const had = await w.known(all.map(r => `${b.id}/${r.id}`))
  for (const r of all) {
    if (w.stopped) return
    const i = row(b, t, { ...r, fields: { ...r.fields, ...named.get(r.id) } }), [first] = i, version = hash([first!.title, first!.parts, i.slice(1).map(f => f.id), r.commentCount ?? 0])
    if (had.get(first!.id) === version) { await still(w, files, first!.id); continue }
    if (r.commentCount) {
      const said = (await w.web.json<{ comments: Comment[] } | null>(`${API}/${b.id}/${t.id}/${r.id}/comments`, { allow: [403] }))?.comments ?? []
      first!.parts!.push(...said.reverse().map(s => ({ text: `${s.author.name ?? s.author.email}: ${s.text.replace(/@\[(\w+)\]/g, (_, id: string) => `@${s.mentioned?.[id]?.displayName ?? 'someone'}`)}`, place: day(s.createdTime) })))
      first!.people = unique([...first!.people ?? [], ...said.map(s => s.author.name)])
    }
    await handWith(w, files, [{ ...first!, version }, ...i.slice(1)])
  }
}

const about = (b: Base, t: Table): Draft => ({
  id: `${b.id}/${t.id}`, kind: 'sheet', title: t.name, url: `https://airtable.com/${b.id}/${t.id}`, place: b.name,
  parts: [{ text: [t.description?.trim(), t.fields.map(f => f.name).join(', ')].filter(Boolean).join('\n\n') }],
})

function row(b: Base, t: Table, r: Entry): Draft[] {
  const short: string[] = [], long: Piece[] = [], people: string[] = [], own: File[] = [], first = t.fields.find(f => f.id === t.primaryFieldId)
  let modified: number | undefined
  for (const f of t.fields) {
    const v = r.fields[f.id]
    if (v === undefined || v === null) continue
    if (f.type === 'multipleAttachments') { own.push(...v as File[]); continue }
    if (f.type === 'lastModifiedTime') { modified = Math.max(modified ?? 0, time(v as string) ?? 0); continue }
    if (/Collaborator|^createdBy$|^lastModifiedBy$/.test(f.type)) people.push(...[v].flat().map(p => (p as { name?: string }).name ?? ''))
    const text = shown(v, f)
    if (!text || f === first) continue
    if (text.length > LONG || text.includes('\n')) long.push({ text, place: f.name })
    else short.push(`${f.name}: ${text}`)
  }
  const name = first ? shown(r.fields[first.id], first) : '', title = titleOf(name || short[0] || long[0]?.text || t.name)
  return attach({
    id: `${b.id}/${r.id}`, kind: 'note', title, url: `https://airtable.com/${b.id}/${t.id}/${r.id}`, place: `${b.name} / ${t.name}`, people: unique(people), created: time(r.createdTime), ...(modified ? { modified } : {}),
    parts: [{ text: [name, ...short].filter(Boolean).join('\n') || title }, ...long],
  }, own.map(f => ({ id: f.id, name: f.filename, url: f.type.startsWith('image/') ? f.thumbnails?.large?.url ?? f.url : f.url, size: f.type.startsWith('image/') ? 0 : f.size })))
}

/** A cell as one would read it. */
function shown(v: unknown, f: Kind): string {
  if (v === undefined || v === null || v === false || f.type === 'button') return ''
  if (Array.isArray(v)) return f.type === 'multipleRecordLinks' ? '' : unique(v.map(x => shown(x, f.options?.result ?? { type: '' }))).join(', ')
  if (typeof v === 'object') { const o = v as { name?: string; email?: string; text?: string; value?: unknown; url?: string }; return o.url ? '' : String(o.name ?? o.email ?? o.text ?? (typeof o.value === 'string' ? o.value : '')).trim() }
  if (v === true) return 'yes'
  const { type, options: o } = f
  if (o?.result) return shown(v, o.result)
  if (typeof v !== 'number') return type === 'dateTime' || type === 'createdTime' ? String(v).replace(/T(\d\d:\d\d).*/, ' $1') : String(v).trim()
  if (type === 'percent') return `${Number((v * 100).toFixed(o?.precision ?? 2))} %`
  if (type === 'currency') return `${o?.symbol ?? ''}${v.toFixed(o?.precision ?? 2)}`
  if (type === 'duration') return `${Math.floor(v / 3600)}:${String(Math.floor(v / 60) % 60).padStart(2, '0')}`
  return String(v)
}
