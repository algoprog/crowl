import assert from 'node:assert/strict'
import { test } from 'node:test'
import { airtable } from '../../src/main/accounts/readers/airtable'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const key = 'pat.made-up'
const field = (id: string, name: string, type: string, options = {}) => ({ id, name, type, options })

function made() {
  const world = {
    boats: [
      { id: 'rec1', createdTime: '2026-01-01T00:00:00.000Z', changed: 0, commentCount: 1, fields: { f1: 'Swallow', f2: ['recP'], f3: 0.125, f4: 1200, f5: { id: 'u1', name: 'Ana', email: 'x' }, f6: true, f7: `Built by hand.\n${'Oak and larch. '.repeat(20)}`, f8: ['Oak', 'Red'], f9: '2026-01-05T10:00:00.000Z', f10: 5400, f11: [{ id: 'att1', filename: 'swallow.jpg', type: 'image/jpeg', size: 9, url: 'https://files.example/full', thumbnails: { large: { url: 'https://files.example/large' } } }, { id: 'att2', filename: 'papers.pdf', type: 'application/pdf', size: 9, url: 'https://files.example/papers' }], f12: [3, 3], f13: { label: 'Open', url: 'x' } } },
      { id: 'rec2', createdTime: '2026-01-02T00:00:00.000Z', changed: 0, fields: { f8: ['Tin'] } },
    ] as { id: string; createdTime: string; changed: number; commentCount?: number; fields: Record<string, unknown> }[],
    noScope: false, closed: false,
  }
  const tables = [
    { id: 'tblB', name: 'Boats', description: 'All we ever had', primaryFieldId: 'f1', fields: [field('f1', 'Name', 'singleLineText'), field('f2', 'Port', 'multipleRecordLinks', { linkedTableId: 'tblP' }), field('f3', 'Share', 'percent', { precision: 1 }), field('f4', 'Price', 'currency', { symbol: '€', precision: 2 }), field('f5', 'Owner', 'singleCollaborator'), field('f6', 'Afloat', 'checkbox'), field('f7', 'Story', 'multilineText'), field('f8', 'Colours', 'multipleSelects'), field('f9', 'Changed', 'lastModifiedTime'), field('f10', 'Trip', 'duration'), field('f11', 'Files', 'multipleAttachments'), field('f12', 'Stars', 'multipleLookupValues', { result: { type: 'rating' } }), field('f13', 'Go', 'button')] },
    { id: 'tblP', name: 'Ports', primaryFieldId: 'p1', fields: [field('p1', 'Name', 'singleLineText')] },
  ]
  const s = service(({ url, headers, method }) => {
    assert.equal(method, 'GET')
    if (url.host === 'files.example') { assert.equal(headers.authorization, undefined); return url.pathname === '/papers' ? new Response('%PDF made up') : picture() }
    assert.equal(url.host, 'api.airtable.com')
    if (headers.authorization !== `Bearer ${key}`) return new Response('{}', { status: 401 })
    const q = url.searchParams, path = url.pathname.replace('/v0/', '')
    if (path === 'meta/whoami') return { id: 'usr1' }
    if (path === 'meta/bases') return world.noScope ? new Response('{}', { status: 403 }) : { bases: [{ id: 'app1', name: 'Yard', permissionLevel: 'read' }, { id: 'app2', name: 'Shut', permissionLevel: 'none' }] }
    if (path === 'meta/bases/app1/tables') return { tables }
    if (path === 'app1/tblB/rec1/comments') return { comments: [{ text: 'Thanks @[usr2]', createdTime: '2026-01-04T00:00:00.000Z', author: { name: 'Ana', email: 'x' }, mentioned: { usr2: { displayName: 'Bo' } } }], offset: null }
    if (path === 'app1/tblP') return world.closed ? new Response('{}', { status: 403 }) : { records: q.has('filterByFormula') ? [] : [{ id: 'recP', createdTime: '2026-01-01T00:00:00.000Z', fields: { p1: 'Old harbour' } }] }
    if (path === 'app1/tblB') {
      assert.equal(q.get('returnFieldsByFieldId'), 'true')
      const since = Date.parse(/"(.*?)"/.exec(q.get('filterByFormula') ?? '')?.[1] ?? '1970-01-01T00:00:00Z'), all = world.boats.filter(r => !q.has('filterByFormula') || r.changed > since)
      if (q.get('cellFormat') === 'string') { assert.deepEqual(q.getAll('fields[]'), ['f2']); return { records: all.map(r => ({ ...r, fields: r.fields.f2 ? { f2: 'Old harbour' } : {} })) } }
      const from = Number(q.get('offset') ?? 0)
      return { records: all.slice(from, from + 1), ...(all.length > from + 1 ? { offset: String(from + 1) } : {}) }
    }
  })
  return { ...s, world }
}
/** As if the last reading had been so long ago. */
const earlier = (s: Shelf, change: Record<string, number>) => { const c = JSON.parse(s.cursor!) as { at: object }; Object.assign(c.at, change); s.cursor = JSON.stringify(c) }

test('knows whose token it is, and says which right it lacks', async () => {
  const m = made(), who = (k: string) => airtable.who(new Web(m.fetch, 0), k, { server: '', address: '' })
  assert.deepEqual(await who(key), { name: 'Airtable', me: 'usr1' })
  await assert.rejects(who('wrong'))
  m.world.noScope = true
  await assert.rejects(who(key), /schema\.bases:read/)
})

test('reads rows as one would see them, with files and comments', async () => {
  const s = new Shelf()
  await s.read(airtable, made().fetch, { key })
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['app1/rec1', 'app1/rec2', 'app1/recP', 'app1/tblB', 'app1/tblP', 'file:att2'], 'whole', []])
  const i = s.item('app1/rec1')
  assert.equal(i.parts![0]!.text, 'Swallow\nPort: Old harbour\nShare: 12.5 %\nPrice: €1200.00\nOwner: Ana\nAfloat: yes\nColours: Oak, Red\nTrip: 1:30\nStars: 3')
  assert.deepEqual([i.title, i.parts![1]!.place, i.parts!.at(-1), i.place, i.url, i.people, i.modified], ['Swallow', 'Story', { text: 'Ana: Thanks @Bo', place: '2026-01-04' }, 'Yard / Boats', 'https://airtable.com/app1/tblB/rec1', ['Ana'], Date.parse('2026-01-05T10:00:00Z')])
  assert.deepEqual([s.item('app1/rec2').title, s.pictures.size], ['Colours: Tin', 2])
})

test('looks for changes once a day, and for what is gone once a week', async () => {
  const m = made(), s = new Shelf()
  await s.read(airtable, m.fetch, { key })
  m.asked.length = 0
  await s.read(airtable, m.fetch, { key })
  assert.deepEqual([m.asked.length, s.put], [0, []])

  earlier(s, { daily: 0 })
  Object.assign(m.world.boats[1]!, { changed: Date.now(), fields: { f1: 'Tern' } })
  await s.read(airtable, m.fetch, { key })
  assert.deepEqual([m.asked.length, s.put, s.gone, s.item('app1/rec2').title], [4, ['app1/rec2'], [], 'Tern'])

  earlier(s, { whole: 0 })
  m.world.boats.shift()
  await s.read(airtable, m.fetch, { key })
  assert.deepEqual([[...s.items.keys()].sort(), s.put, s.done], [['app1/rec2', 'app1/recP', 'app1/tblB', 'app1/tblP'], [], 'whole'])
})

test('leaves out what the user does not want, and goes on when a table is refused', async () => {
  const m = made(), s = new Shelf()
  m.world.closed = true
  await s.read(airtable, m.fetch, { key })
  assert.deepEqual([s.done, s.warnings, s.items.has('app1/rec1')], ['part', ['Yard / Ports could not be read.'], true])
  const o = new Shelf()
  await o.read(airtable, m.fetch, { key, account: { skip: ['Boats'] } })
  assert.deepEqual([...o.items.keys()], ['app1/tblP'])
})
