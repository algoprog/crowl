import { type Chat, type From, type Hands, type Item, type Message, type Piece, type Work, hash, putTalks, talks, titleOf } from '../service'
import { Refused } from '../web'

// What several readers need.

export const HOUR = 3_600_000, DAY = 24 * HOUR
/** What was deleted is only seen when everything is gone through again: at first, and then once in so long. */
export const WEEK = 7 * DAY

/** Larger files are not kept, so they are not asked for either. */
const MOST = 25 << 20
export const PICTURE = /\.(png|jpe?g|gif|webp|heic|avif)$/i
export const DOCUMENT = /\.(pdf|docx?|pptx?|xlsx?|odt|ods|odp|rtf|txt|md|csv|epub|pages|key|numbers|html?|ipynb)$/i

/** Exactly the host of this address, for `web.sign`. */
export const only = (server: string) => new RegExp(`^${new URL(server).host.replace(/[.[\]]/g, '\\$&')}$`)

/** The server the user typed beside the key. */
export const serverOf = (w: Work) => String(w.account.with.server ?? '')

/** An item with pictures or a document still to be fetched: `at` says where each of them is, by the name it is kept under. */
export type Draft = Item & { at?: Record<string, From> }

/** Whether something may be fetched from wherever others say it lies: at a public host with a name, never at a device in the user's own network. */
export const away = (url: string | null | undefined): boolean => { const u = URL.parse(url ?? ''); return u?.protocol === 'https:' && !u.username && /\.[a-z][a-z\d-]+$/i.test(u.hostname) && !/\.(local|localhost|internal|intranet|lan|home|corp|arpa)$/i.test(u.hostname) }

/** Hands in what is new or changed, with its pictures and documents, and names the rest. */
export async function hand(w: Hands & Pick<Work, 'file' | 'stopped'>, ...all: Draft[]): Promise<void> {
  const had = await w.known(all.map(i => i.id))
  for (const { at = {}, ...i } of all) {
    const version = i.version ?? hash(i)
    if (had.get(i.id) === version) { await w.same(i.id); continue }
    if (w.stopped) return
    const parts: Piece[] = []
    for (const { picture, ...p } of i.parts ?? []) {
      const kept = picture && await w.picture(picture, at[picture]!)
      if (kept) parts.push({ ...p, picture: kept })
      else if (p.text) parts.push(p)
    }
    const { file, kind, ...rest } = i, read = file && await w.file(file, at[file]!)
    // a document that could not be had is tried again when it is met the next time
    await w.put({ ...rest, version: file && !read ? `${version} not read` : version, parts, ...(read ? { file: read } : { kind: kind ?? 'file' }) })
  }
}

/** Something attached to an item: its name with the ending, where it is fetched, and the page that shows it. */
export interface Attached { id: string; name: string; url: From; words?: string; open?: string | undefined; by?: string | undefined; made?: number | undefined; size?: number | undefined }

/** An item with the pictures attached to it, and each attached document as an item of its own. */
export function attach(i: Draft, all: Attached[]): Draft[] {
  const at: Record<string, From> = { ...i.at }, parts = [...i.parts ?? []], files: Draft[] = []
  let pictures = 0
  for (const a of new Map(all.map(a => [a.id, a])).values()) {
    if ((a.size ?? 0) > MOST) continue
    const name = `${a.id}/${a.name.replaceAll('/', '-')}`
    if (PICTURE.test(a.name) && ++pictures <= 20) {
      at[name] = a.url
      parts.push({ picture: name, text: words(a.words ?? a.name) })
    } else if (DOCUMENT.test(a.name)) files.push({
      id: `file:${a.id}`, kind: 'file', title: titleOf(a.words || a.name), url: a.open ?? i.url ?? '', place: [i.place, i.title].filter(Boolean).join(' / '), author: a.by ?? i.author ?? '', people: i.people ?? [], created: a.made ?? i.created,
      version: '1', file: name, at: { [name]: a.url },
    })
  }
  return [{ ...i, parts, at }, ...files]
}

/** The documents of each item that has some, kept in the cursor: they are still there when it did not change, and go when it goes. */
export type Files = Record<string, string[]>
/** Hands in an item with its documents, and takes out those it no longer has. */
export async function handWith(w: Work, files: Files, all: Draft[]): Promise<void> {
  await hand(w, ...all)
  const [id, ...own] = all.map(i => i.id)
  await w.gone(...(files[id!] ?? []).filter(f => !own.includes(f)))
  if (own.length) files[id!] = own
  else delete files[id!]
}
export const still = (w: Work, files: Files, ...ids: string[]) => w.same(...ids.flatMap(id => [id, ...files[id] ?? []]))
export async function without(w: Work, files: Files, ...ids: string[]): Promise<void> {
  await w.gone(...ids.flatMap(id => [id, ...files[id] ?? []]))
  for (const id of ids) delete files[id]
}

/** Hands in pages of a list whose newest come first, until one brings nothing new; all of them when everything is gone through. */
export async function newest(w: Work, whole: boolean, pages: AsyncIterable<Draft[]>): Promise<void> {
  for await (const all of pages) {
    const had = whole ? null : await w.known(all.map(i => i.id))
    await hand(w, ...all)
    if (w.stopped || (had && all.every(i => had.has(i.id)))) return
  }
}

/** Reads one part of an account. When the service refuses it, that is said and the rest goes on. False then. */
export async function part(w: Work, what: string, read: () => Promise<unknown>): Promise<boolean> {
  try { await read(); return true } catch (e) {
    if (!(e instanceof Refused)) throw e
    w.warn(`${what} could not be read.`)
    return false
  }
}

// ---- chats

/** Changes and deletions in a chat are looked for this far back every few hours. Older ones show when everything is gone through again. */
export const LATE = 14 * DAY
/** The conversations of a chat that may still change: the name of each, when it began, and when something was last said in it. In order. */
export type Begun = [id: string, first: number, last: number][]
/** Hands in the conversations of a chat. The messages have to start where one of them began. */
export async function converse(w: Work, c: Chat, messages: Message[]): Promise<Begun> {
  await putTalks(w, c, messages)
  return talks(c, messages).items.map(i => [i.id, i.created!, i.modified!])
}
/** What was found from `from` on takes the place of what began there before; conversations no longer found are taken out. */
export async function settle(w: Work, begun: Begun, from: number, found: Begun): Promise<Begun> {
  const is = new Set(found.map(b => b[0]))
  await w.gone(...begun.filter(b => b[1] >= from && !is.has(b[0])).map(b => b[0]))
  return [...begun.filter(b => b[1] < from), ...found].filter(b => b[2] > Date.now() - LATE)
}

/** The pictures and links in a Markdown text, each with the words that go with it. */
export function links(text: string): { url: string; words: string; picture: boolean }[] {
  const all = [...text.matchAll(/(!?)\[([^\]]*)\]\(\s*<?([^\s>)]+)>?[^)]*\)/g)].map(m => ({ url: m[3]!, words: m[2]!, picture: m[1] === '!' }))
  for (const [tag, src] of text.matchAll(/<img\b[^>]*\bsrc="([^"]+)"[^>]*>/gi)) all.push({ url: src!, words: /\balt="([^"]*)"/i.exec(tag)?.[1] ?? '', picture: true })
  return all
}

/** A line of Markdown without its marks, for a title. */
export const bare = (s: string) => s.replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1').replace(/(\*\*|__|~~|`)(.+?)\1/g, '$2')

/** Words that only repeat the name of a picture file say nothing. */
export const words = (s: string | null | undefined) => (s && !/^(image|img|screenshot|bild|photo|clipboard)?[\s_\-.()\d]*(\.\w+)?$/i.test(s) ? s : '')

/** "acme/tools/web" as people may name it: the whole, or any group it is in. */
export const names = (path: string) => { const all = path.split('/'); return [...all.map((_, n) => all.slice(0, n + 1).join('/')), all.at(-1)!] }

export const day = (s: string | null | undefined) => (s ?? '').slice(0, 10)
export const some = <T>(all: T[], n: number) => Array.from({ length: Math.ceil(all.length / n) }, (_, i) => all.slice(i * n, i * n + n))
export const unique = (all: (string | null | undefined)[]) => [...new Set(all.filter((x): x is string => Boolean(x)))]
