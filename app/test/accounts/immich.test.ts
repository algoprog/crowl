import assert from 'node:assert/strict'
import { test } from 'node:test'
import { immich } from '../../src/main/accounts/readers/immich'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const key = 'made-up', server = 'https://photos.example'
const photo = (id: string, day: number, more = {}) => ({ id, type: 'IMAGE', originalFileName: `IMG_${id}.jpg`, fileCreatedAt: `2026-01-0${day}T10:00:00.000Z`, updatedAt: `2026-01-0${day}T11:00:00.000Z`, isFavorite: false, isTrashed: false, visibility: 'timeline', thumbhash: id, exifInfo: {}, people: [], tags: [], ...more })

function made(major = 4) {
  const world = {
    photos: [
      photo('a', 5, { isFavorite: true, exifInfo: { city: 'Lisbon', state: null, country: 'Portugal', description: 'The first sail\nof the year', make: 'Acme', model: 'One' }, people: [{ name: 'Ana', isHidden: false }, { name: '', isHidden: false }, { name: 'Stranger', isHidden: true }], tags: [{ value: 'sea/boats' }] }),
      photo('b', 4, { type: 'VIDEO' }), photo('c', 3, { visibility: 'hidden' }),
    ],
    noAlbums: false,
  }
  const s = service(({ url, headers, json, method }) => {
    assert.equal(url.origin, server)
    if (headers['x-api-key'] !== key) return new Response('{}', { status: 401 })
    const path = url.pathname.replace('/api/', '')
    if (path === 'search/metadata') {
      assert.equal(method, 'POST')
      const b = json as unknown as { filter?: { updatedAt?: { gt: string } }; cursor?: string; updatedAfter?: string; page?: number }, after = Date.parse((major > 3 ? b.filter?.updatedAt?.gt : b.updatedAfter) ?? '1970-01-01T00:00:00Z')
      // one form or the other
      assert.equal('page' in b, major < 4)
      assert.equal('filter' in b, major > 3)
      const l = world.photos.filter(p => Date.parse(p.updatedAt) > after), n = major > 3 ? Number(b.cursor?.slice(1) ?? 0) : b.page! - 1, more = l.length > n + 1
      return { assets: { count: 1, items: l.slice(n, n + 1), ...(major > 3 ? { nextCursor: more ? `x${n + 1}` : null, nextPage: null } : { nextPage: more ? `${n + 2}` : null }) } }
    }
    assert.equal(method, 'GET')
    if (path === 'users/me') return { id: 'u1', name: 'Ana', email: 'x' }
    if (path === 'server/version') return { major, minor: 0, patch: 1 }
    if (path === 'albums') return world.noAlbums ? new Response('{}', { status: 403 }) : [{ id: 'l1', albumName: 'Summer', description: '', albumThumbnailAssetId: 'a', createdAt: '2026-01-01T00:00:00.000Z', updatedAt: '2026-01-02T00:00:00.000Z', assetCount: 2, albumUsers: [{ user: { name: 'Ana' } }] }]
    if (/^assets\/\w+\/thumbnail$/.test(path)) { assert.equal(url.searchParams.get('size'), 'preview'); return picture() }
  })
  return { ...s, world }
}
const read = (s: Shelf, m: ReturnType<typeof made>, more = {}) => s.read(immich, m.fetch, { key, account: { with: { server }, ...more } })

test('knows whose key it is', async () => {
  const who = (k: string) => immich.who(new Web(made().fetch, 0), k, { server, address: '' })
  assert.deepEqual(await who(key), { name: 'Ana on photos.example', me: 'u1' })
  await assert.rejects(who('wrong'))
})

test('reads photos with people, places and words, from new and older servers', async () => {
  for (const major of [4, 2]) {
    const s = new Shelf()
    await read(s, made(major))
    assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['a', 'album:l1', 'b'], 'whole', []])
    const i = s.item('a')
    assert.deepEqual([i.title, i.place, i.people, i.starred, i.url], ['The first sail', 'Lisbon, Portugal', ['Ana'], true, `${server}/photos/a`])
    assert.deepEqual(i.parts, [{ picture: 'a/preview', text: 'The first sail\nof the year' }, { text: 'With Ana\nLisbon, Portugal\nsea/boats\nAcme One' }])
    assert.deepEqual([s.item('b').kind, s.item('b').title, s.item('album:l1').parts], ['video', 'IMG_b.jpg', [{ text: 'Summer' }, { picture: 'album a/preview' }]])
  }
})

test('asks only for what changed, and sees what is gone', async () => {
  const m = made(), s = new Shelf()
  await read(s, m)
  m.asked.length = 0
  await read(s, m)
  assert.deepEqual([m.asked.length, s.put, s.gone], [3, [], []])

  // one gets words, one goes to the bin
  const updatedAt = new Date().toISOString()
  Object.assign(m.world.photos[1]!, { updatedAt, exifInfo: { description: 'Knots' } })
  Object.assign(m.world.photos[0]!, { updatedAt, isTrashed: true })
  await read(s, m)
  assert.deepEqual([s.put, s.gone, s.item('b').title], [['b'], ['a'], 'Knots'])

  const c = JSON.parse(s.cursor!) as { at: { whole: number } }
  c.at.whole = 0
  s.cursor = JSON.stringify(c)
  m.world.photos = []
  await read(s, m)
  assert.deepEqual([[...s.items.keys()], s.done], [['album:l1'], 'whole'])
})

test('leaves out what the user does not want, and works without the right to see albums', async () => {
  const m = made(), s = new Shelf()
  m.world.noAlbums = true
  await read(s, m, { skip: ['Lisbon'] })
  assert.deepEqual([[...s.items.keys()], s.done], [['b'], 'whole'])
})
