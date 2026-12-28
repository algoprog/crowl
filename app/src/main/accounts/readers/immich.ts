import { hash, reader, time, titleOf } from '../service'
import type { Web } from '../web'
import { type Draft, HOUR, WEEK, hand, only, part, serverOf, unique } from './some'

interface Asset {
  id: string; type: string; originalFileName: string; fileCreatedAt: string; updatedAt: string; isFavorite: boolean; isTrashed: boolean; isArchived?: boolean; visibility?: string; thumbhash: string | null
  exifInfo?: { city?: string | null; state?: string | null; country?: string | null; description?: string | null; make?: string | null; model?: string | null }; people?: { name: string | null; isHidden?: boolean }[]; tags?: { value: string }[]
}
interface Album { id: string; albumName: string; description: string | null; albumThumbnailAssetId: string | null; createdAt: string; updatedAt: string; assetCount: number; albumUsers?: { user: { name: string | null } }[] }
interface Found { assets: { items: Asset[]; nextPage?: string | null; nextCursor?: string | null } }

/** When changes were last read, and when all was last gone through. */
interface Cursor { at: number; whole: number }

const signIn = (web: Web, server: string, key: string) => web.sign(only(server), { 'x-api-key': key })
/** The picture Immich shows on the screen, not the photo as it was taken. */
const small = (server: string, id: string) => `${server}/api/assets/${id}/thumbnail?size=preview`

export const immich = reader<Cursor>({
  id: 'immich', name: 'Immich', about: 'Your photos and videos with who is in them, where they were taken and what was written to them, and albums', home: 'https://immich.app', colour: '#4250af', version: 1, pause: 60,
  key: {
    steps: ['In Immich click your picture at the top right, open “Account settings” and there “API keys”.', 'Press “New API key” and name it Crowler. Choose only the rights asset.read, asset.view, album.read and user.read.', 'Copy the key, which is shown only once, and paste it here with the address you open Immich with.'],
    label: 'API key', server: 'https://photos.example.org',
  },
  async who(web, key, { server }) {
    signIn(web, server, key)
    const me = await web.json<{ id: string; name: string | null; email: string }>(`${server}/api/users/me`)
    return { name: `${me.name || me.email} on ${new URL(server).host}`, me: me.id }
  },

  async read(w) {
    const server = serverOf(w), now = Date.now(), c: Cursor = w.cursor ?? { at: 0, whole: 0 }, whole = now - c.whole > WEEK, last = whole ? 0 : c.at - HOUR
    signIn(w.web, server, w.key)
    // the search is asked in another way since version 3.2
    const v = await w.web.json<{ major: number; minor: number }>(`${server}/api/server/version`), recent = v.major > 3 || (v.major === 3 && v.minor >= 2), date = (n: number) => new Date(n).toISOString()
    let done = 0
    const complete = await part(w, 'Photos', async () => {
      for (let next: string | null | undefined; !w.stopped;) {
        const { assets: a } = await w.web.json<Found>(`${server}/api/search/metadata`, { method: 'POST', body: {
          size: 250, withExif: true, withPeople: true,
          ...(recent ? { filter: { ...(last ? { updatedAt: { gt: date(last) } } : {}) }, orderBy: { field: 'fileCreatedAt', direction: 'desc' }, ...(next ? { cursor: next } : {}) } : { ...(last ? { updatedAfter: date(last) } : {}), page: Number(next ?? 1) }),
        } })
        const seen = a.items.filter(shown), had = await w.known(a.items.map(i => i.id))
        await w.gone(...a.items.filter(i => !shown(i) && had.has(i.id)).map(i => i.id))
        await hand(w, ...seen.filter(i => time(i.fileCreatedAt)! >= w.since && w.wanted(...where(i), ...who(i))).map(i => photo(server, i)))
        w.progress(done += a.items.length, done + (a.items.length < 250 ? 0 : 250))
        // the first reading of many photos takes long, and goes on from here when it is stopped
        await w.keep(c)
        next = recent ? a.nextCursor : a.nextPage
        if (!next) return
      }
    })
    if (w.stopped) return 'part'
    const albums = await w.web.json<Album[] | null>(`${server}/api/albums`, { allow: [403] })
    await hand(w, ...(albums ?? []).filter(a => w.wanted(a.albumName)).map(a => album(server, a)))
    if (w.stopped || !complete) return 'part'
    await w.keep({ at: now, whole: whole ? now : c.whole })
    return whole ? 'whole' : 'part'
  },
})

/** Not what lies in the bin, or is only the moving half of a photo. */
const shown = (a: Asset) => !a.isTrashed && a.visibility !== 'hidden' && a.visibility !== 'locked'
const who = (a: Asset) => unique((a.people ?? []).filter(p => !p.isHidden).map(p => p.name))
const where = ({ exifInfo: e }: Asset) => unique([e?.city, e?.state, e?.country])

function photo(server: string, a: Asset): Draft {
  const words = a.exifInfo?.description?.trim() ?? '', people = who(a), place = where(a).join(', '), labels = (a.tags ?? []).map(t => t.value), camera = unique([a.exifInfo?.make, a.exifInfo?.model]).join(' '), picture = `${a.id}/preview`
  const facts = [people.length ? `With ${people.join(', ')}` : '', place, labels.join(', '), camera].filter(Boolean).join('\n')
  const i: Draft = {
    id: a.id, kind: a.type === 'VIDEO' ? 'video' : 'image', title: titleOf(words) || a.originalFileName, url: `${server}/photos/${a.id}`, place: place || 'Immich', people, created: time(a.fileCreatedAt), modified: time(a.updatedAt), starred: a.isFavorite,
    parts: [{ picture, text: words }, ...(facts ? [{ text: facts }] : [])], extra: { file: a.originalFileName, ...(labels.length ? { labels } : {}) },
  }
  // the picture is another one when the photo was turned or cut
  return { ...i, version: hash({ ...i, modified: 0 }, a.thumbhash), at: { [picture]: small(server, a.id) } }
}

function album(server: string, a: Album): Draft {
  const picture = `album ${a.albumThumbnailAssetId}/preview`, words = a.description?.trim() || a.albumName
  return {
    id: `album:${a.id}`, kind: 'folder', title: a.albumName || 'Album', url: `${server}/albums/${a.id}`, place: 'Albums', people: unique((a.albumUsers ?? []).map(u => u.user.name)), created: time(a.createdAt), modified: time(a.updatedAt),
    parts: [{ text: words }, ...(a.albumThumbnailAssetId ? [{ picture }] : [])], at: { [picture]: small(server, a.albumThumbnailAssetId ?? '') }, extra: { photos: a.assetCount },
  }
}
