import assert from 'node:assert/strict'
import { test } from 'node:test'
import { outline } from '../../src/main/accounts/readers/outline'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const key = 'ol_api_made_up', server = 'https://boats.example', ana = { id: 'u1', name: 'Ana' }, bo = { id: 'u2', name: 'Bo' }
const doc = (id: string, title: string, updatedAt: string, more = {}) => ({ id, collectionId: 'c1', title, text: title, url: `/doc/${id}`, createdAt: '2026-01-01T00:00:00.000Z', updatedAt, publishedAt: '2026-01-01T00:00:00.000Z' as string | null, createdBy: ana, updatedBy: ana, ...more })
const note = (documentId: string, text: string, createdAt: string) => ({ id: text, documentId, createdAt, createdBy: bo, data: { type: 'doc', content: [{ type: 'paragraph', content: [{ type: 'text', text }, { type: 'mention', attrs: { label: '@Ana' } }] }] } })

function made() {
  const world = {
    docs: [
      doc('d2', 'Knots', '2026-01-05T00:00:00.000Z', { updatedBy: bo, text: 'A **bowline**.\n\n![Loop](/api/attachments.redirect?id=a1 "=300x200")\n\n[knots.pdf 1234](/api/attachments.redirect?id=a2)\n\n![](https://elsewhere.example/x.png)' }),
      doc('d1', 'Handbook', '2026-01-04T00:00:00.000Z'), doc('d3', 'Pay', '2026-01-03T00:00:00.000Z', { collectionId: 'c2' }), doc('d4', '', '2026-01-02T00:00:00.000Z', { collectionId: null, publishedAt: null }),
    ],
    comments: [note('d2', 'Slips when wet ', '2026-01-06T00:00:00.000Z')],
    noComments: false, refused: false,
  }
  const s = service(({ url, headers, json, method }) => {
    if (url.host === 'store.example') { assert.equal(headers.authorization, undefined); return url.pathname === '/a2' ? new Response('%PDF made up') : picture() }
    assert.equal(url.origin, server)
    if (headers.authorization !== `Bearer ${key}`) return new Response('{}', { status: 401 })
    const what = url.pathname.replace('/api/', ''), b = json as { documentId?: string; id?: string; offset?: number; statusFilter?: string[] }
    if (what === 'attachments.redirect') { assert.equal(method, 'GET'); return new Response(null, { status: 302, headers: { location: `https://store.example/${url.searchParams.get('id')}` } }) }
    assert.match(what, /^(auth\.info|(collections|comments|documents)\.(list|info|documents))$/)
    if (what === 'auth.info') return { data: { user: ana, team: { id: 't', name: 'Yard' } } }
    if (what === 'collections.list') return { data: [{ id: 'c1', name: 'Boats' }, { id: 'c2', name: 'Money' }] }
    if (what === 'collections.documents') return { data: b.id === 'c1' ? [{ id: 'd1', title: 'Handbook', children: [{ id: 'd2', title: 'Knots', children: [] }] }] : [] }
    if (what === 'comments.list') return world.noComments ? new Response('{}', { status: 403 }) : { data: world.comments.filter(m => !b.documentId || m.documentId === b.documentId) }
    if (what === 'documents.info') return { data: world.docs.find(d => d.id === b.id) }
    if (what === 'documents.list') { assert.deepEqual(b.statusFilter, ['published', 'draft']); return world.refused ? new Response('{}', { status: 403 }) : { data: world.docs } }
  })
  return { ...s, world }
}
const read = (s: Shelf, m: ReturnType<typeof made>, more = {}) => s.read(outline, m.fetch, { key, account: { with: { server }, ...more } })

test('knows whose key it is', async () => {
  const who = (k: string) => outline.who(new Web(made().fetch, 0), k, { server, address: '' })
  assert.deepEqual(await who(key), { name: 'Ana in Yard', me: 'u1' })
  await assert.rejects(who('wrong'))
})

test('reads documents with their place, pictures, files and comments', async () => {
  const s = new Shelf()
  await read(s, made())
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['d1', 'd2', 'd3', 'd4', 'file:a2'], 'whole', []])
  const i = s.item('d2')
  assert.deepEqual([i.place, i.url, i.people, i.parts!.slice(1)], ['Boats / Handbook', `${server}/doc/d2`, ['Ana', 'Bo'], [{ text: 'Bo: Slips when wet @Ana', place: '2026-01-06' }, { picture: 'a1/picture.png', text: 'Loop' }]])
  assert.deepEqual([s.item('file:a2').title, s.item('d4').title, s.item('d4').place, s.item('d4').extra], ['knots.pdf', 'Untitled', 'Drafts', { status: 'draft' }])
})

test('asks only for what changed or was talked about, and sees what is gone', async () => {
  const m = made(), s = new Shelf()
  await read(s, m)
  m.asked.length = 0
  await read(s, m)
  assert.deepEqual([m.asked.length, s.put, s.gone], [3, [], []])

  m.world.docs[0] = { ...m.world.docs[0]!, text: 'Nothing here', updatedAt: new Date().toISOString() }
  m.world.comments.unshift(note('d1', 'Too long ', new Date().toISOString()))
  await read(s, m)
  assert.deepEqual([s.put.sort(), s.gone, s.item('d1').parts!.length], [['d1', 'd2'], ['file:a2'], 2])

  const c = JSON.parse(s.cursor!) as { at: { whole: number } }
  c.at.whole = 0
  s.cursor = JSON.stringify(c)
  m.world.docs.pop()
  await read(s, m)
  assert.deepEqual([[...s.items.keys()].sort(), s.put, s.done], [['d1', 'd2', 'd3'], [], 'whole'])
})

test('leaves out what the user does not want, and works without comments', async () => {
  const m = made(), s = new Shelf()
  m.world.noComments = true
  await read(s, m, { skip: ['Money'] })
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['d1', 'd2', 'd4', 'file:a2'], 'whole', []])
  m.world.refused = true
  const o = new Shelf()
  await read(o, m)
  assert.deepEqual([o.done, o.warnings], ['part', ['Documents could not be read.']])
})
