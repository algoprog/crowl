import { type Work, hash, plain, reader, time, titleOf } from '../service'
import type { Web } from '../web'
import { DAY, DOCUMENT, type Draft, HOUR, hand, only, part, serverOf } from './some'

interface Bookmark {
  id: string; createdAt: string; modifiedAt: string | null; title?: string | null; archived: boolean; favourited: boolean; note?: string | null; summary?: string | null; tags: { name: string }[]
  content: {
    type: string; url?: string; title?: string | null; description?: string | null; imageAssetId?: string | null; screenshotAssetId?: string | null; htmlContent?: string | null; crawlStatus?: string | null; author?: string | null; publisher?: string | null
    text?: string; sourceUrl?: string | null; assetType?: string; assetId?: string; fileName?: string | null; content?: string | null
  }
}
interface Highlight { bookmarkId: string; text: string | null; note: string | null }

/** When all bookmarks were last looked at. */
interface Cursor { daily: number }
type W = Work<Cursor>

const signIn = (web: Web, server: string, key: string) => web.sign(only(server), { authorization: `Bearer ${key}` })

async function* list<T>(w: W, path: string, more: Record<string, string> = {}): AsyncGenerator<T[]> {
  for (let cursor: string | null = ''; cursor !== null && !w.stopped;) {
    const a: Record<string, T[]> & { nextCursor: string | null } = await w.web.json(`${serverOf(w)}/api/v1/${path}?${new URLSearchParams({ ...more, limit: '100', ...(cursor ? { cursor } : {}) })}`)
    yield a[path] ?? []
    cursor = a.nextCursor || null
  }
}

export const karakeep = reader<Cursor>({
  id: 'karakeep', name: 'Karakeep', about: 'Saved pages with their text, notes, pictures and PDFs, with tags and highlights', home: 'https://karakeep.app', colour: '#1a1a1a', version: 1, pause: 250,
  key: {
    steps: ['In Karakeep click your name at the top right, open “Settings” and there “API keys”.', 'Press “New API key”, name it Crowler and create it.', 'Copy the key, which is shown only once, and paste it here with the address you open Karakeep with.'],
    label: 'API key', server: 'https://try.karakeep.app',
  },
  async who(web, key, { server }) {
    signIn(web, server, key)
    const me = await web.json<{ id: string; name?: string | null; email?: string | null }>(`${server}/api/v1/users/me`)
    return { name: `${me.name || me.email || 'You'} on ${new URL(server).host}`, me: me.id }
  },

  async read(w) {
    const now = Date.now(), daily = now - (w.cursor?.daily ?? 0) > DAY - HOUR
    signIn(w.web, serverOf(w), w.key)
    const complete = await part(w, 'Bookmarks', async () => {
      // Karakeep does not say what changed. So once a day all are listed without their texts, and in between the new ones
      const said = new Map<string, Highlight[]>()
      if (daily) for await (const l of list<Highlight>(w, 'highlights')) for (const h of l) said.set(h.bookmarkId, [h, ...said.get(h.bookmarkId) ?? []])
      for await (const l of list<Bookmark>(w, 'bookmarks', { includeContent: 'false' })) {
        const had = await w.known(l.map(b => b.id))
        for (const b of l) {
          if (w.stopped) return
          const own = said.get(b.id) ?? [], version = hash(b.modifiedAt, b.title, b.note, b.summary, b.favourited, b.archived, b.tags.map(t => t.name), b.content.crawlStatus, own.map(h => [h.text, h.note]))
          if (time(b.createdAt)! < w.since || !w.wanted(hostOf(b), ...b.tags.map(t => t.name))) continue
          if (had.has(b.id) && (!daily || had.get(b.id) === version)) { await w.same(b.id); continue }
          const full = await w.web.json<Bookmark | null>(`${serverOf(w)}/api/v1/bookmarks/${b.id}?includeContent=true`, { allow: [404] })
          if (full) await hand(w, bookmark(serverOf(w), full, own, version))
        }
        if (!daily && l.every(b => had.has(b.id))) return
        // a first reading that is stopped goes on from here
        await w.keep({ daily: w.cursor?.daily ?? 0 })
      }
    })
    if (w.stopped || !complete || !daily) return 'part'
    await w.keep({ daily: now })
    return 'whole'
  },
})

const hostOf = (b: Bookmark) => URL.parse(b.content.url ?? b.content.sourceUrl ?? '')?.hostname.replace(/^www\./, '') ?? ''

function bookmark(server: string, b: Bookmark, said: Highlight[], version: string): Draft {
  const c = b.content, at: Record<string, string> = {}, from = (id: string) => `${server}/api/v1/assets/${id}`, own = c.type === 'asset' && c.assetId ? c.assetId : ''
  const seen = c.assetType === 'image' ? own : c.imageAssetId || c.screenshotAssetId || '', text = c.type === 'link' ? plain(c.htmlContent ?? '') : c.type === 'text' ? c.text?.trim() ?? '' : ''
  const picture = seen && `${b.id}/${seen}`, name = c.fileName?.replaceAll('/', '-') || 'document.pdf', file = own && c.assetType === 'pdf' ? `${b.id}/${DOCUMENT.test(name) ? name : `${name}.pdf`}` : ''
  if (picture) at[picture] = from(seen)
  if (file) at[file] = from(own)
  const parts = [
    { text: [c.description?.trim(), b.summary?.trim()].filter(Boolean).join('\n\n') }, { text: text || (c.type === 'asset' && !file ? c.content?.trim() ?? '' : '') }, ...(b.note?.trim() ? [{ text: b.note.trim(), place: 'Note' }] : []),
    ...said.filter(h => h.text?.trim()).map(h => ({ text: `“${h.text!.trim()}”${h.note?.trim() ? `\n${h.note.trim()}` : ''}`, place: 'Highlight' })),
  ].filter(p => p.text), title = b.title?.trim() || c.title?.trim() || titleOf(text) || c.fileName || c.url || 'Bookmark'
  return {
    id: b.id, title, url: c.type === 'link' && c.url ? c.url : `${server}/dashboard/preview/${b.id}`, place: hostOf(b) || 'Karakeep', author: c.author ?? c.publisher ?? '', created: time(b.createdAt), modified: time(b.modifiedAt ?? b.createdAt), version, starred: b.favourited,
    kind: c.type === 'text' ? 'note' : c.type === 'asset' ? c.assetType === 'image' ? 'image' : 'document' : 'bookmark', ...(file ? { file } : {}),
    parts: [...(parts.length || picture || file ? parts : [{ text: title }]), ...(picture ? [{ picture }] : [])], at, extra: { ...(b.tags.length ? { labels: b.tags.map(t => t.name) } : {}), ...(b.archived ? { status: 'archived' } : {}) },
  }
}
