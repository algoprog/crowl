import { type Turn, type Work, hash, plain, reader, time } from '../service'
import { Refused, SignedOut } from '../web'
import { type Entry, type Kept, type Told, conversations } from './assistants'
import { Changed, lenient, list } from './form'
import { Inside, inside } from './inside'
import { DAY, words } from './some'

interface Org { uuid: string; name?: string; capabilities?: string[] }
interface Listed { uuid: string; name?: string | null; created_at?: string; updated_at?: string; is_starred?: boolean; is_temporary?: boolean; project?: { name?: string } | null }
interface Block { type?: string; text?: string; name?: string; input?: Record<string, unknown> | null }
interface File { file_uuid?: string; file_name?: string; file_kind?: string; preview_url?: string | null }
interface Said { uuid: string; parent_message_uuid?: string | null; sender?: string; created_at?: string; text?: string; content?: Block[] | null; files?: File[] | null; attachments?: { file_name?: string; extracted_content?: string }[] | null }
interface Conversation { name?: string | null; current_leaf_message_uuid?: string | null; chat_messages?: Said[]; model?: string | null }
interface Project { uuid: string; name?: string; description?: string | null; prompt_template?: string | null; created_at?: string; updated_at?: string; docs_count?: number; files_count?: number; is_starred?: boolean; is_starter_project?: boolean; creator?: { full_name?: string } | null }
interface Paged<T> { data?: T[]; has_more?: boolean; pagination?: { has_more?: boolean } }
interface Cursor extends Kept {
  /** Projects, each with what tells whether it changed, and when they were last asked for. */
  projects: Record<string, string>
  asked: number
  /** The organisation each conversation belongs to, when there are several. */
  of: Record<string, string>
}
interface Of extends Entry { org: string }

const NAME = 'Claude', HOME = 'https://claude.ai', PAGE = `${HOME}/robots.txt`
/** A page of a list, and the few that are read twice: when one is deleted meanwhile, the rest moves up. */
const FULL = 50, TWICE = 5
/** The longest text of a document that is kept with its conversation. */
const LONG = 40_000

export const claude = reader<Cursor>({
  id: 'claude', name: NAME, about: 'Your conversations with Claude, with artifacts, pictures and projects', home: HOME, colour: '#d97757', version: 1, pause: 700,
  window: { start: `${HOME}/login`, hosts: /^claude\.ai$/, forbids: true },
  async who(web) {
    const i = new Inside(NAME, PAGE, web.window), orgs = await i.json<Org[]>(`${HOME}/api/organizations`)
    if (!Array.isArray(orgs) || !orgs.length) return null
    const a = await i.json<{ uuid?: string; email_address?: string; full_name?: string } | null>(`${HOME}/api/account`).catch(() => null)
    return { name: a?.email_address || a?.full_name || orgs[0]?.name || NAME, me: a?.uuid ?? '' }
  },

  read: own => inside(own as never, NAME, PAGE, 1300, async i => {
    // an ended sign-in is answered as one that was refused
    const all = list<Org>(NAME, 'organisations', await i.json(`${HOME}/api/organizations`).catch(e => { throw e instanceof Refused && e.status === 403 ? new SignedOut() : e }))
    const orgs = all.filter(o => !Array.isArray(o.capabilities) || o.capabilities.includes('chat')), { w, tell } = lenient(own, NAME)
    const c: Cursor = { chats: {}, looked: 0, projects: {}, asked: 0, of: {}, ...w.cursor }
    if (Date.now() - c.asked > DAY) await projects(i, w, orgs, c)

    const entries = (org: Org, v: unknown): Of[] => list<Listed>(NAME, 'the list of conversations', v).filter(x => x.uuid && !x.is_temporary).map(x => {
      if (orgs.length > 1) c.of[x.uuid] = org.uuid
      return { id: x.uuid, title: x.name ?? '', at: time(x.updated_at) ?? time(x.created_at) ?? 0, made: time(x.created_at), place: place(orgs, org, x.project?.name), starred: Boolean(x.is_starred), url: `${HOME}/chat/${x.uuid}`, org: org.uuid }
    })
    let none = 0
    const listed = (org: Org) => async function* () {
      const at = `${HOME}/api/organizations/${org.uuid}/chat_conversations`
      for (let from = 0, n = 0; n < 1000; from += FULL - TWICE, n++) {
        let a: Paged<Listed> | Listed[] | null
        try {
          a = await i.json(`${at}_v2?limit=${FULL}&offset=${from}`, { allow: [404] }) ?? await i.json<Listed[]>(`${at}?limit=${FULL}&offset=${from}`)
        } catch (e) {
          // an organisation may be there for programs only, and have no conversations
          if (!n && e instanceof Refused && e.status === 403 && ++none < orgs.length) return
          throw e
        }
        const items = Array.isArray(a) ? a : a?.data
        yield entries(org, items)
        if (!items?.length || !(Array.isArray(a) ? a.length >= FULL : a?.has_more ?? a?.pagination?.has_more)) return
      }
    }
    await conversations<Of>(w as never, NAME, c, {
      lists: orgs.map(listed),
      read: async e => {
        const org = e.org ?? c.of[e.id] ?? orgs[0]!.uuid
        const a = await i.json<Conversation | null>(`${HOME}/api/organizations/${org}/chat_conversations/${encodeURIComponent(e.id)}?tree=True&rendering_mode=messages&render_all_tools=true`, { allow: [404] })
        if (!a) delete c.of[e.id]
        return a && told(a, org)
      },
      keep: () => w.keep(c),
    })
    tell()
    return 'part' as const
  }),
})

/** With more than one organisation, each is named. */
const place = (orgs: Org[], org: Org, project?: string) => [orgs.length > 1 ? org.name : '', project].filter(Boolean).join(' / ')

/** What each project is for, its instructions and the names of its documents. */
async function projects(i: Inside, w: Work<Cursor>, orgs: Org[], c: Cursor): Promise<void> {
  const there = new Set<string>()
  let whole = true
  for (const org of orgs) {
    const at = `${HOME}/api/organizations/${org.uuid}/projects`
    try {
      for (let from = 0, more = true; more && from < 5000; from += FULL) {
        const a = await i.json<Paged<Project> | Project[] | null>(`${at}_v2?limit=${FULL}&offset=${from}`, { allow: [404] }) ?? await i.json<Project[]>(at), all = list<Project>(NAME, 'projects', Array.isArray(a) ? a : a.data)
        more = !Array.isArray(a) && all.length > 0 && Boolean(a.has_more ?? a.pagination?.has_more)
        for (const p of all) {
          if (w.stopped) return
          if (!p.uuid || p.is_starter_project) continue
          const mark = hash(p.updated_at, p.name, p.docs_count, p.files_count, p.is_starred), id = `project:${p.uuid}`
          there.add(p.uuid)
          if (c.projects[p.uuid] === mark) continue
          if (w.wanted(p.name ?? '')) {
            const q = { ...p, ...p.prompt_template === undefined ? await i.json<Project | null>(`${at}/${p.uuid}`, { allow: [403, 404] }) : {} }
            const named = async (what: string) => { const v = await i.json<{ file_name?: string }[] | null>(`${at}/${p.uuid}/${what}`, { allow: [403, 404] }); return Array.isArray(v) ? v.map(d => d?.file_name).filter(Boolean) : [] }
            const files = [...p.docs_count === 0 ? [] : await named('docs'), ...p.files_count === 0 ? [] : await named('files')]
            const text = [q.description, q.prompt_template ? `Instructions:\n${q.prompt_template}` : '', files.length ? `Documents: ${files.join(', ')}` : ''].filter(Boolean).join('\n\n')
            await w.put({ id, kind: 'note', title: q.name || 'Project', url: `${HOME}/project/${p.uuid}`, place: place(orgs, org) || NAME, author: q.creator?.full_name ?? '', created: time(q.created_at), modified: time(q.updated_at), starred: Boolean(q.is_starred), parts: [{ text: text || q.name || 'Project' }] })
          }
          c.projects[p.uuid] = mark
        }
      }
    } catch (e) {
      if (!(e instanceof Refused || e instanceof Changed)) throw e
      whole = false
      if (!(e instanceof Refused && e.status === 403 && orgs.length > 1)) w.warn(`The projects of ${NAME} could not be read. ${e.message}`)
    }
  }
  if (whole) for (const id of Object.keys(c.projects)) if (!there.has(id)) { await w.gone(`project:${id}`); delete c.projects[id] }
  c.asked = Date.now()
  await w.keep(c)
}

/** What was said, along the branch that Claude shows, with the documents that Claude made in it. */
export function told(a: Conversation, org: string): Told {
  if (!Array.isArray(a.chat_messages)) throw new Changed(NAME, 'a conversation')
  const all = new Map(a.chat_messages.map(m => [m.uuid, m])), way: Said[] = []
  for (let m = all.get(a.current_leaf_message_uuid ?? '') ?? a.chat_messages.at(-1); m && !way.includes(m); m = all.get(m.parent_message_uuid ?? '')) way.unshift(m)

  const turns: Turn[] = [], made = new Map<string, { title: string; text: string; turn: Turn | null }>()
  for (const m of way) {
    const me = m.sender === 'human'
    if (!me && m.sender !== 'assistant') continue
    const blocks = Array.isArray(m.content) ? m.content : [], said = blocks.filter(b => b?.type === 'text' && b.text?.trim()).map(b => b.text!.trim()), files = m.files ?? []
    const t: Turn = {
      who: me ? 'me' : 'them', at: time(m.created_at),
      text: [
        said.join('\n\n') || (blocks.length ? '' : m.text ?? ''),
        // a long text that was pasted is kept beside the message
        ...(m.attachments ?? []).filter(f => f?.extracted_content).map(f => `${f.file_name || 'Pasted text'}:\n${f.extracted_content!.slice(0, LONG)}`),
        files.some(f => f?.file_kind !== 'image') ? `Files: ${files.filter(f => f?.file_kind !== 'image').map(f => f.file_name).filter(Boolean).join(', ')}` : '',
      ].filter(Boolean).join('\n\n'),
      pictures: files.filter(f => f?.file_kind === 'image' && f.file_uuid).map(f => ({ name: f.file_uuid!, url: `${HOME}/api/organizations/${org}/files/${f.file_uuid}/contents`, words: words(f.file_name) })),
    }
    for (const b of blocks) if (b?.type === 'tool_use' && b.input && typeof b.input === 'object') write(made, b.name ?? '', b.input, t)
    turns.push(t)
  }
  for (const d of made.values()) {
    if (!d.turn || !d.text) continue
    // of a page, what it says rather than how it is built
    const page = /\.html?$/i.test(d.title) || /^\s*<(!doctype|html|head|title|body|div|main)\b/i.test(d.text), title = page && /<title>([^<]+)<\/title>/i.exec(d.text)?.[1]?.trim()
    d.turn.text += `\n\n${title || d.title}:\n${((page && plain(d.text.replace(/<title>[^<]*<\/title>/i, ''))) || d.text).slice(0, LONG)}`
  }
  return { title: a.name ?? undefined, turns }
}

/** Follows how Claude writes a document: made, changed in places, and at last shown to the user in this turn. */
function write(made: Map<string, { title: string; text: string; turn: Turn | null }>, tool: string, x: Record<string, unknown>, turn: Turn): void {
  const s = (...names: string[]) => { for (const n of names) if (typeof x[n] === 'string') return x[n]; return '' }
  const change = (d: { text: string }) => { const old = s('old_str', 'old_string'), now = s('new_str', 'new_string'); if (old) d.text = x.replace_all === true ? d.text.replaceAll(old, now) : d.text.replace(old, () => now) }
  const base = (path: string) => path.split('/').at(-1) ?? path
  if (tool === 'artifacts') {
    // in older conversations the document itself is in the call
    const d = made.get(s('id')) ?? { title: '', text: '', turn }
    if (s('title')) d.title = s('title')
    if (s('command') === 'update') change(d); else d.text = s('content') || d.text
    d.title ||= 'Artifact'
    d.turn = turn
    made.set(s('id'), d)
    return
  }
  const path = s('file_path', 'path'), d = made.get(path)
  if (/^(Write|create_file)$/.test(tool) && path) made.set(path, { title: base(path), text: s('content', 'file_text'), turn: d?.turn ?? null })
  else if (/^(Edit|str_replace)$/.test(tool) && d) change(d)
  else if (tool === 'Artifact' && d) { d.turn = turn; if (s('title')) d.title = s('title') }
  else if (/^(present_files|SendUserFile)$/.test(tool)) for (const p of [x.filepaths, x.files].flat()) for (const [at, f] of made) if (typeof p === 'string' && (at === p || base(at) === base(p))) f.turn = turn
}
