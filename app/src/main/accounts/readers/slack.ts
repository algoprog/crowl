import { type Chat, type Item, ME, type Message, type Shown, type Work, putTalks, reader, time, unescape } from '../service'
import { Later, SignedOut, type Web } from '../web'

interface Team { id: string; name: string; url: string; token: string; user_id: string }
interface Conversation { id: string; name?: string; is_im?: boolean; is_mpim?: boolean; user?: string; topic?: { value: string }; purpose?: { value: string } }
interface Person { id: string; name: string; deleted?: boolean; real_name?: string; profile?: { display_name?: string; real_name?: string } }
interface File { id: string; name?: string | null; title?: string; mimetype?: string; size?: number; mode?: string; permalink?: string; url_private?: string; thumb_1024?: string; thumb_960?: string; thumb_720?: string; thumb_480?: string; created?: number }
interface Block { type?: string; text?: string | { text?: string }; elements?: Block[]; fields?: { text?: string }[]; user_id?: string; url?: string; name?: string }
interface Said {
  ts: string; user?: string; username?: string; bot_profile?: { name?: string }; subtype?: string; text?: string; thread_ts?: string; reply_count?: number; latest_reply?: string
  files?: File[]; blocks?: Block[]; attachments?: { title?: string; text?: string; fallback?: string; author_name?: string; from_url?: string; fields?: { title?: string; value?: string }[] }[]
}
type Ok = { ok: boolean; error?: string; response_metadata?: { next_cursor?: string }; has_more?: boolean }

interface Seen {
  /** Where the last conversation starts, and the newest message. */
  from: string
  last: string
  /** When threads were last looked at again, and the last answer in each of late. */
  looked: number
  threads: Record<string, string>
}
interface Cursor { chats: Record<string, Seen>; people: Record<string, string> }
type W = Work<Cursor>

const HOUR = 3_600_000, DAY = 24 * HOUR
/** Answers are still looked for in threads that are this old. */
const LATE = 7 * DAY
/** Messages about the channel itself. */
const NOISE = new Set(['channel_join', 'channel_leave', 'channel_topic', 'channel_purpose', 'channel_name', 'channel_archive', 'channel_unarchive', 'group_join', 'group_leave', 'group_topic', 'group_purpose', 'group_name', 'bot_add', 'bot_remove', 'pinned_item', 'reminder_add', 'tombstone', 'huddle_thread', 'channel_convert_to_private'])
const DOCUMENT = /\.(pdf|docx?|pptx?|xlsx?|odt|ods|odp|rtf|txt|md|csv|epub|pages|key|numbers|html?|ipynb)$/i

/** The page of Slack's own app that keeps who is signed in where. This one is light. */
const PAGE = 'https://app.slack.com/robots.txt'

/** Every workspace signed in to in this window. */
async function teams(web: Web): Promise<Team[]> {
  if (!await web.window.cookie('https://app.slack.com', 'd')) throw new SignedOut()
  const kept = await web.window.run<string | null>(PAGE, "localStorage.getItem('localConfig_v2')")
  const all = Object.values((JSON.parse(kept ?? '{}') as { teams?: Record<string, Team> }).teams ?? {})
  return all.filter(t => t.token?.startsWith('xox') && t.url)
}

async function ask<T>(web: Web, t: Team, method: string, form: Record<string, string> = {}): Promise<T & Ok> {
  const a = await web.json<T & Ok>(new URL(`/api/${method}`, t.url).href, { form: { token: t.token, ...form } })
  if (a.ok) return a
  if (/^(invalid_auth|not_authed|token_revoked|token_expired|account_inactive|two_factor_setup_required)$/.test(a.error ?? '')) throw new SignedOut()
  if (a.error === 'ratelimited' || a.error === 'rate_limited') throw new Later('Slack asks for a longer pause. Crowler goes on later.')
  throw new Refusal(a.error ?? 'no reason given')
}
class Refusal extends Error {}

/** Every page of a list. */
async function all<T>(web: Web, t: Team, method: string, key: string, form: Record<string, string>, most = Infinity): Promise<T[]> {
  const got: T[] = []
  for (let cursor = ''; ;) {
    const a = await ask<Record<string, T[]>>(web, t, method, { ...form, ...(cursor ? { cursor } : {}) })
    got.push(...(a[key] as T[] | undefined ?? []))
    cursor = a.response_metadata?.next_cursor ?? ''
    if (!cursor || got.length >= most) return got
  }
}

export const slack = reader<Cursor>({
  id: 'slack', name: 'Slack', about: 'Channels, threads and direct messages, with files and pictures', home: 'https://slack.com', colour: '#4a154b', version: 1, pause: 1100,
  window: { start: 'https://app.slack.com/client', hosts: /(^|\.)slack\.com$/ },
  async who(web) {
    const t = await teams(web)
    if (!t.length) return null
    await ask(web, t[0]!, 'auth.test')
    return { name: t.length > 3 ? `${t[0]!.name} and ${t.length - 1} more` : t.map(x => x.name).join(', '), me: '' }
  },

  async read(w) {
    const mine = await teams(w.web)
    if (!mine.length) throw new SignedOut()
    const c: Cursor = w.cursor ?? { chats: {}, people: {} }
    for (const t of mine) if (w.wanted(t.name) || w.account.keep.length) await workspace(w, t, c)
    return 'part'
  },
})

async function workspace(w: W, t: Team, c: Cursor): Promise<void> {
  const names = new Names(w, t, c)
  if (!Object.keys(c.people).some(k => k.startsWith(`${t.id}/`))) await names.learn()
  const chats = await all<Conversation>(w.web, t, 'users.conversations', 'channels', { types: 'public_channel,private_channel,mpim,im', exclude_archived: 'false', limit: '200' })
  // what Slack's own app asks to know where something is new; without it every chat is looked at
  let latest: Map<string, string> | null = null
  try {
    const n = await ask<Record<'channels' | 'mpims' | 'ims', { id: string; latest?: string }[]>>(w.web, t, 'client.counts')
    latest = new Map([...n.channels ?? [], ...n.mpims ?? [], ...n.ims ?? []].map(x => [x.id, x.latest ?? '0']))
  } catch (e) { if (!(e instanceof Refusal)) throw e }

  const now = Date.now()
  const todo: { chat: Conversation; seen: Seen | undefined; again: boolean }[] = []
  for (const chat of chats) {
    const seen = c.chats[`${t.id}/${chat.id}`], at = latest?.get(chat.id)
    const again = seen !== undefined && Number(seen.last) * 1000 > now - LATE && now - seen.looked > 6 * HOUR
    if (!seen || again || at === undefined || Number(at) > Number(seen.last)) todo.push({ chat, seen, again })
  }
  // where people talked last comes first
  todo.sort((a, b) => Number(latest?.get(b.chat.id) ?? 0) - Number(latest?.get(a.chat.id) ?? 0))
  for (const [n, { chat, seen, again }] of todo.entries()) {
    if (w.stopped) return
    w.progress(n, todo.length)
    const as = await names.chat(chat)
    if (!w.wanted(as.name, t.name)) continue
    try {
      c.chats[`${t.id}/${chat.id}`] = await conversation(w, t, names, chat, as, seen, again)
    } catch (e) {
      if (!(e instanceof Refusal)) throw e
      w.warn(`A channel of ${t.name} could not be read (${e.message}).`)
      continue
    }
    await w.keep(c)
  }
}

async function conversation(w: W, t: Team, names: Names, chat: Conversation, as: Chat, seen: Seen | undefined, again: boolean): Promise<Seen> {
  const late = (Date.now() - LATE) / 1000, start = w.since ? w.since / 1000 : 0
  const from = seen ? (again ? Math.min(Number(seen.from), late) : Number(seen.from)) : start
  const all: Said[] = []
  for (let cursor = ''; ;) {
    const a = await ask<{ messages: Said[] }>(w.web, t, 'conversations.history', { channel: chat.id, limit: '200', inclusive: 'true', oldest: from.toFixed(6), ...(cursor ? { cursor } : {}) })
    all.push(...a.messages)
    cursor = a.has_more ? a.response_metadata?.next_cursor ?? '' : ''
    if (!cursor || w.stopped) break
  }
  // the newest came first: what is older is missing when it was stopped, so nothing is kept of it yet
  if (w.stopped) return seen ?? { from: String(start), last: '0', looked: 0, threads: {} }

  const threads: Record<string, string> = {}
  const own: Message[] = [], files: [Said, File][] = []
  for (const m of all) {
    if (NOISE.has(m.subtype ?? '') || (m.thread_ts && m.thread_ts !== m.ts && m.subtype !== 'thread_broadcast')) continue
    files.push(...documents(m))
    if (!m.reply_count) { own.push(await message(names, t, m)); continue }
    // a thread is a talk of its own, with the message it began with
    threads[m.ts] = m.latest_reply ?? ''
    if (seen?.threads[m.ts] === threads[m.ts]) continue
    const said = await everything(w, t, chat.id, m.ts)
    files.push(...said.slice(1).flatMap(documents))
    const thread: Chat = { ...as, id: `${as.id}/${m.ts}`, group: true, url: x => link(t, chat.id, x.id, m.ts) }
    await putTalks(w, thread, await Promise.all(said.filter(x => !NOISE.has(x.subtype ?? '')).map(x => message(names, t, x))))
  }
  // conversations are cut from where the last one began; what is before that was handed in already
  const fresh = seen ? own.filter(m => Number(m.id) >= Number(seen.from)) : own
  // the message it began with was deleted, or became a thread
  if (seen && Number(seen.from) > start && !fresh.some(m => m.id === seen.from)) await w.gone(`${as.id}:${seen.from}`)
  const last = await putTalks(w, as, fresh)
  await shared(w, t, names, chat, as, files)
  const newest = all[0]?.ts
  const kept = Object.entries({ ...seen?.threads, ...threads }).filter(([ts]) => Number(ts) > late - LATE / 1000)
  return { from: last?.id ?? seen?.from ?? String(start), last: newest && Number(newest) > Number(seen?.last ?? 0) ? newest : seen?.last ?? '0', looked: again || !seen ? Date.now() : seen.looked, threads: Object.fromEntries(kept) }
}

const everything = (w: W, t: Team, channel: string, ts: string) => all<Said>(w.web, t, 'conversations.replies', 'messages', { channel, ts, limit: '200' }, 2000)

/** Documents people shared, each an item of its own. */
async function shared(w: W, t: Team, names: Names, chat: Conversation, as: Chat, files: [Said, File][]): Promise<void> {
  const had = await w.known(files.map(([, f]) => `file:${f.id}`))
  for (const [m, f] of files) {
    const id = `file:${f.id}`, version = `${f.created ?? 0} ${f.title}`
    if (had.get(id) === version) { await w.same(id); continue }
    const who = m.user ? await names.person(m.user) : '', name = f.name || f.title || 'file'
    const file = await w.file(`${f.id}/${name.replaceAll('/', '-')}`, f.url_private!)
    const item: Item = { id, title: f.title || name, url: f.permalink ?? link(t, chat.id, m.ts), place: `${as.place} / ${as.group ? as.name : 'Direct messages'}`, author: who, people: [...new Set([who, ...as.people])].filter(Boolean), created: time((f.created ?? Number(m.ts)) * 1000), version, text: text(names, m), extra: { name } }
    await w.put(file ? { ...item, file } : { ...item, kind: 'file' })
  }
}
const documents = (m: Said): [Said, File][] => (m.files ?? []).filter(f => f.mode !== 'tombstone' && f.url_private && !f.mimetype?.startsWith('image/') && DOCUMENT.test(f.name ?? '') && (f.size ?? 0) < 25 << 20).map(f => [m, f])

const link = (t: Team, channel: string, ts: string, thread?: string) => `${t.url.replace(/\/$/, '')}/archives/${channel}/p${ts.replace('.', '')}${thread && thread !== ts ? `?thread_ts=${thread}&cid=${channel}` : ''}`

async function message(names: Names, t: Team, m: Said): Promise<Message> {
  await names.meet(m)
  const pictures: Shown[] = (m.files ?? []).filter(f => f.mimetype?.startsWith('image/')).flatMap(f => {
    const url = f.thumb_1024 ?? f.thumb_960 ?? f.thumb_720 ?? ((f.size ?? 0) < 8 << 20 ? f.url_private : undefined) ?? f.thumb_480
    return url ? [{ name: `${f.id}.png`, url, words: f.title && !/^(image|img|screenshot)?[\s_\-.\d]*(\.\w+)?$/i.test(f.title) ? f.title : '' }] : []
  })
  return { id: m.ts, at: Number(m.ts) * 1000, who: m.user === t.user_id ? ME : m.user ? names.known(m.user) : m.username ?? m.bot_profile?.name ?? '', text: text(names, m), ...(pictures.length ? { pictures } : {}) }
}

/** What a message says, as people read it. */
function text(names: Names, m: Said): string {
  const own = m.text || (m.blocks ?? []).map(b => flat(names, b)).join('\n')
  const more = (m.attachments ?? []).map(a => [a.author_name, a.title, a.text || (a.title ? '' : a.fallback), ...(a.fields ?? []).map(f => `${f.title ?? ''}: ${f.value ?? ''}`)].filter(Boolean).join('\n').slice(0, m.user ? 300 : 2000))
  return [own, ...more, ...(m.files ?? []).filter(f => !f.mimetype?.startsWith('image/')).map(f => f.title || f.name || '')].filter(Boolean).map(s => said(names, s)).join('\n')
}
function flat(names: Names, b: Block): string {
  if (b.type === 'user') return `<@${b.user_id}>`
  if (b.type === 'emoji') return `:${b.name}:`
  const inner = (b.elements ?? []).map(e => flat(names, e)).join(/^(rich_text|actions|context)$/.test(b.type ?? '') ? '\n' : '')
  return [typeof b.text === 'string' ? b.text : b.text?.text, ...(b.fields ?? []).map(f => f.text), inner, b.type === 'link' && !b.text ? b.url : ''].filter(Boolean).join('\n')
}
/** Slack writes names and links in pointed brackets. */
const said = (names: Names, s: string) => unescape(s.replace(/<([^<>]+)>/g, (_all, x: string) => {
  const [what = '', label] = x.split('|')
  if (what.startsWith('@')) return `@${label ?? names.known(what.slice(1))}`
  if (what.startsWith('#')) return `#${label || 'channel'}`
  if (what.startsWith('!')) return what.startsWith('!date') || what.startsWith('!subteam') ? label ?? '' : `@${what.slice(1)}`
  const url = what.replace(/^mailto:/, '')
  return label && label !== url && !url.endsWith(label) ? `${label} (${url})` : url
}))

/** The names of the people in a workspace. */
class Names {
  readonly #w: W
  readonly #t: Team
  readonly #c: Cursor
  constructor(w: W, t: Team, c: Cursor) { this.#w = w; this.#t = t; this.#c = c }

  #keep(p: Person): string { return this.#c.people[`${this.#t.id}/${p.id}`] = p.profile?.display_name || p.profile?.real_name || p.real_name || p.name }
  /** The first few thousand at once; whoever is met later is asked for by name. */
  async learn(): Promise<void> {
    for (const p of await all<Person>(this.#w.web, this.#t, 'users.list', 'members', { limit: '1000' }, 4000)) { this.#keep(p); this.#c.people[`${this.#t.id}/@${p.name}`] = this.known(p.id) }
  }
  known(id: string): string { return this.#c.people[`${this.#t.id}/${id}`] ?? 'someone' }
  async person(id: string): Promise<string> {
    const key = `${this.#t.id}/${id}`
    return this.#c.people[key] ?? await (this.#asked.get(id) ?? this.#ask(id, key))
  }
  readonly #asked = new Map<string, Promise<string>>()
  #ask(id: string, key: string): Promise<string> {
    const p = ask<{ user: Person }>(this.#w.web, this.#t, 'users.info', { user: id }).then(a => this.#keep(a.user), e => { if (!(e instanceof Refusal)) throw e; return this.#c.people[key] = 'someone' })
    this.#asked.set(id, p)
    return p
  }
  /** Everyone who writes or is named in a message. */
  async meet(m: Said): Promise<void> { for (const id of new Set([m.user, ...[...(m.text ?? '').matchAll(/<@(\w+)/g)].map(x => x[1])])) if (id) await this.person(id) }

  async chat(c: Conversation): Promise<Chat> {
    const t = this.#t, url = (m: Message) => link(t, c.id, m.id)
    if (c.is_im) { const who = c.user === t.user_id ? 'Notes to self' : await this.person(c.user ?? ''); return { id: c.id, name: who, group: false, people: c.user === t.user_id ? [] : [who], url, place: t.name } }
    if (c.is_mpim) {
      const people = (c.name ?? '').replace(/^mpdm-|-\d+$/g, '').split('--').map(n => this.#c.people[`${t.id}/@${n}`] ?? n).filter(n => n && n !== this.known(t.user_id))
      return { id: c.id, name: people.join(', '), group: true, people, url, place: t.name }
    }
    return { id: c.id, name: `#${c.name ?? 'channel'}`, group: true, people: [], url, place: t.name }
  }
}
