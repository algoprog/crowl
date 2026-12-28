import { type Work, hash, reader, time, titleOf } from '../service'
import type { Web } from '../web'
import { type Draft, HOUR, PICTURE, type Files, WEEK, attach, day, hand, handWith, links, only, part, serverOf, still, unique, without } from './some'

interface Note { id: number; etag: string; title: string; content: string; category: string; favorite: boolean; modified: number; error?: boolean }
interface Person { uid?: string; displayname?: string }
interface Board { id: number; title: string; archived: boolean; deletedAt: number; ETag?: string; lastModified: number }
interface Card {
  id: number; title: string; description: string | null; lastModified: number; createdAt: number; archived: boolean; done?: string | null; duedate: string | null; deletedAt: number; owner: Person | string
  labels: { title: string }[] | null; assignedUsers: { participant: Person }[] | null; attachmentCount?: number | null; commentsCount?: number
}
interface Stack { id: number; title: string; deletedAt: number; cards?: Card[] }
interface Attachment { id: number; type: string; data: string; createdAt: number; createdBy: string; deletedAt: number; extendedData?: { filesize?: number } }

/** When notes were last read, the cards of each board with the mark that changes with them, and when all was last gone through. */
interface Cursor { at: number; boards: Record<string, { mark: string; cards: string[] }>; whole: number; files: Files }
type W = Work<Cursor>

const signIn = (web: Web, server: string, name: string, key: string) => web.sign(only(server), { authorization: `Basic ${Buffer.from(`${name}:${key}`).toString('base64')}`, 'ocs-apirequest': 'true' })
const nameOf = (p: Person | string | null | undefined) => (typeof p === 'string' ? p : p?.displayname || p?.uid || '')

export const nextcloud = reader<Cursor>({
  id: 'nextcloud', name: 'Nextcloud', about: 'Your notes, and the cards of your Deck boards with comments and files', home: 'https://nextcloud.com', colour: '#0082c9', version: 1, pause: 250,
  key: {
    steps: ['In Nextcloud click your picture, open “Personal settings” and there “Security”.', 'At the bottom, under “Devices & sessions”, write Crowler as the name of the app and press “Create new app password”.', 'Paste the password here with your user name, which is shown beside it, and the address you open Nextcloud with.'],
    label: 'App password', server: 'https://cloud.example.org', address: 'ann', called: 'User name',
  },
  async who(web, key, { server, address }) {
    signIn(web, server, address, key)
    const { ocs: { data: me } } = await web.json<{ ocs: { data: { id: string; displayname?: string; 'display-name'?: string } } }>(`${server}/ocs/v2.php/cloud/user?format=json`)
    return { name: `${me.displayname || me['display-name'] || me.id} on ${new URL(server).host}`, me: me.id }
  },

  async read(w) {
    const server = serverOf(w), now = Date.now(), c: Cursor = w.cursor ?? { at: 0, boards: {}, whole: 0, files: {} }, whole = now - c.whole > WEEK
    signIn(w.web, server, String(w.account.with.address ?? ''), w.key)
    let complete = await part(w, 'Notes', () => notes(w, server, whole ? 0 : c.at - HOUR))
    if (w.stopped) return 'part'
    if (complete) c.at = now
    await w.keep(c)
    complete = await part(w, 'Deck', () => deck(w, server, c, whole)) && complete
    if (w.stopped) return 'part'
    await w.keep(whole && complete ? { ...c, whole: now } : c)
    // both lists are complete each time
    return complete ? 'whole' : 'part'
  },
})

/** All notes are named each time, those that changed with what they say. */
async function notes(w: W, server: string, last: number): Promise<void> {
  const api = `${server}/index.php/apps/notes/api/v1`
  for (let cursor = ''; !w.stopped;) {
    const a = await w.web.ask(`${api}/notes?${new URLSearchParams({ ...(last > 0 ? { pruneBefore: `${Math.floor(last / 1000)}` } : {}), chunkSize: '200', ...(cursor ? { chunkCursor: cursor } : {}) })}`, { allow: [404] })
    // the app is not there
    if (!a.ok) return
    const l = await a.json() as (Partial<Note> & { id: number })[], had = await w.known(l.map(n => `note:${n.id}`))
    for (const n of l) {
      const id = `note:${n.id}`
      if (w.stopped) return
      if (n.content === undefined || n.error) { if (had.has(id)) await w.same(id); continue }
      if (n.modified! * 1000 < w.since || !w.wanted(n.category || 'Notes', 'Notes')) continue
      // pictures lie beside the note
      const own = links(n.content).filter(x => x.picture && !/^[a-z]+:/i.test(x.url) && PICTURE.test(x.url)).slice(0, 20), at = Object.fromEntries(own.map(x => [`${n.id}/${hash(x.url).slice(0, 12)}`, `${server}/index.php/apps/notes/api/v1.4/attachment/${n.id}?path=${encodeURIComponent(unescaped(x.url))}`]))
      await hand(w, {
        id, kind: 'note', title: n.title || titleOf(n.content) || 'Note', url: `${server}/index.php/apps/notes/note/${n.id}`, place: n.category ? `Notes / ${n.category}` : 'Notes', modified: n.modified! * 1000, starred: n.favorite ?? false,
        parts: [{ text: n.content.trim() || n.title || 'Note' }, ...own.map(x => ({ picture: `${n.id}/${hash(x.url).slice(0, 12)}`, text: x.words }))], at,
      })
    }
    cursor = a.headers.get('x-notes-chunk-cursor') ?? ''
    if (!cursor) return
  }
}
const unescaped = (s: string) => { try { return decodeURIComponent(s) } catch { return s } }

async function deck(w: W, server: string, c: Cursor, whole: boolean): Promise<void> {
  const api = `${server}/index.php/apps/deck/api/v1.1`, boards = await w.web.json<Board[] | null>(`${api}/boards`, { allow: [404] }), seen = new Set<string>()
  for (const b of boards ?? []) {
    if (b.deletedAt || !w.wanted(b.title)) continue
    const had = c.boards[b.id], mark = b.ETag ?? `${b.lastModified}`
    if (w.stopped) return
    seen.add(`${b.id}`)
    // the mark of a board changes with each of its cards, but not with a comment
    if (had && !whole && had.mark === mark) { await still(w, c.files, ...had.cards); continue }
    const stacks = [...await w.web.json<Stack[]>(`${api}/boards/${b.id}/stacks`), ...await w.web.json<Stack[] | null>(`${api}/boards/${b.id}/stacks/archived`, { allow: [403, 404] }) ?? []], cards = new Set<string>()
    for (const s of stacks) for (const k of s.cards ?? []) {
      const id = `card:${k.id}`
      if (w.stopped) return
      if (s.deletedAt || k.deletedAt || cards.has(id) || k.lastModified * 1000 < w.since) continue
      cards.add(id)
      const version = hash(k.lastModified, k.title, b.title, s.title, k.archived, k.done, k.commentsCount, k.attachmentCount, k.labels?.map(l => l.title), k.assignedUsers?.map(u => nameOf(u.participant)))
      if ((await w.known([id])).get(id) === version) { await still(w, c.files, id); continue }
      const said = k.commentsCount === 0 ? [] : (await w.web.json<{ ocs: { data: { message: string; actorDisplayName: string; creationDateTime: string }[] } } | null>(`${server}/ocs/v2.php/apps/deck/api/v1.0/cards/${k.id}/comments?limit=100&format=json`, { allow: [400, 403, 404] }))?.ocs.data ?? []
      const files = k.attachmentCount === 0 ? [] : await w.web.json<Attachment[] | null>(`${api}/boards/${b.id}/stacks/${s.id}/cards/${k.id}/attachments`, { allow: [400, 403, 404] }) ?? []
      const people = unique([nameOf(k.owner), ...(k.assignedUsers ?? []).map(u => nameOf(u.participant)), ...said.map(m => m.actorDisplayName)]), labels = (k.labels ?? []).map(l => l.title).filter(Boolean)
      const card: Draft = {
        id, kind: 'task', title: k.title, url: `${server}/index.php/apps/deck/board/${b.id}/card/${k.id}`, place: `Deck / ${b.title}`, author: nameOf(k.owner), people, created: k.createdAt * 1000, modified: k.lastModified * 1000, version,
        parts: [{ text: k.description?.trim() || k.title }, ...said.reverse().map(m => ({ text: `${m.actorDisplayName}: ${m.message.trim()}`, place: day(m.creationDateTime) }))],
        extra: { status: k.archived ? 'archived' : k.done ? 'done' : s.title, ...(k.assignedUsers?.length ? { assignee: k.assignedUsers.map(u => nameOf(u.participant)).join(', ') } : {}), ...(labels.length ? { labels } : {}), ...(time(k.duedate) ? { due: day(k.duedate) } : {}) },
      }
      await handWith(w, c.files, attach(card, files.filter(f => !f.deletedAt).map(f => ({ id: `${f.type}-${f.id}`, name: f.data, url: `${api}/boards/${b.id}/stacks/${s.id}/cards/${k.id}/attachments/${encodeURIComponent(f.type)}/${f.id}`, by: f.createdBy, made: f.createdAt * 1000, size: f.extendedData?.filesize }))))
    }
    await without(w, c.files, ...(had?.cards ?? []).filter(id => !cards.has(id)))
    c.boards[b.id] = { mark, cards: [...cards] }
    await w.keep(c)
  }
  for (const id of Object.keys(c.boards)) if (!seen.has(id)) { await without(w, c.files, ...c.boards[id]!.cards); delete c.boards[id] }
}
