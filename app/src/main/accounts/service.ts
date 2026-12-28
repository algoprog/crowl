import { createHash } from 'node:crypto'
import type { Account, Kind } from '@shared/types'
import type { Web } from './web'

/** A piece of an item: some text, or a picture kept before (`Work.picture`) with the words that belong to it. */
export interface Piece { text?: string; place?: string; picture?: string; page?: boolean }

/** An item as it is handed to the engine. Times are milliseconds since 1970. */
export interface Item {
  /** Its name in this service, the same each time. */
  id: string
  kind?: Kind
  title: string
  /** What opens it. */
  url?: string
  /** Where it is, for people: a channel, a project, a workspace. */
  place?: string
  author?: string
  /** Everyone in it, the author too. */
  people?: string[]
  created?: number | undefined
  modified?: number | undefined
  /** Changes whenever the item does. Left out, one is made of all it says. */
  version?: string
  starred?: boolean
  text?: string
  parts?: Piece[]
  /** The name of a document kept with `Work.file`: it is read, and what is in it added. `kind` can then be left out. */
  file?: string
  /** Small facts for the preview: status, project, number of messages. */
  extra?: Record<string, unknown>
}

/** Where a picture or a document is fetched, or what gets it, for services that hand them out in another way. */
export type From = string | (() => Promise<Uint8Array | null>)

/** What a reader works with. */
export interface Work<Cursor = unknown> {
  account: Account
  web: Web
  /** What the last reading left with `keep`; null the first time, or when the reader's `version` went up. */
  cursor: Cursor | null
  /** The user wants nothing older than this. 0: everything. */
  since: number
  /** The key the user pasted, for services read with one. */
  key: string
  /** Which of these are kept already, with their versions: what did not change need not be fetched. */
  known(ids: string[]): Promise<Map<string, string>>
  put(...items: Item[]): Promise<void>
  /** Still there and not changed. */
  same(...ids: string[]): Promise<void>
  /** No longer there. */
  gone(...ids: string[]): Promise<void>
  /** Fetches a picture and keeps it. Gives its name for a piece; null when it cannot be had or is too small to say anything. */
  picture(name: string, from: From): Promise<string | null>
  /** Fetches a document and keeps it for `Item.file`. The name ends with that of the file: "F123/plan.pdf". */
  file(name: string, from: From): Promise<string | null>
  /** Where to go on from next time. What was put before this is safe then. */
  keep(cursor: Cursor): Promise<void>
  progress(done: number, all: number): void
  /** Something could not be read: said to the user, and the reading goes on. Never with what is in it. */
  warn(what: string): void
  /** False for what the user left out, or did not name when only some are wanted: a channel, a project. */
  wanted(...names: string[]): boolean
  /** True when the reader should end now, with what it has. */
  readonly stopped: boolean
}

export interface Who {
  /** As the user knows this account: "ann on GitHub", "Acme". */
  name: string
  /** The service's own name for this person here, the same at each sign-in. */
  me: string
  /** Kept with the account and handed back in `account.with`: a site's address, a number. Never a key. */
  with?: Record<string, unknown>
}

/** Typed beside a key: `server` as "https://git.example.org", or "https://example.org/git" when it is in a folder there. */
export interface Beside { server: string; address: string }

/** One online service. */
export interface Reader {
  id: string
  name: string
  /** What is read, in a few words. */
  about: string
  /** Its front page, and a colour of its own. */
  home: string
  colour: string
  /** Goes up when items have to be made again from the start. */
  version: number
  /** Signed in to in a window of its own. */
  window?: {
    start: string
    /** Hosts of the service itself: only there it is asked who signed in (`who`). */
    hosts: RegExp
    /** Its terms let no program read an account, not even one's own. The user hears that before signing in. */
    forbids?: boolean
  }
  /** Or read with a key the user makes for Crowler: the steps to get one, and the page where. */
  key?: {
    steps: string[]
    link?: string
    label?: string
    /** Everyone has a server of their own: an example of its address. */
    server?: string
    /** The server when none is typed. */
    usual?: string
    /** Something else goes with the key: a mail address, a name, a second key. An example of it, and what it is called. */
    address?: string
    called?: string
  }
  /** Milliseconds between two requests. Gentle: people use the same service at the same time. */
  pause: number
  /** Who is signed in, or whose key this is. Null: nobody yet. What was typed beside the key is in `account.with` later. */
  who(web: Web, key: string, typed: Beside): Promise<Who | null>
  /** 'whole': everything there is was put or named; whatever else is kept of this account is gone from it. */
  read(w: Work<never>): Promise<'whole' | 'part'>
}

/** What handing in needs, whatever the reader keeps for itself. */
export type Hands = Pick<Work, 'known' | 'same' | 'put' | 'picture'>

/** Keeps the type of the cursor inside a reader. */
export const reader = <C>(r: Omit<Reader, 'read'> & { read(w: Work<C>): Promise<'whole' | 'part'> }): Reader => r as unknown as Reader

export const hash = (...parts: unknown[]) => createHash('sha1').update(JSON.stringify(parts)).digest('hex').slice(0, 16)

// ---- chats

export interface Message {
  id: string
  at: number
  /** `ME` for the user. */
  who: string
  text: string
  pictures?: Shown[]
  starred?: boolean
}
/** A picture in a message: the name it is kept under, where it is, and words about it. */
export interface Shown { name: string; url: string; words?: string }
export interface Chat {
  id: string
  name: string
  group: boolean
  /** Everyone in it but the user. */
  people: string[]
  /** What opens it, or opens it at a message. */
  url: string | ((first: Message) => string)
  place: string
}
export const ME = 'Me'

/** A new conversation starts after so long without a message, or when one is full. */
const SILENCE = 4 * 3_600_000
const CHARS = 1350, MESSAGES = 40

const day = (t: number) => { const d = new Date(t), p = (n: number) => String(n).padStart(2, '0'); return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}` }

/**
 * A chat as conversations short enough to say one thing, one item each. Where they start depends only on what came
 * before, and each is named after its first message. So a reader needs to fetch no more than the messages from the
 * start of the last conversation on (`last`), and hands that one in again with what is new.
 */
export function talks(c: Chat, messages: Message[]): { items: Item[]; last: Message | null } {
  const all: Message[][] = []
  let chars = 0, before = 0
  for (const m of messages.filter(m => m.text.trim() || m.pictures?.length).sort((a, b) => a.at - b.at)) {
    const n = m.who.length + m.text.length + 3, w = all.at(-1)
    if (w && m.at - before < SILENCE && w.length < MESSAGES && chars + n <= CHARS) { w.push(m); chars += n } else { all.push([m]); chars = n }
    before = m.at
  }
  return { items: all.map(w => talk(c, w)), last: all.at(-1)?.[0] ?? null }
}
/** Hands in the conversations of a chat, with their pictures, but for those that did not change. */
export async function putTalks(w: Hands, c: Chat, messages: Message[]): Promise<Message | null> {
  const { items, last } = talks(c, messages)
  await putShown(w, items, messages.flatMap(m => m.pictures ?? []))
  return last
}
async function putShown(w: Hands, items: Item[], shown: Shown[]): Promise<void> {
  const at = new Map(shown.map(p => [p.name, p.url])), had = await w.known(items.map(i => i.id))
  for (const i of items) {
    const version = i.version ?? hash(i), parts: Piece[] = []
    if (had.get(i.id) === version) { await w.same(i.id); continue }
    for (const p of i.parts ?? []) if (!p.picture || await w.picture(p.picture, at.get(p.picture)!)) parts.push(p)
    await w.put({ ...i, version, parts })
  }
}
function talk(c: Chat, w: Message[]): Item {
  const first = w[0]!, others = w.map(m => m.who).filter(n => n && n !== ME)
  const parts: Piece[] = [{ text: w.filter(m => m.text.trim()).map(m => `${m.who ? `${m.who}: ` : ''}${m.text.trim()}`).join('\n'), place: day(first.at) }]
  for (const m of w) for (const p of m.pictures ?? []) parts.push({ picture: p.name, place: day(m.at), text: p.words ? `${m.who}: ${p.words}` : `${m.who} sent a picture` })
  return {
    id: `${c.id}:${first.id}`, kind: 'message', title: c.name, url: typeof c.url === 'string' ? c.url : c.url(first), place: c.place,
    author: others[0] ?? (c.group ? ME : c.people[0] ?? ME), people: [...new Set([...c.people, ...others])], created: first.at, modified: w.at(-1)!.at,
    starred: w.some(m => m.starred), parts: parts.filter(p => p.text || p.picture), extra: { messages: w.length, ...(c.group ? { group: true } : {}) },
  }
}

// ---- talks with an assistant

export interface Turn { who: 'me' | 'them'; text: string; at?: number | undefined; pictures?: Shown[] }
/** Hands in a session with an AI assistant, with its pictures. */
export const putSession = (w: Hands, i: Omit<Item, 'kind' | 'text' | 'parts'>, assistant: string, turns: Turn[]) => putShown(w, session(i, assistant, turns), turns.flatMap(t => t.pictures ?? []))
/** A long one comes in as several parts. */
export function session(i: Omit<Item, 'kind' | 'text' | 'parts'>, assistant: string, turns: Turn[]): Item[] {
  const groups: Turn[][] = [[]]
  let chars = 0
  for (const t of turns.filter(t => t.text.trim() || t.pictures?.length)) {
    if (chars > 24_000 && t.who === 'me') { groups.push([]); chars = 0 }
    groups.at(-1)!.push(t)
    chars += t.text.length
  }
  return groups.map((g, n) => ({
    ...i, kind: 'session', author: assistant, id: n ? `${i.id}#${n + 1}` : i.id, title: n ? `${i.title} (part ${n + 1})` : i.title,
    created: g[0]?.at ?? i.created, modified: g.at(-1)?.at ?? i.modified, extra: { ...i.extra, ...(groups.length > 1 ? { part: n + 1 } : {}) },
    parts: g.flatMap(t => [{ text: `${t.who === 'me' ? ME : assistant}: ${t.text.trim()}`, ...(t.at ? { place: day(t.at) } : {}) }, ...(t.pictures ?? []).map(p => ({ picture: p.name, text: p.words ?? '' }))]),
  }))
}

// ---- texts

const NAMED: Record<string, string> = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: ' ', hellip: '…', mdash: ', ', ndash: '-', rsquo: '’', lsquo: '‘', rdquo: '”', ldquo: '“' }
export const unescape = (s: string) => s.replace(/&(#x?[0-9a-f]+|\w+);/gi, (all, n: string) => (n[0] === '#' ? String.fromCodePoint(/^#x/i.test(n) ? parseInt(n.slice(2), 16) : Number(n.slice(1))) : NAMED[n.toLowerCase()] ?? all))
/** The text of a piece of HTML, with its lines and list marks. */
export function plain(html: string): string {
  const t = html
    .replace(/<(script|style|head)\b[\s\S]*?<\/\1>/gi, '').replace(/<!--[\s\S]*?-->/g, '')
    .replace(/<img\b[^>]*\balt="([^"]+)"[^>]*>/gi, '$1')
    .replace(/<li\b[^>]*>/gi, '\n- ').replace(/<(br|hr)\b[^>]*>/gi, '\n').replace(/<\/(p|div|h[1-6]|tr|table|blockquote|pre|ul|ol)>/gi, '\n').replace(/<\/t[dh]>/gi, '\t')
    .replace(/<[^>]+>/g, '')
  return unescape(t).replace(/[ \t]+\n/g, '\n').replace(/\n{3,}/g, '\n\n').trim()
}
/** The first line of a text, short enough to be a title. */
export const titleOf = (s: string, most = 90) => { const l = s.trim().split('\n')[0]!.replace(/^[#>*\s-]+/, '').trim(); return l.length > most ? `${l.slice(0, most - 1).replace(/\s+\S*$/, '')}…` : l }
export const time = (s: string | number | null | undefined): number | undefined => { const t = typeof s === 'number' ? s : s ? Date.parse(s) : NaN; return Number.isFinite(t) ? t : undefined }
