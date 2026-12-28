import { type Work, hash, reader, time } from '../service'
import type { Web } from '../web'
import { type Draft, type Files, HOUR, WEEK, attach, day, hand, handWith, part, still, unique } from './some'

interface Named { gid: string; name: string }
interface Project extends Named { notes: string; permalink_url: string; archived: boolean; completed: boolean; created_at: string; due_on: string | null; owner: Named | null; members: Named[]; team: Named | null; current_status_update: { title: string; text: string } | null; project_brief: { text?: string } | null }
interface Task extends Named {
  notes: string; permalink_url: string; completed: boolean; created_at: string; modified_at: string; due_on: string | null; assignee: Named | null; created_by: Named | null; parent: Named | null; num_subtasks: number; tags: Named[]
  memberships: { project: Named; section: Named | null }[]; custom_fields: { name: string; display_value: string | null }[]
}
interface Story { text: string; created_at: string; created_by: Named | null }
interface File extends Named { resource_subtype: string; download_url: string | null; view_url: string | null; permanent_url: string | null; created_at: string; size?: number }
interface Me extends Named { workspaces: Named[] }

/** When each project was last read (and the tasks given to the user, by workspace), and when all was last gone through. */
interface Cursor { at: Record<string, number>; whole: number; files: Files }
type W = Work<Cursor>

const API = 'https://app.asana.com/api/1.0'
const PROJECT = 'name,notes,permalink_url,archived,completed,created_at,due_on,owner.name,members.name,team.name,current_status_update.title,current_status_update.text,project_brief.text'
const TASK = 'name,notes,permalink_url,completed,created_at,modified_at,due_on,assignee.name,created_by.name,parent.name,num_subtasks,tags.name,memberships.project.name,memberships.section.name,custom_fields.name,custom_fields.display_value'
/** In a larger workspace only the projects the user belongs to are read: in a company there can be thousands that anyone may open. */
const FEW = 50

const signIn = (web: Web, key: string) => web.sign(/^app\.asana\.com$/, { authorization: `Bearer ${key}` })
const whoAmI = async (web: Web) => (await web.json<{ data: Me }>(`${API}/users/me?opt_fields=name,workspaces.name`)).data

async function* list<T>(w: W, path: string, fields: string, more: Record<string, string> = {}): AsyncGenerator<T[]> {
  for (let offset = ''; ;) {
    const a = await w.web.json<{ data: T[]; next_page: { offset: string } | null }>(`${API}${path}?${new URLSearchParams({ ...more, limit: '100', opt_fields: fields, ...(offset ? { offset } : {}) })}`)
    yield a.data
    if (!a.next_page || w.stopped) return
    offset = a.next_page.offset
  }
}
async function all<T>(w: W, path: string, fields: string, more?: Record<string, string>): Promise<T[]> {
  const out: T[] = []
  for await (const l of list<T>(w, path, fields, more)) out.push(...l)
  return out
}

export const asana = reader<Cursor>({
  // 150 questions a minute in the free version, 1500 in the paid ones
  id: 'asana', name: 'Asana', about: 'Tasks and subtasks with comments and files, and projects', home: 'https://app.asana.com', colour: '#f06a6a', version: 1, pause: 450,
  key: {
    steps: ['Open the page below and sign in. It is Asana’s page for developers.', 'Under “Personal access tokens” press “Create new token”, name it Crowler, agree to the terms, and press “Create token”.', 'Copy the token and paste it here. Asana shows it only once.'],
    link: 'https://app.asana.com/0/my-apps', label: 'Personal access token',
  },
  async who(web, key) {
    signIn(web, key)
    const me = await whoAmI(web)
    return { name: `${me.name} on Asana`, me: me.gid }
  },

  async read(w) {
    signIn(w.web, w.key)
    const now = Date.now(), c: Cursor = w.cursor ?? { at: {}, whole: 0, files: {} }, whole = now - c.whole > WEEK, me = await whoAmI(w.web), seen = new Set<string>(), out = new Set<string>()
    const todo: { id: string; name: string; from: Record<string, string>; space: Named; project?: Project }[] = []
    let complete = true
    for (const space of me.workspaces) complete = await part(w, space.name, async () => {
      const there = await all<Project>(w, '/projects', PROJECT, { workspace: space.gid })
      for (const p of there) if (!w.wanted(p.name, p.team?.name ?? '', space.name)) out.add(p.gid)
      const mine = there.filter(p => !out.has(p.gid) && (there.length <= FEW || [p.owner, ...p.members].some(m => m?.gid === me.gid)))
      await hand(w, ...mine.map(p => project(space, p)))
      todo.push(...mine.map(p => ({ id: p.gid, name: p.name, from: { project: p.gid }, space, project: p })), { id: `me:${space.gid}`, name: `Your tasks in ${space.name}`, from: { workspace: space.gid, assignee: 'me' }, space })
    }) && complete

    for (const [n, t] of todo.entries()) {
      if (w.stopped) return 'part'
      w.progress(n, todo.length)
      const last = whole ? w.since : Math.max(w.since, (c.at[t.id] ?? HOUR) - HOUR), start = Date.now()
      const ok = await part(w, t.name, async () => {
        for await (const l of list<Task>(w, '/tasks', TASK, { ...t.from, ...(last ? { modified_since: new Date(last).toISOString() } : {}) })) await tasks(w, c.files, t.space, l.filter(i => !i.memberships.some(m => out.has(m.project.gid))), seen, t.project)
      })
      if (w.stopped) return 'part'
      if (ok) c.at[t.id] = start
      complete &&= ok
      await w.keep(c)
    }
    if (whole && complete) await w.keep({ ...c, whole: now })
    return whole && complete ? 'whole' : 'part'
  },
})

/** Tasks that came in a list. Their comments and files are only asked for when a task changed. */
async function tasks(w: W, files: Files, space: Named, l: Task[], seen: Set<string>, p?: Project, above = ''): Promise<void> {
  const mine = l.filter(t => !seen.has(t.gid) && w.wanted(p?.name ?? '', p?.team?.name ?? '', space.name, ...t.memberships.map(m => m.project.name)))
  const had = await w.known(mine.map(t => t.gid))
  for (const t of mine) {
    if (w.stopped) return
    seen.add(t.gid)
    // moving a task to another project does not count as a change of it in Asana, so all that was said about it does
    const version = hash(t), place = t.memberships.find(m => m.project.gid === p?.gid) ?? t.memberships[0]
    const where = [space.name, ...(place ? [place.project.name] : p ? [p.name] : []), ...(t.parent ? [above || t.parent.name] : [])].join(' / ')
    if (had.get(t.gid) === version) await still(w, files, t.gid)
    else {
      const said = await all<Story>(w, `/tasks/${t.gid}/stories`, 'text,created_at,created_by.name', { resource_subtype: 'comment_added' })
      // where a file is fetched is only good for two minutes, so they are asked for just before
      const own = await all<File>(w, '/attachments', 'name,resource_subtype,download_url,view_url,permanent_url,created_at,size', { parent: t.gid })
      await handWith(w, files, task(t, version, where, place?.section?.name, said, own))
    }
    if (t.num_subtasks) for await (const sub of list<Task>(w, `/tasks/${t.gid}/subtasks`, TASK)) await tasks(w, files, space, sub.filter(s => (time(s.modified_at) ?? 0) >= w.since), seen, p, t.name)
  }
}

const project = (space: Named, p: Project): Draft => ({
  id: `project:${p.gid}`, kind: 'page', title: p.name, url: p.permalink_url, place: unique([space.name, p.team?.name]).join(' / '), author: p.owner?.name ?? '', people: unique([p.owner?.name]), created: time(p.created_at),
  parts: [{ text: p.notes.trim() || p.name }, ...(p.project_brief?.text?.trim() ? [{ text: p.project_brief.text.trim(), place: 'Brief' }] : []), ...(p.current_status_update ? [{ text: `${p.current_status_update.title}\n${p.current_status_update.text}`.trim(), place: 'Status' }] : [])],
  extra: { status: p.archived ? 'archived' : p.completed ? 'done' : 'open', ...(p.due_on ? { due: p.due_on } : {}) },
})

function task(t: Task, version: string, place: string, section: string | undefined, said: Story[], files: File[]): Draft[] {
  const fields = t.custom_fields.filter(f => f.display_value), elsewhere = files.filter(f => f.resource_subtype !== 'asana' && f.view_url)
  return attach({
    id: t.gid, kind: 'task', title: t.name, url: t.permalink_url, place, author: t.created_by?.name ?? '', people: unique([t.created_by?.name, t.assignee?.name, ...said.map(s => s.created_by?.name)]), created: time(t.created_at), modified: time(t.modified_at), version,
    parts: [
      { text: t.notes.trim() || t.name },
      ...(fields.length ? [{ text: fields.map(f => `${f.name}: ${f.display_value}`).join('\n') }] : []),
      ...(elsewhere.length ? [{ text: elsewhere.map(f => `${f.name}: ${f.view_url}`).join('\n'), place: 'Links' }] : []),
      ...said.filter(s => s.text.trim()).map(s => ({ text: `${s.created_by?.name ?? 'Someone'}: ${s.text.trim()}`, place: day(s.created_at) })),
    ],
    extra: { status: t.completed ? 'done' : section ?? 'open', ...(t.assignee ? { assignee: t.assignee.name } : {}), ...(t.tags.length ? { labels: t.tags.map(l => l.name) } : {}), ...(t.due_on ? { due: t.due_on } : {}) },
  }, files.filter(f => f.resource_subtype === 'asana' && f.download_url).map(f => ({ id: f.gid, name: f.name, url: f.download_url!, open: f.permanent_url ?? t.permalink_url, made: time(f.created_at), size: f.size ?? 0 })))
}
