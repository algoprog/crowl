import { type Turn, reader, time } from '../service'
import { Refused, SignedOut } from '../web'
import { type Entry, type Kept, type Told, conversations } from './assistants'
import { Changed, lenient, list, open } from './form'
import { Inside, inside } from './inside'
import { DAY, unique, words } from './some'

interface Session { accessToken?: string; user?: { id?: string; name?: string; email?: string }; account?: { id?: string; structure?: string; planType?: string } }
interface Listed { id: string; title?: string | null; create_time?: string | number; update_time?: string | number; is_starred?: boolean | null; is_archived?: boolean; pinned_time?: string | null; gizmo_id?: string | null; is_temporary_chat?: boolean }
type Part = string | { content_type?: string; asset_pointer?: string; text?: string }
interface Said {
  id: string; author?: { role?: string }; create_time?: number | null; recipient?: string; content?: { content_type?: string; parts?: Part[]; text?: string }
  metadata?: {
    is_visually_hidden_from_conversation?: boolean; is_thinking_preamble_message?: boolean; model_dil_v2?: unknown; image_gen_title?: string | null
    attachments?: { id: string; name?: string; mime_type?: string }[]; writing_blocks?: Record<string, { content?: string }> | null; content_references?: { matched_text?: string; alt?: string | null }[]
  }
}
interface Conversation { title?: string | null; current_node?: string | null; mapping?: Record<string, { parent?: string | null; children?: string[]; message?: Said | null }> }
interface Gizmo { gizmo?: { id?: string; display?: { name?: string } | null; gizmo?: Gizmo['gizmo'] }; conversations?: { items?: Listed[] } | null }
interface Cursor extends Kept {
  /** Projects and custom GPTs by their ids. Empty: it has no name for this user. */
  names: Record<string, string>
}

const NAME = 'ChatGPT', HOME = 'https://chatgpt.com', API = `${HOME}/backend-api`, PAGE = `${HOME}/robots.txt`, ONLY = /^chatgpt\.com$/
const PROJECT = /^g-p-/
/** Seconds or a date. */
const when = (t: string | number | null | undefined) => (typeof t === 'number' ? t * 1000 : time(t))

export const chatgpt = reader<Cursor>({
  id: 'chatgpt', name: NAME, about: 'Your conversations with ChatGPT, with their pictures, projects and GPTs', home: HOME, colour: '#0d0d0d', version: 1, pause: 800,
  window: { start: `${HOME}/auth/login`, hosts: ONLY, forbids: true },
  async who(web) {
    const s = await new Inside(NAME, PAGE, web.window).json<Session>(`${HOME}/api/auth/session`)
    if (!s?.accessToken) return null
    // the same person can have a workspace beside the account of their own: each is an account here
    const team = s.account?.structure === 'workspace' && s.account.id
    return { name: `${s.user?.email || s.user?.name || NAME}${team ? ` (${s.account!.planType || 'workspace'})` : ''}`, me: [s.user?.id, team].filter(Boolean).join(' ') }
  },

  read: own => inside(own as never, NAME, PAGE, 2500, async i => {
    const s = await i.json<Session>(`${HOME}/api/auth/session`)
    if (!s?.accessToken) throw new SignedOut()
    // without it, ChatGPT answers with empty lists
    i.sign(ONLY, { authorization: `Bearer ${s.accessToken}` })
    const { w, tell } = lenient(own, NAME, async id => {
      const a = await i.json<{ status?: string; download_url?: string } | null>(`${API}/files/download/${encodeURIComponent(id)}?inline=false`, { allow: [403, 404, 410, 422] }).catch(e => { if (e instanceof Refused) return null; throw e })
      return a?.status === 'success' && /^https:\/\/([\w-]+\.)*(chatgpt\.com|openai\.com|oaiusercontent\.com)\//.test(a.download_url ?? '') ? a.download_url! : null
    })
    const c: Cursor = { chats: {}, looked: 0, names: {}, ...w.cursor }
    const all = Date.now() - c.looked > DAY, late: Listed[] = []
    if (all) c.names = {}
    try { late.push(...await projects(i, c)) } catch (e) {
      if (!(e instanceof Refused || e instanceof Changed)) throw e
      w.warn(`The projects of ${NAME} could not be read. Their conversations are read as far as the list of all shows them.`)
    }
    const entries = async (v: unknown): Promise<Entry[]> => {
      const got = list<Listed>(NAME, 'the list of conversations', v).filter(x => x.id && !x.is_temporary_chat)
      for (const id of unique(got.map(x => x.gizmo_id))) if (!(id in c.names)) c.names[id] = await called(i, id)
      return got.map(x => ({ id: x.id, title: x.title ?? '', at: when(x.update_time) ?? when(x.create_time) ?? 0, made: when(x.create_time), place: c.names[x.gizmo_id ?? ''] ?? '', starred: Boolean(x.is_starred || x.pinned_time), url: `${HOME}/c/${x.id}` }))
    }
    const listed = (more: string) => async function* () {
      // "total" is not the number of conversations: a page that is not full is the last
      for (let from = 0, n = 100; n >= 100; from += n) {
        const a = await i.json<{ items?: unknown[] }>(`${API}/conversations?offset=${from}&limit=100&order=updated${more}`)
        n = a?.items?.length ?? 0
        yield await entries(a?.items)
      }
    }
    // those of a project are not always in the lists above: its last ones come with its name, and all of them once a day
    const within = (project: string) => async function* () {
      for (let at: string | number | null | undefined = 0, n = 0; at !== null && at !== undefined && n < 200; n++) {
        const a: { items?: unknown[]; cursor?: string | number | null } | null = await i.json(`${API}/gizmos/${project}/conversations?cursor=${encodeURIComponent(at)}&limit=50&owned_only=true`, { allow: [403, 404, 422] })
        if (!a?.items) return
        yield await entries(a.items.map(x => ({ ...x as Listed, gizmo_id: (x as Listed).gizmo_id ?? project })))
        at = a.items.length ? a.cursor : null
      }
    }
    await conversations(w as never, NAME, c, {
      lists: [listed(''), listed('&is_archived=true'), async function* () { yield await entries(late) }, ...(all ? Object.keys(c.names).filter(id => PROJECT.test(id)).map(within) : [])],
      read: async e => { const a = await i.json<Conversation | null>(`${API}/conversation/${encodeURIComponent(e.id)}`, { allow: [404] }); return a && told(a) },
      keep: () => w.keep(c),
    })
    tell()
    return 'part' as const
  }),
})

/** Learns the names of the projects, and gives the last conversations of each. */
async function projects(i: Inside, c: Cursor): Promise<Listed[]> {
  const seen = new Set<unknown>(), last: Listed[] = []
  for (let at: string | number | null = null; !seen.has(at) && seen.size < 50;) {
    seen.add(at)
    const a: { items?: Gizmo[]; cursor?: string | number | null } = await i.json(`${API}/gizmos/snorlax/sidebar?conversations_per_gizmo=5${at === null ? '' : `&cursor=${encodeURIComponent(at)}`}`)
    for (const g of list<Gizmo>(NAME, 'projects', a?.items)) {
      const p = g.gizmo?.gizmo ?? g.gizmo
      if (!p?.id) continue
      c.names[p.id] = p.display?.name ?? ''
      last.push(...(g.conversations?.items ?? []).map(x => ({ ...x, gizmo_id: x.gizmo_id ?? p.id! })))
    }
    at = a.cursor ?? null
    if (at === null) break
  }
  return last
}
async function called(i: Inside, id: string): Promise<string> {
  const g = await i.json<Gizmo | null>(`${API}/gizmos/${encodeURIComponent(id)}`, { allow: [403, 404, 422] }).catch(e => { if (e instanceof Refused) return null; throw e })
  return (g?.gizmo?.gizmo ?? g?.gizmo)?.display?.name ?? ''
}

/** What was said, along the branch that ChatGPT shows. */
export function told(a: Conversation): Told {
  const nodes = a.mapping
  if (!nodes || typeof nodes !== 'object') throw new Changed(NAME, 'a conversation')
  let at: string | null | undefined = a.current_node && nodes[a.current_node] ? a.current_node : Object.keys(nodes).findLast(id => !nodes[id]?.children?.length)
  const way: Said[] = [], been = new Set<string>()
  for (; at && nodes[at] && !been.has(at); at = nodes[at]!.parent) { been.add(at); if (nodes[at]!.message) way.unshift(nodes[at]!.message!) }

  const turns: Turn[] = [], canvas = new Map<string, Turn>()
  for (const m of way) {
    const role = m.author?.role, x = m.metadata ?? {}, kind = m.content?.content_type ?? ''
    if (x.is_visually_hidden_from_conversation || x.is_thinking_preamble_message || role === 'system' || !/^(user|assistant|tool)$/.test(role ?? '')) continue
    const parts = Array.isArray(m.content?.parts) ? m.content.parts : [], date = when(m.create_time)
    if (role === 'assistant' && /^canmore\.(create|update)_textdoc$/.test(m.recipient ?? '')) {
      const said = text(parts) || m.content?.text, v = open<{ name?: string; content?: string; updates?: { pattern?: string; replacement?: string }[] }>(said)
      // a canvas that is written anew takes the place of the one before; small changes in it are not followed
      const now = v?.content ?? v?.updates?.find(u => u.pattern === '.*')?.replacement, before = [...canvas.keys()].at(-1), name = v?.name ?? before ?? 'Canvas'
      if (!now) continue
      const old = canvas.get(name)
      if (old) old.text = ''
      const t: Turn = { who: 'them', at: date, text: `${name}:\n${now}` }
      canvas.set(name, t)
      turns.push(t)
      continue
    }
    if ((m.recipient ?? 'all') !== 'all' || !/^(text|multimodal_text)$/.test(kind)) continue
    const pictures = parts.flatMap(p => { const id = typeof p === 'object' && p?.content_type === 'image_asset_pointer' ? /^[a-z-]+:\/\/([\w-]+)/i.exec(p.asset_pointer ?? '')?.[1] : undefined; return id ? [{ name: id, url: id, words: x.image_gen_title ?? words(x.attachments?.find(f => f.id === id)?.name) }] : [] })
    // what a tool answers is for the model. Only the pictures it made are for the user.
    if (role === 'tool') { if (pictures.length) turns.push({ who: 'them', text: '', at: date, pictures }); continue }
    const files = (x.attachments ?? []).filter(f => f.name && !f.mime_type?.startsWith('image/')).map(f => f.name)
    turns.push({ who: role === 'user' ? 'me' : 'them', at: date, pictures, text: [role === 'user' ? text(parts) : clean(text(parts), x), files.length ? `Files: ${files.join(', ')}` : ''].filter(Boolean).join('\n') })
  }
  return { title: a.title ?? undefined, turns }
}
/** The parts that are words, those spoken too. */
const text = (parts: Part[]) => parts.map(p => (typeof p === 'string' ? p : p?.content_type === 'audio_transcription' ? p.text ?? '' : '')).filter(Boolean).join('\n').trim()

/** An answer without the marks that only ChatGPT's page knows how to show. */
function clean(s: string, x: NonNullable<Said['metadata']>): string {
  for (const r of x.content_references ?? []) if (r.matched_text && r.alt && /^[\ue200-\ue206]/.test(r.matched_text)) s = s.replaceAll(r.matched_text, r.alt)
  s = s.replace(/\ue200[^\ue201]*\ue201/g, '')
    // a text to work on: what the user changed in it is kept beside the answer
    .replace(/<WritingBlock\b([^>]*)>([\s\S]*?)<\/WritingBlock>/g, (_, a: string, inside: string) => x.writing_blocks?.[/\bid="([^"]*)"/.exec(a)?.[1] ?? '']?.content ?? inside)
    .replace(/<Entity\b[^>]*?\bvalue="([^"]*)"[^>]*>/g, '$1').replace(/<(FileCite|Cite|AsyncImage)\b[^>]*\/>/g, '')
  // an answer laid out as a small page
  if (x.model_dil_v2) s = s.replace(/<svg\b[\s\S]*?<\/svg>/g, '').replace(/<\/?(row|col|box|text|button|icon|caption|CodeBlock)\b(?:[^>"{]|"[^"]*"|\{[^}]*\})*>/g, '\n').replace(/\n{3,}/g, '\n\n')
  return s.trim()
}
