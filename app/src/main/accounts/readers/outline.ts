import { type Work, reader, time } from '../service'
import type { Web } from '../web'
import { type Attached, DOCUMENT, type Draft, type Files, HOUR, WEEK, attach, day, handWith, links, only, part, serverOf, unique } from './some'

interface Named { id: string; name: string }
interface Doc { id: string; collectionId: string | null; title: string; text?: string; url: string; createdAt: string; updatedAt: string; publishedAt: string | null; createdBy: Named; updatedBy: Named }
interface Written { type: string; text?: string; attrs?: { label?: string }; content?: Written[] }
interface Comment { id: string; data: Written; documentId: string; createdAt: string; createdBy: Named }
interface Branch { id: string; title: string; children: Branch[] }

/** When changes were last read, and when all was last gone through. */
interface Cursor { at: number; whole: number; files: Files }
type W = Work<Cursor>

const signIn = (web: Web, server: string, key: string) => web.sign(only(server), { authorization: `Bearer ${key}` })
/** Every question to Outline is sent as a form, also those that only read. */
const ask = <T>(w: W, what: string, body: object, allow: number[] = []) => w.web.json<{ data: T } | null>(`${serverOf(w)}/api/${what}`, { method: 'POST', body, allow }).then(a => a?.data ?? null)
async function* list<T>(w: W, what: string, body: object, allow?: number[]): AsyncGenerator<T[]> {
  for (let offset = 0; !w.stopped; offset += 100) {
    const l = await ask<T[]>(w, what, { ...body, limit: 100, offset }, allow)
    if (l?.length) yield l
    if ((l?.length ?? 0) < 100) return
  }
}

export const outline = reader<Cursor>({
  id: 'outline', name: 'Outline', about: 'The documents of your workspace with their pictures, files and comments', home: 'https://www.getoutline.com', colour: '#0366d6', version: 1, pause: 300,
  key: {
    steps: ['In Outline open “Settings”, then “API & Apps”, and press “New API key”.', 'Name it Crowler. Under “Scopes” write read, so that Crowler can only read, and create the key.', 'Copy the key, which is shown only once, and paste it here. As the server give the address you open Outline with.'],
    label: 'API key', server: 'https://boats.getoutline.com',
  },
  async who(web, key, { server }) {
    signIn(web, server, key)
    const { data: { user, team } } = await web.json<{ data: { user: Named; team: Named } }>(`${server}/api/auth.info`, { method: 'POST', body: {} })
    return { name: `${user.name} in ${team.name}`, me: user.id }
  },

  async read(w) {
    signIn(w.web, serverOf(w), w.key)
    const now = Date.now(), c: Cursor = w.cursor ?? { at: 0, whole: 0, files: {} }, whole = now - c.whole > WEEK, last = Math.max(w.since, whole ? 0 : c.at - HOUR)
    const places = new Map<string, string>(), trees = new Map<string, Map<string, string>>()
    for await (const l of list<Named>(w, 'collections.list', {})) for (const x of l) places.set(x.id, x.name)

    // a comment does not change its document, so the documents talked about are found through the comments
    const said = new Map<string, Comment[]>(), done = new Set<string>()
    let complete = await part(w, 'Comments', async () => {
      for await (const l of list<Comment>(w, 'comments.list', { sort: 'createdAt', direction: 'DESC' }, [400, 402, 403, 404])) {
        for (const m of l) if (whole || time(m.createdAt)! >= last) said.set(m.documentId, [m, ...said.get(m.documentId) ?? []])
        if (!whole && time(l.at(-1)!.createdAt)! < last) break
      }
    })
    const take = async (d: Doc) => {
      const collection = places.get(d.collectionId ?? '') ?? ''
      if (done.has(d.id) || w.stopped || !w.wanted(collection)) return
      done.add(d.id)
      if (d.collectionId && !trees.has(d.collectionId)) trees.set(d.collectionId, above(await ask<Branch[]>(w, 'collections.documents', { id: d.collectionId }, [403, 404]) ?? [], collection))
      const all = whole ? said.get(d.id) ?? [] : (await ask<Comment[]>(w, 'comments.list', { documentId: d.id, sort: 'createdAt', direction: 'ASC', limit: 100 }, [400, 402, 403, 404])) ?? []
      await handWith(w, c.files, document(serverOf(w), d, trees.get(d.collectionId ?? '')?.get(d.id) ?? (collection || 'Drafts'), all))
    }
    complete = await part(w, 'Documents', async () => {
      // the last changed come first, so what changes meanwhile is met twice rather than missed
      for await (const l of list<Doc>(w, 'documents.list', { sort: 'updatedAt', direction: 'DESC', statusFilter: ['published', 'draft'] })) {
        for (const d of l) if (time(d.updatedAt)! >= last) await take(d)
        if (time(l.at(-1)!.updatedAt)! < last) break
      }
      if (!whole) for (const id of said.keys()) if (!done.has(id)) { const d = await ask<Doc>(w, 'documents.info', { id }, [403, 404]); if (d) await take(d) }
    }) && complete
    if (w.stopped) return 'part'
    await w.keep({ ...c, ...(complete ? { at: now } : {}), ...(whole && complete ? { whole: now } : {}) })
    return whole && complete ? 'whole' : 'part'
  },
})

/** Where each document of a collection stands: under which others. */
function above(all: Branch[], place: string, out = new Map<string, string>()): Map<string, string> {
  for (const b of all) { out.set(b.id, place); above(b.children ?? [], `${place} / ${b.title}`, out) }
  return out
}

const plainly = (n: Written): string => n.text ?? n.attrs?.label ?? (n.content ?? []).map(plainly).join(/list|doc|item|quote/.test(n.type) ? '\n' : '')

function document(server: string, d: Doc, place: string, said: Comment[]): Draft[] {
  const own: Attached[] = []
  for (const l of links(d.text ?? '')) {
    // only what was put into Outline itself. Other pictures may lie anywhere
    const u = URL.parse(l.url, server), id = u?.searchParams.get('id'), name = l.words.replace(/ \d+$/, '')
    if (!u || u.origin !== new URL(server).origin || !u.pathname.endsWith('/attachments.redirect') || !id) continue
    if (l.picture) own.push({ id, name: 'picture.png', url: u.href, words: l.words })
    else if (DOCUMENT.test(name)) own.push({ id, name, url: u.href })
  }
  return attach({
    id: d.id, kind: 'document', title: d.title || 'Untitled', url: `${server}${d.url}`, place, author: d.createdBy.name, people: unique([d.createdBy.name, d.updatedBy.name, ...said.map(s => s.createdBy.name)]), created: time(d.createdAt), modified: time(d.updatedAt),
    parts: [{ text: (d.text ?? '').trim() || d.title || 'Untitled' }, ...said.map(s => ({ text: `${s.createdBy.name}: ${plainly(s.data).trim()}`, place: day(s.createdAt) }))], ...(d.publishedAt ? {} : { extra: { status: 'draft' } }),
  }, own)
}
