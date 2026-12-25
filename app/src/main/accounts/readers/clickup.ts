import { type Work, hash, reader, titleOf } from '../service'
import type { Web } from '../web'
import { type Draft, type Files, HOUR, PICTURE, WEEK, attach, away, hand, handWith, links, part, still, unique } from './some'

interface Person { id: number; username: string | null }
interface Named { id: string; name: string; hidden?: boolean }
interface Team { id: string; name: string; members: { user: Person }[] }
interface Field { name: string; type: string; type_config?: { options?: { id: string; name?: string; label?: string; orderindex?: number }[]; precision?: number; currency_type?: string }; value?: unknown }
interface Task {
  id: string; custom_id: string | null; name: string; text_content?: string | null; markdown_description?: string | null; status: { status: string; type: string }; date_created: string; date_updated: string; due_date: string | null; parent: string | null; url: string
  creator: Person; assignees: Person[]; tags: { name: string }[]; checklists: { name: string; items: { name: string; resolved: boolean }[] }[]; custom_fields?: Field[]; list: Named; folder: Named; space: { id: string }
}
interface File { id: string; title: string; extension: string | null; url: string; date: number; size: number; deleted?: boolean; user?: Person }
interface Comment { id: string; comment_text: string; user: Person; date: string; reply_count?: string | number }
interface Doc { id: string; name: string; date_updated: number; parent?: { id: string; type: number }; creator: number; deleted?: boolean }
interface Page { id: string; name: string; content?: string; date_created: number; date_updated?: number; date_edited?: number; creator_id: number; deleted?: boolean; pages?: Page[] }

/** When the tasks of each workspace were last read, the pages of each document and when it last changed, and when all was last gone through. */
interface Cursor { at: Record<string, number>; docs: Record<string, { at: number; pages: string[] }>; whole: number; files: Files }
type W = Work<Cursor>

const API = 'https://api.clickup.com/api'
const signIn = (web: Web, key: string) => web.sign(/^api\.clickup\.com$/, { authorization: key.trim() })
const when = (ms: string | number | null | undefined) => (ms ? Number(ms) : undefined)
const date = (ms: string | number) => new Date(Number(ms)).toISOString().slice(0, 10)

export const clickup = reader<Cursor>({
  // 100 questions a minute, except in the largest plans
  id: 'clickup', name: 'ClickUp', about: 'Tasks and subtasks with comments and files, and documents', home: 'https://app.clickup.com', colour: '#7b68ee', version: 1, pause: 660,
  key: {
    steps: ['Open the page below and sign in, or in ClickUp click your picture, then “Settings” and “Apps”.', 'Under “API Token” press “Generate”, then “Copy”, and paste the token here. It starts with pk_.', 'Do not press “Regenerate” if you already use a token elsewhere: copy the one that is there.'],
    link: 'https://app.clickup.com/settings/apps', label: 'API token',
  },
  async who(web, key) {
    signIn(web, key)
    const { user } = await web.json<{ user: Person & { email: string } }>(`${API}/v2/user`)
    return { name: `${user.username ?? user.email} on ClickUp`, me: String(user.id) }
  },

  async read(w) {
    signIn(w.web, w.key)
    const now = Date.now(), c: Cursor = w.cursor ?? { at: {}, docs: {}, whole: 0, files: {} }, whole = now - c.whole > WEEK
    const { teams } = await w.web.json<{ teams: Team[] }>(`${API}/v2/team`), seen = new Set<string>(), docs = new Set<string>()
    let complete = true
    for (const team of teams) {
      const places = new Map<string, string>()
      complete = await part(w, team.name, async () => {
        for (const s of (await w.web.json<{ spaces: Named[] }>(`${API}/v2/team/${team.id}/space`)).spaces) places.set(s.id, s.name)
        const last = Math.max(w.since, whole ? 0 : (c.at[team.id] ?? HOUR) - HOUR)
        // the last changed come first, so what changes meanwhile is met twice rather than missed
        for (let page = 0; !w.stopped; page++) {
          const a = await w.web.json<{ tasks: Task[]; last_page?: boolean }>(`${API}/v2/team/${team.id}/task?${new URLSearchParams({ page: String(page), order_by: 'updated', subtasks: 'true', include_closed: 'true', include_markdown_description: 'true', ...(last ? { date_updated_gt: String(last) } : {}) })}`)
          await tasks(w, c.files, team, places, a.tasks, seen)
          if (a.last_page ?? a.tasks.length < 100) break
          await w.keep(c)
        }
        if (!w.stopped) c.at[team.id] = now
      }) && complete
      if (w.stopped) return 'part'
      complete = await part(w, `The documents of ${team.name}`, () => documents(w, c, team, places, docs, whole)) && complete
      if (w.stopped) return 'part'
      await w.keep(c)
    }
    if (complete) for (const id of Object.keys(c.docs)) if (!docs.has(id)) {
      await w.gone(...c.docs[id]!.pages)
      delete c.docs[id]
    }
    await w.keep(whole && complete ? { ...c, whole: now } : c)
    return whole && complete ? 'whole' : 'part'
  },
})

async function tasks(w: W, files: Files, team: Team, places: Map<string, string>, all: Task[], seen: Set<string>): Promise<void> {
  const had = await w.known(all.map(t => t.id))
  for (const t of all) {
    const space = places.get(t.space.id) ?? '', folder = t.folder.hidden ? '' : t.folder.name
    places.set(t.list.id, unique([space, folder, t.list.name]).join(' / ')).set(t.folder.id, unique([space, folder]).join(' / '))
    if (w.stopped) return
    if (seen.has(t.id) || !w.wanted(team.name, space, folder, t.list.name)) continue
    seen.add(t.id)
    const version = hash([t.date_updated, t.name, t.status.status, space, folder, t.list.name, t.parent, t.tags.map(l => l.name)])
    if (had.get(t.id) === version) { await still(w, files, t.id); continue }
    const said: Comment[] = [], first = `${API}/v2/task/${t.id}/comment`
    for (let url = first; said.length < 100;) {
      const { comments } = await w.web.json<{ comments: Comment[] }>(url), last = comments.at(-1)
      for (const m of comments) said.push(m, ...(Number(m.reply_count) ? (await w.web.json<{ comments: Comment[] }>(`${API}/v2/comment/${m.id}/reply`)).comments : []))
      if (comments.length < 25 || !last) break
      url = `${first}?start=${last.date}&start_id=${last.id}`
    }
    const { attachments = [] } = await w.web.json<{ attachments?: File[] }>(`${API}/v2/task/${t.id}`)
    await handWith(w, files, task(t, version, unique([team.name, space, folder, t.list.name]).join(' / '), said.sort((a, b) => Number(a.date) - Number(b.date)), attachments.filter(f => !f.deleted)))
  }
}

function task(t: Task, version: string, place: string, said: Comment[], files: File[]): Draft[] {
  const fields = (t.custom_fields ?? []).map(f => [f.name, shown(f)]).filter(f => f[1]).map(f => f.join(': '))
  // files lie at an address of their own that anyone may open who knows it, so the key does not go there
  return attach({
    id: t.id, kind: 'task', title: t.name, url: t.url, place, author: t.creator.username ?? '', people: unique([t.creator.username, ...t.assignees.map(p => p.username), ...said.map(s => s.user.username)]), created: when(t.date_created), modified: when(t.date_updated), version,
    parts: [
      { text: (t.markdown_description || t.text_content || '').trim() || t.name },
      ...(fields.length ? [{ text: fields.join('\n') }] : []),
      ...t.checklists.filter(l => l.items.length).map(l => ({ text: l.items.map(i => `${i.resolved ? '[x]' : '[ ]'} ${i.name}`).join('\n'), place: l.name })),
      ...said.filter(s => s.comment_text?.trim()).map(s => ({ text: `${s.user.username ?? 'Someone'}: ${s.comment_text.trim()}`, place: date(s.date) })),
    ],
    extra: { status: t.status.status, ...(t.custom_id ? { number: t.custom_id } : {}), ...(t.assignees.length ? { assignee: t.assignees.map(p => p.username).join(', ') } : {}), ...(t.tags.length ? { labels: t.tags.map(l => l.name) } : {}), ...(t.due_date ? { due: date(t.due_date) } : {}) },
  }, files.filter(f => away(f.url)).map(f => ({ id: f.id, name: f.extension && !f.title.toLowerCase().endsWith(`.${f.extension.toLowerCase()}`) ? `${f.title}.${f.extension}` : f.title, url: f.url, by: f.user?.username ?? undefined, made: f.date, size: f.size })))
}

/** What stands in a field the workspace made itself. Choices are kept as numbers or marks that stand for a name. */
function shown({ type, type_config: c, value: v }: Field): string {
  if (v === null || v === undefined || v === '') return ''
  const named = (x: unknown): string => { const o = x as { username?: string; name?: string }; return o?.username ?? o?.name ?? '' }
  if (type === 'drop_down') { const o = c?.options?.find(o => o.id === v || o.orderindex === v); return o?.name ?? '' }
  if (type === 'labels') return (v as string[]).map(id => c?.options?.find(o => o.id === id)?.label ?? '').filter(Boolean).join(', ')
  if (type === 'date') return date(v as string)
  if (type === 'checkbox') return String(v) === 'true' ? 'yes' : ''
  if (type === 'currency') return `${v as string} ${c?.currency_type ?? ''}`.trim()
  if (type === 'location') return (v as { formatted_address?: string }).formatted_address ?? ''
  if (Array.isArray(v)) return type === 'attachment' ? '' : v.map(named).filter(Boolean).join(', ')
  return typeof v === 'object' ? '' : String(v).trim()
}

/** The documents of a workspace. All of them are listed each time, and the pages of those that changed are asked for. */
async function documents(w: W, c: Cursor, team: Team, places: Map<string, string>, seen: Set<string>, whole: boolean): Promise<void> {
  const people = new Map(team.members.map(m => [m.user.id, m.user.username ?? '']))
  for (let next = ''; ;) {
    const a = await w.web.json<{ docs: Doc[]; next_cursor?: string }>(`${API}/v3/workspaces/${team.id}/docs?limit=100${next ? `&cursor=${encodeURIComponent(next)}` : ''}`)
    for (const d of a.docs) {
      const above = places.get(d.parent?.id ?? '') ?? '', had = c.docs[d.id]
      if (w.stopped) return
      if (d.deleted || !w.wanted(team.name, ...above.split(' / '), d.name)) continue
      seen.add(d.id)
      if (had && !whole && had.at === d.date_updated) { await w.same(...had.pages); continue }
      if (d.date_updated < w.since) continue
      const pages: Draft[] = []
      const go = (all: Page[], where: string[]) => { for (const p of all) if (!p.deleted) {
        const name = titleOf(p.name || d.name)
        // a page that only holds others is found through them
        if (p.content?.trim() || !p.pages?.length) pages.push(page(team, d, p, name, where.join(' / '), people))
        go(p.pages ?? [], [...where, name])
      } }
      const got = await part(w, d.name || 'A document', async () => go(await w.web.json<Page[]>(`${API}/v3/workspaces/${team.id}/docs/${d.id}/pages?max_page_depth=-1&content_format=text%2Fmd`), unique([team.name, above, d.name])))
      if (!got) { if (had) await w.same(...had.pages); continue }
      await hand(w, ...pages)
      if (w.stopped) return
      const now = new Set(pages.map(p => p.id))
      await w.gone(...(had?.pages ?? []).filter(id => !now.has(id)))
      c.docs[d.id] = { at: d.date_updated, pages: [...now] }
    }
    if (!a.next_cursor || !a.docs.length) return
    next = a.next_cursor
  }
}

function page(team: Team, d: Doc, p: Page, title: string, place: string, people: Map<number, string>): Draft {
  const pictures = links(p.content ?? '').filter(l => l.picture && away(l.url) && PICTURE.test(new URL(l.url).pathname)).slice(0, 10), author = people.get(p.creator_id) ?? ''
  return {
    id: `page:${p.id}`, kind: 'document', title, url: `https://app.clickup.com/${team.id}/v/dc/${d.id}/${p.id}`, place, author, people: unique([author]), created: when(p.date_created), modified: when(p.date_edited ?? p.date_updated ?? p.date_created),
    parts: [{ text: (p.content ?? '').trim() || title }, ...pictures.map(l => ({ picture: `${p.id}/${hash(l.url).slice(0, 12)}`, text: l.words }))], at: Object.fromEntries(pictures.map(l => [`${p.id}/${hash(l.url).slice(0, 12)}`, l.url])),
  }
}
