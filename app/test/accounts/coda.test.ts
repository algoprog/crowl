import assert from 'node:assert/strict'
import { test } from 'node:test'
import { coda } from '../../src/main/accounts/readers/coda'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const key = 'made-up', ana = { name: 'Ana', email: 'x' }, bo = { name: 'Bo', email: 'y' }
const doc = (id: string, name: string, updatedAt = '2026-01-05T00:00:00.000Z') => ({ id, name, browserLink: `https://docs.example/${id}`, ownerName: 'Ana', createdAt: '2026-01-01T00:00:00.000Z', updatedAt, folder: { name: 'Plans' }, workspace: { name: 'Yard' } })
const page = (id: string, name: string, more = {}) => ({ id, name, browserLink: `https://docs.example/${id}`, contentType: 'canvas', authors: [ana], createdBy: ana, createdAt: '2026-01-01T00:00:00.000Z', updatedAt: '2026-01-02T00:00:00.000Z', ...more })
const row = (id: string, name: string, values = {}) => ({ id, name, browserLink: `https://docs.example/${id}`, createdAt: '2026-01-01T00:00:00.000Z', updatedAt: '2026-01-02T00:00:00.000Z', values: { c1: name, ...values } })
const says = (style: string, content: string, lineLevel = 0) => ({ id: content, type: 'line', itemContent: { style, format: 'plainText', content, lineLevel } })

function made() {
  const world = {
    docs: [doc('D1', 'Boats'), doc('D2', 'Money')],
    pages: [page('p1', 'Start'), page('p2', 'Hulls', { parent: { id: 'p1' } })],
    rows: [row('i1', 'Swallow', { c2: 0.5, c3: ['Oak', 'Larch'], c4: '2026-02-03T00:00:00.000-08:00', c5: 'https://pics.example/swallow', c6: true, c7: 'https://files.example/x' }), row('i2', 'Tern')],
    changed: [] as ReturnType<typeof row>[], tokenGone: false, noTable: false,
  }
  const s = service(({ url, headers, method }) => {
    assert.equal(method, 'GET')
    if (url.host === 'pics.example') { assert.equal(headers.authorization, undefined); return picture() }
    assert.equal(url.host, 'docs.superhuman.com')
    if (headers.authorization !== `Bearer ${key}`) return new Response('{}', { status: 401 })
    const q = url.searchParams, path = url.pathname.replace('/apis/v1', '')
    if (path === '/whoami') return { name: 'Ana', loginId: 'x' }
    if (path === '/docs') return { items: world.docs }
    if (path === '/docs/D1/pages') return { items: world.pages }
    if (path === '/docs/D1/pages/p1/content') return q.get('pageToken') ? { items: [says('bulletedList', 'Saw', 1)] } : { items: [says('h1', 'Tools'), says('paragraph', '')], nextPageToken: 'n' }
    if (path === '/docs/D1/pages/p2/content') return { items: [says('paragraph', 'Oak lasts')] }
    if (path === '/docs/D1/tables') return { items: [{ id: 'g1', name: 'Fleet', tableType: 'table' }, { id: 'v1', name: 'Fleet by age', tableType: 'view' }] }
    if (path === '/docs/D1/tables/g1/columns') return { items: [['c1', 'Name', 'text'], ['c2', 'Share', 'percent'], ['c3', 'Wood', 'select'], ['c4', 'Built', 'date'], ['c5', 'Look', 'image'], ['c6', 'Afloat', 'checkbox'], ['c7', 'Papers', 'attachments']].map(([id, name, type]) => ({ id, name, format: { type } })) }
    if (path === '/docs/D1/tables/g1/rows') {
      if (world.noTable) return new Response('{}', { status: 403 })
      if (q.has('syncToken')) return world.tokenGone ? new Response('{}', { status: 400 }) : { items: world.changed, nextSyncToken: 's2' }
      return { items: world.rows, nextSyncToken: 's1' }
    }
    if (path === '/docs/D1/comments') return { items: [{ id: 'm1', state: 'Active', createdAt: '2026-01-03T00:00:00.000Z', updatedAt: '2026-01-04T00:00:00.000Z' }] }
    if (path === '/docs/D1/comments/m1') return { id: 'm1', state: 'Active', createdAt: '2026-01-03T00:00:00.000Z', updatedAt: '2026-01-04T00:00:00.000Z', createdBy: bo, anchor: 'Oak', content: 'Larch too?', replies: [{ content: 'Yes', createdBy: ana, createdAt: '2026-01-04T00:00:00.000Z' }], location: { type: 'page', pageId: 'p2' } }
    if (path.startsWith('/docs/D2/')) return { items: [] }
  })
  return { ...s, world }
}

test('knows whose token it is', async () => {
  const who = (k: string) => coda.who(new Web(made().fetch, 0), k, { server: '', address: '' })
  assert.deepEqual(await who(key), { name: 'Ana on Coda', me: 'x' })
  await assert.rejects(who('wrong'))
})

test('reads pages, the rows of tables and comments', async () => {
  const s = new Shelf()
  await s.read(coda, made().fetch, { key })
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['D1', 'D1/comment:m1', 'D1/i1', 'D1/i2', 'D1/p1', 'D1/p2', 'D2'], 'whole', []])
  assert.deepEqual([s.text('D1/p1'), s.item('D1/p2').place], ['# Tools\n  - Saw', 'Yard / Plans / Boats / Start'])
  assert.equal(s.item('D1/i1').parts![0]!.text, 'Name: Swallow\nShare: 50 %\nWood: Oak, Larch\nBuilt: 2026-02-03\nAfloat: yes')
  assert.deepEqual([s.item('D1/i1').place, s.pictures.size], ['Yard / Plans / Boats / Fleet', 1])
  assert.deepEqual([s.text('D1/comment:m1'), s.item('D1/comment:m1').place], ['Oak\nBo: Larch too?\nAna: Yes', 'Yard / Plans / Boats / Hulls'])
})

test('asks only for documents that changed, and in them for what changed', async () => {
  const m = made(), s = new Shelf()
  await s.read(coda, m.fetch, { key })
  m.asked.length = 0
  await s.read(coda, m.fetch, { key })
  assert.deepEqual([m.asked.length, s.put, s.gone], [1, [], []])

  m.world.docs[0] = doc('D1', 'Boats', '2026-01-09T00:00:00.000Z')
  m.world.pages.pop()
  m.world.changed = [row('i2', 'Old tern')]
  await s.read(coda, m.fetch, { key })
  assert.deepEqual([s.put.sort(), s.gone, s.item('D1/i2').title], [['D1', 'D1/i2'], ['D1/p2'], 'Old tern'])

  // Coda no longer knows how far Crowler had come, and later a row is gone
  m.world.docs[0] = doc('D1', 'Boats', '2026-01-10T00:00:00.000Z')
  m.world.tokenGone = true
  await s.read(coda, m.fetch, { key })
  assert.equal(s.item('D1/i2').title, 'Tern')
  const c = JSON.parse(s.cursor!) as { at: { whole: number } }
  c.at.whole = 0
  s.cursor = JSON.stringify(c)
  m.world.rows.pop()
  m.world.docs.pop()
  await s.read(coda, m.fetch, { key })
  assert.deepEqual([[...s.items.keys()].sort(), s.done], [['D1', 'D1/comment:m1', 'D1/i1', 'D1/p1'], 'whole'])
})

test('leaves out what the user does not want, and goes on when a table is refused', async () => {
  const m = made(), s = new Shelf()
  m.world.noTable = true
  await s.read(coda, m.fetch, { key, account: { skip: ['Money'] } })
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['D1', 'D1/comment:m1', 'D1/p1', 'D1/p2'], 'part', ['Boats / Fleet could not be read.']])
})
