import { type Work, reader, time, titleOf } from '../service'
import type { Web } from '../web'
import { type Attached, DAY, type Draft, type Files, attach, bare, day, handWith, unique, without } from './some'

interface Task {
  id: string; project_id: string; section_id: string | null; parent_id: string | null; content: string; description: string; priority: number; labels: string[]; due: { date: string; string?: string; is_recurring?: boolean } | null; deadline?: { date: string } | null
  added_by_uid: string | null; responsible_uid: string | null; checked: boolean; is_deleted: boolean; added_at: string; updated_at: string; completed_at: string | null; note_count?: number
}
interface Note { id: string; posted_uid: string; item_id?: string; project_id?: string; content: string; posted_at: string; is_deleted: boolean; file_attachment: { file_name?: string; file_url?: string; file_size?: number } | null }
interface Named { id: string; name: string; description?: string; is_deleted: boolean; created_at?: string; updated_at?: string }
interface Sync { sync_token: string; items: Task[]; notes: Note[]; project_notes: Note[]; projects: Named[]; sections: Named[]; collaborators: { id: string; full_name: string }[]; user?: { id: string; full_name: string; joined_at: string } }

interface Cursor {
  /** Todoist's own mark for what is new since. */
  token: string
  /** Tasks not yet done at the last look, and until when the done ones were read. */
  open: string[]
  done: number
  files: Files
}
type W = Work<Cursor>

const API = 'https://api.todoist.com/api/v1'
const KINDS = JSON.stringify(['items', 'notes', 'project_notes', 'projects', 'sections', 'collaborators', 'user'])

/** Files lie at a host of Todoist's that asks for the key too, and leads on to one that must not get it. */
const signIn = (web: Web, key: string) => web.sign(/^(api|files)\.todoist\.com$/, { authorization: `Bearer ${key}` })
const sync = (web: Web, sync_token: string, resource_types = KINDS) => web.json<Sync>(`${API}/sync`, { form: { sync_token, resource_types } })

export const todoist = reader<Cursor>({
  // 1000 questions in 15 minutes, 100 of them for everything at once
  id: 'todoist', name: 'Todoist', about: 'Tasks, also done ones, with comments and files, and projects', home: 'https://www.todoist.com', colour: '#e44332', version: 1, pause: 1000,
  key: {
    steps: ['Open the page below and sign in. It is in Todoist’s settings under “Integrations”, “Developer”.', 'Press “Copy API token”, and paste it here.'],
    link: 'https://app.todoist.com/app/settings/integrations/developer', label: 'API token',
  },
  async who(web, key) {
    signIn(web, key)
    const { user } = await sync(web, '*', '["user"]')
    return user ? { name: `${user.full_name} on Todoist`, me: user.id } : null
  },

  async read(w) {
    signIn(w.web, w.key)
    const now = Date.now(), c: Cursor = w.cursor ?? { token: '', open: [], done: 0, files: {} }
    if (c.token) {
      const a = await sync(w.web, c.token)
      await without(w, c.files, ...a.items.filter(i => i.is_deleted).map(i => i.id), ...a.projects.filter(p => p.is_deleted).map(p => `project:${p.id}`))
      if (![a.items, a.notes, a.project_notes, a.projects, a.sections].some(l => l.length)) { await w.keep({ ...c, token: a.sync_token }); return 'part' }
    }
    // something is new: everything open comes in one answer, so what belongs together is at hand
    const all = await sync(w.web, '*'), told = new Told(all), open = all.items.filter(i => !i.checked && !i.is_deleted && told.wanted(w, i))
    for (const p of all.projects.filter(p => !p.is_deleted && w.wanted(p.name))) await handWith(w, c.files, told.project(p, all.project_notes.filter(n => n.project_id === p.id)))
    for (const i of open.filter(i => time(i.updated_at ?? i.added_at)! >= w.since)) await handWith(w, c.files, told.task(i, all.notes.filter(n => n.item_id === i.id)))
    const still = new Set(open.map(i => i.id))

    // the done ones, three months at most in one question
    for (let from = Math.max(c.done ? c.done - DAY : time(all.user?.joined_at) ?? now, w.since); from < now && !w.stopped; from += 80 * DAY) {
      await done(w, c.files, told, from, Math.min(from + 80 * DAY, now + DAY), still)
      await w.keep({ ...c, done: Math.min(from + 80 * DAY, now) })
    }
    if (w.stopped) return 'part'
    await without(w, c.files, ...c.open.filter(id => !still.has(id)))
    await w.keep({ ...c, token: all.sync_token, open: open.map(i => i.id), done: now })
    return 'part'
  },
})

async function done(w: W, files: Files, told: Told, since: number, until: number, still: Set<string>): Promise<void> {
  for (let cursor: string | null = null; ;) {
    const q = new URLSearchParams({ since: new Date(since).toISOString(), until: new Date(until).toISOString(), limit: '200', ...(cursor ? { cursor } : {}) })
    const a: { items: Task[]; next_cursor: string | null } = await w.web.json(`${API}/tasks/completed/by_completion_date?${q}`)
    const all = a.items.filter(i => !still.has(i.id) && told.wanted(w, i)).map(i => ({ i, version: `done ${i.completed_at} ${i.updated_at} ${i.note_count ?? 0}` })), had = await w.known(all.map(x => x.i.id))
    for (const { i, version } of all) {
      still.add(i.id)
      if (had.get(i.id) === version) continue
      const notes: Note[] = []
      for (let next: string | null = i.note_count ? '' : null; next !== null;) {
        const n: { results: Note[]; next_cursor: string | null } = await w.web.json(`${API}/comments?task_id=${i.id}&limit=200${next ? `&cursor=${encodeURIComponent(next)}` : ''}`)
        notes.push(...n.results)
        next = n.next_cursor
      }
      const [task, ...own] = told.task(i, notes)
      await handWith(w, files, [{ ...task!, version }, ...own])
    }
    cursor = a.next_cursor
    if (!cursor || w.stopped) return
  }
}

/** The names that go with the numbers in tasks. */
class Told {
  readonly #projects: Map<string, string>
  readonly #sections: Map<string, string>
  readonly #people: Map<string, string>
  readonly #tasks: Map<string, string>
  constructor(a: Sync) {
    this.#projects = new Map(a.projects.map(p => [p.id, p.name]))
    this.#sections = new Map(a.sections.map(s => [s.id, s.name]))
    this.#people = new Map([...a.collaborators, ...(a.user ? [a.user] : [])].map(p => [p.id, p.full_name]))
    this.#tasks = new Map(a.items.map(i => [i.id, titleOf(bare(i.content))]))
  }
  #who(id: string | null | undefined): string { return this.#people.get(id ?? '') ?? '' }
  #said(notes: Note[]) { return notes.filter(n => !n.is_deleted && n.content.trim()).sort((a, b) => a.posted_at.localeCompare(b.posted_at)).map(n => ({ text: `${this.#who(n.posted_uid) || 'Someone'}: ${n.content.trim()}`, place: day(n.posted_at) })) }
  #files(notes: Note[]): Attached[] { return notes.flatMap(({ is_deleted, file_attachment: f, ...n }) => (!is_deleted && f?.file_url && /^https:\/\/files\.todoist\.com\//.test(f.file_url) ? [{ id: n.id, name: f.file_name ?? 'file', url: f.file_url, by: this.#who(n.posted_uid), made: time(n.posted_at), size: f.file_size }] : [])) }

  wanted(w: W, i: Task): boolean { return w.wanted(this.#projects.get(i.project_id) ?? '', this.#sections.get(i.section_id ?? '') ?? '', ...i.labels) }
  project(p: Named, notes: Note[]): Draft[] {
    return attach({ id: `project:${p.id}`, kind: 'page', title: p.name, url: `https://app.todoist.com/app/project/${p.id}`, place: 'Projects', created: time(p.created_at), modified: time(p.updated_at), parts: [{ text: p.description || p.name }, ...this.#said(notes)] }, this.#files(notes))
  }
  task(i: Task, notes: Note[]): Draft[] {
    const given = this.#who(i.responsible_uid), parent = this.#tasks.get(i.parent_id ?? ''), due = i.due?.date ?? i.deadline?.date
    return attach({
      id: i.id, kind: 'task', title: titleOf(bare(i.content)), url: `https://app.todoist.com/app/task/${i.id}`, place: [this.#projects.get(i.project_id), this.#sections.get(i.section_id ?? '')].filter(Boolean).join(' / ') || 'Todoist',
      author: this.#who(i.added_by_uid), people: unique([this.#who(i.added_by_uid), given, ...notes.map(n => this.#who(n.posted_uid))]), created: time(i.added_at), modified: time(i.updated_at ?? i.completed_at),
      parts: [{ text: [i.content, i.description].filter(Boolean).join('\n') }, ...this.#said(notes)],
      // Todoist counts the other way round: 4 is what people see as "priority 1"
      extra: { status: i.completed_at ? 'done' : 'open', labels: i.labels, ...(due ? { due } : {}), ...(i.priority > 1 ? { priority: `P${5 - i.priority}` } : {}), ...(given ? { assignee: given } : {}), ...(parent ? { parent } : {}) },
    }, this.#files(notes))
  }
}
