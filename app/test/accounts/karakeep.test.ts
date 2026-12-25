import assert from 'node:assert/strict'
import { test } from 'node:test'
import { karakeep } from '../../src/main/accounts/readers/karakeep'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const key = 'made-up', server = 'https://keep.example'
const mark = (id: string, day: number, content: object, more = {}) => ({ id, createdAt: `2026-01-0${day}T00:00:00.000Z`, modifiedAt: `2026-01-0${day}T01:00:00.000Z`, title: null as string | null, archived: false, favourited: false, note: null, summary: null, tags: [], content, ...more })

function made() {
  const world = {
    marks: [
      mark('b1', 4, { type: 'link', url: 'https://www.news.example/hulls', title: 'How to mend a hull', description: 'A guide', imageAssetId: 'p1', htmlContent: '<p>Sand it &amp; paint it.</p>', author: 'Bo' }, { note: 'For spring', favourited: true, tags: [{ name: 'boats' }] }),
      mark('b2', 3, { type: 'text', text: 'Buy rope\nand tar' }), mark('b3', 2, { type: 'asset', assetType: 'pdf', assetId: 'f1', fileName: 'Tides.pdf', content: 'High at noon' }), mark('b4', 1, { type: 'asset', assetType: 'image', assetId: 'p2', fileName: 'knot.png' }, { tags: [{ name: 'private' }] }),
    ],
    said: [{ id: 'h1', bookmarkId: 'b1', text: 'Sand it', note: 'well', createdAt: '2026-01-05T00:00:00.000Z' }],
  }
  const s = service(({ url, headers, method }) => {
    assert.equal(method, 'GET')
    assert.equal(url.origin, server)
    if (headers.authorization !== `Bearer ${key}`) return new Response('{}', { status: 401 })
    const q = url.searchParams, path = url.pathname.replace('/api/v1/', '')
    if (path === 'users/me') return { id: 'u1', name: 'Ana', email: null }
    if (path === 'highlights') return { highlights: world.said, nextCursor: null }
    if (path === 'bookmarks') { const n = Number(q.get('cursor') ?? 0); return { bookmarks: world.marks.slice(n, n + 2).map(b => ({ ...b, content: { ...b.content, htmlContent: undefined } })), nextCursor: world.marks.length > n + 2 ? `${n + 2}` : null } }
    if (path.startsWith('assets/')) return path === 'assets/f1' ? new Response('%PDF made up') : picture()
    return world.marks.find(b => path === `bookmarks/${b.id}` && q.get('includeContent') === 'true')
  })
  return { ...s, world }
}
const read = (s: Shelf, m: ReturnType<typeof made>, more = {}) => s.read(karakeep, m.fetch, { key, account: { with: { server }, ...more } })
const tomorrow = (s: Shelf) => { const c = JSON.parse(s.cursor!) as { at: { daily: number } }; c.at.daily = 0; s.cursor = JSON.stringify(c) }

test('knows whose key it is', async () => {
  const who = (k: string) => karakeep.who(new Web(made().fetch, 0), k, { server, address: '' })
  assert.deepEqual(await who(key), { name: 'Ana on keep.example', me: 'u1' })
  await assert.rejects(who('wrong'))
})

test('reads pages, notes, pictures and PDFs', async () => {
  const s = new Shelf()
  await read(s, made())
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['b1', 'b2', 'b3', 'b4'], 'whole', []])
  const i = s.item('b1')
  assert.deepEqual([i.title, i.url, i.place, i.starred, i.author], ['How to mend a hull', 'https://www.news.example/hulls', 'news.example', true, 'Bo'])
  assert.deepEqual(i.parts, [{ text: 'A guide' }, { text: 'Sand it & paint it.' }, { text: 'For spring', place: 'Note' }, { text: '“Sand it”\nwell', place: 'Highlight' }, { picture: 'b1/p1' }])
  assert.deepEqual([s.item('b2').title, s.item('b2').kind, s.item('b3').file, s.item('b3').title, s.item('b4').kind], ['Buy rope', 'note', 'b3/Tides.pdf', 'Tides.pdf', 'image'])
})

test('looks for new ones each time, and for what changed or is gone once a day', async () => {
  const m = made(), s = new Shelf()
  await read(s, m)
  m.asked.length = 0
  m.world.marks.unshift(mark('b0', 5, { type: 'text', text: 'New' }))
  await read(s, m)
  assert.deepEqual([m.asked.length, s.put, s.done], [3, ['b0'], 'part'])

  m.world.marks[1]!.title = 'Mend a hull'
  m.world.marks[1]!.modifiedAt = '2026-01-09T00:00:00.000Z'
  m.world.marks.pop()
  tomorrow(s)
  await read(s, m)
  assert.deepEqual([s.put, [...s.items.keys()].sort(), s.item('b1').title, s.done], [['b1'], ['b0', 'b1', 'b2', 'b3'], 'Mend a hull', 'whole'])
})

test('leaves out what the user does not want', async () => {
  const s = new Shelf()
  await read(s, made(), { skip: ['private', 'news.example'] })
  assert.deepEqual([...s.items.keys()].sort(), ['b2', 'b3'])
})
