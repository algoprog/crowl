import { type Work, hash, reader, time } from '../service'
import type { Web } from '../web'
import { HOUR, WEEK, day, only, part, serverOf, unique } from './some'

interface Named { id: number; name: string }
interface Field extends Named { data_type: string; extra_data?: { select_options?: ({ id: string; label: string } | string)[] } }
interface User { username: string; first_name?: string; last_name?: string }
interface Doc {
  id: number; title: string; content: string; correspondent: number | null; document_type: number | null; tags: number[]; created: string; modified: string; added: string; archive_serial_number: number | null; original_file_name: string; archived_file_name: string | null
  notes?: { note: string; created: string; user: User | number | null }[]; custom_fields?: { field: number; value: unknown }[]
}

/** When changes were last read, and when all was last gone through. */
interface Cursor { at: number; whole: number }
type W = Work<Cursor>

const signIn = (web: Web, server: string, key: string) => web.sign(only(server), { authorization: `Token ${key}` })
const nameOf = (u: User) => [u.first_name, u.last_name].filter(Boolean).join(' ') || u.username

/** The names behind the numbers. An account may not be allowed to see all of them. */
async function named<T extends Named>(w: W, what: string): Promise<Map<number, T>> {
  const out = new Map<number, T>()
  for (let page = 1; ; page++) {
    const a = await w.web.json<{ next: string | null; results: T[] } | null>(`${serverOf(w)}/api/${what}/?page=${page}&page_size=1000`, { allow: [403, 404] })
    for (const x of a?.results ?? []) out.set(x.id, x)
    if (!a?.next) return out
  }
}

export const paperless = reader<Cursor>({
  id: 'paperless', name: 'Paperless-ngx', about: 'Your documents with their correspondent, type, tags and notes', home: 'https://docs.paperless-ngx.com', colour: '#17541f', version: 1, pause: 100,
  key: {
    steps: ['In Paperless click your name at the top right and open “My Profile”.', 'Copy what stands under “API Auth Token”. Only when it is empty press the round arrow beside it: a new token ends the old one.', 'Paste it here with the address you open Paperless with.'],
    label: 'API token', server: 'https://paperless.example.org',
  },
  async who(web, key, { server }) {
    signIn(web, server, key)
    const me = await web.json<{ user: User & { id: number } } | null>(`${server}/api/ui_settings/`, { allow: [403] }), host = new URL(server).host
    if (!me) await web.json(`${server}/api/documents/?page_size=1`)
    return { name: me ? `${nameOf(me.user)} on ${host}` : host, me: me ? `${me.user.id}` : '' }
  },

  async read(w) {
    const server = serverOf(w), now = Date.now(), c: Cursor = w.cursor ?? { at: 0, whole: 0 }, whole = now - c.whole > WEEK, last = Math.max(w.since, whole ? 0 : c.at - HOUR)
    signIn(w.web, server, w.key)
    const [people, types, tags, fields] = [await named(w, 'correspondents'), await named(w, 'document_types'), await named(w, 'tags'), await named<Field>(w, 'custom_fields')]
    let done = 0
    const complete = await part(w, 'Documents', async () => {
      // the last changed come first, so what changes meanwhile is met twice rather than missed
      for (let page = 1; !w.stopped; page++) {
        const a = await w.web.json<{ count: number; next: string | null; results: Doc[] } | null>(`${server}/api/documents/?${new URLSearchParams({ page: `${page}`, page_size: '50', ordering: '-modified', ...(last ? { modified__gt: new Date(last).toISOString() } : {}) })}`, { allow: page > 1 ? [404] : [] })
        const had = await w.known((a?.results ?? []).map(d => `${d.id}`))
        for (const d of a?.results ?? []) {
          const from = people.get(d.correspondent ?? 0)?.name ?? '', type = types.get(d.document_type ?? 0)?.name ?? '', labels = d.tags.map(t => tags.get(t)?.name ?? '').filter(Boolean)
          if (w.stopped) return
          w.progress(done++, Math.max(done, a!.count))
          if (!w.wanted(from, type, ...labels)) continue
          const facts = (d.custom_fields ?? []).map(f => [fields.get(f.field)?.name, shown(f.value, fields.get(f.field))]).filter(f => f[0] && f[1]).map(f => f.join(': '))
          const notes = (d.notes ?? []).map(n => ({ who: n.user && typeof n.user === 'object' ? nameOf(n.user) : '', text: n.note.trim(), place: day(n.created) })).filter(n => n.text)
          const id = `${d.id}`, version = hash(d.modified, d.title, from, type, labels, facts, notes)
          if (had.get(id) === version) { await w.same(id); continue }
          // the readable copy that Paperless made, or else the original
          const file = await w.file(`${d.id}/${(d.archived_file_name || d.original_file_name || 'document.pdf').replaceAll('/', '-')}`, `${server}/api/documents/${d.id}/download/`)
          await w.put({
            id, title: d.title || d.original_file_name, url: `${server}/documents/${d.id}/details`, place: type || 'Paperless', author: from, people: unique([from, ...notes.map(n => n.who)]), created: time(d.created), modified: time(d.modified), version,
            // its words are in the document. They are only taken from Paperless when that could not be had
            parts: [...(file ? [] : [{ text: d.content.trim() || d.title }]), ...(facts.length ? [{ text: facts.join('\n') }] : []), ...notes.map(n => ({ text: n.who ? `${n.who}: ${n.text}` : n.text, place: n.place }))],
            ...(file ? { file } : { kind: 'document' as const }),
            extra: { ...(type ? { type } : {}), ...(labels.length ? { labels } : {}), ...(d.archive_serial_number ? { number: `${d.archive_serial_number}` } : {}) },
          })
        }
        await w.keep(c)
        if (!a?.next) return
      }
    })
    if (w.stopped || !complete) return 'part'
    await w.keep({ at: now, whole: whole ? now : c.whole })
    return whole ? 'whole' : 'part'
  },
})

function shown(v: unknown, f?: Field): string {
  if (v === null || v === undefined || v === '' || v === false || f?.data_type === 'documentlink') return ''
  if (v === true) return 'yes'
  // a choice is kept as a mark, and in older versions as its place in the list
  if (f?.data_type === 'select') { const all = f.extra_data?.select_options ?? [], o = all.find(x => typeof x === 'object' && x.id === v) ?? (typeof v === 'number' ? all[v] : undefined); return typeof o === 'object' ? o.label : o ?? '' }
  return typeof v === 'object' ? '' : String(v)
}
