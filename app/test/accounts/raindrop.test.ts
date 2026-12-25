import assert from 'node:assert/strict'
import { test } from 'node:test'
import { raindrop } from '../../src/main/accounts/readers/raindrop'
import { away } from '../../src/main/accounts/readers/some'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const key = 'made-up'
const mark = (_id: number, title: string, more = {}) => ({ _id, title, link: `https://boats.example/${_id}`, excerpt: '', note: '', cover: '', created: '2026-01-02T00:00:00.000Z', lastUpdate: '2026-01-03T00:00:00.000Z', domain: 'boats.example', type: 'link', tags: [] as string[], important: false, collection: { $id: -1 }, highlights: [] as object[], ...more })

function made() {
  const world = {
    marks: [
      mark(1, 'Mend a hull', { excerpt: 'All about tar.', note: 'For spring', cover: 'https://img.example/hull.jpg', tags: ['sea'], important: true, collection: { $id: 12 }, highlights: [{ text: 'Dry it first', note: 'Yes' }] }),
      mark(2, 'Rope', { cover: 'https://shut.example/rope.jpg' }),
      mark(3, 'At home', { cover: 'https://192.168.1.1/x.png' }),
      mark(4, 'plan.pdf', { link: 'https://api.raindrop.io/v2/raindrop/4/file', type: 'document', file: { name: 'plan.pdf', size: 9, type: 'application/pdf' } }),
    ],
    trash: [] as object[], changed: [] as object[],
  }
  const s = service(({ url, headers, method }) => {
    assert.equal(method, 'GET')
    if (url.host !== 'api.raindrop.io') {
      assert.equal(headers.authorization, undefined)
      if (url.host === 'shut.example') return new Response('', { status: 401 })
      return url.host === 'img.example' ? picture() : assert.fail(`asked ${url.host}`)
    }
    if (headers.authorization !== `Bearer ${key}`) return new Response('', { status: 401 })
    if (url.pathname === '/v2/raindrop/4/file') return new Response('%PDF-1.4 made up')
    const path = url.pathname.replace('/rest/v1/', ''), q = url.searchParams
    if (path === 'user') return { user: { _id: 32, fullName: 'Ana Li' } }
    if (path === 'collections') return { items: [{ _id: 11, title: 'Boat' }] }
    if (path === 'collections/childrens') return { items: [{ _id: 12, title: 'Repairs', parent: { $id: 11 } }] }
    if (path === 'raindrops/-99') { assert.ok(q.get('search')); return { items: world.trash, count: world.trash.length } }
    if (path === 'raindrops/0') {
      if (q.get('search')) assert.match(q.get('search')!, /^lastUpdate:>\d{4}-\d\d-\d\d$/)
      const all = q.get('search') ? world.changed : world.marks, from = Number(q.get('page')) * 50
      return { items: all.slice(from, from + 50), count: all.length }
    }
  })
  return { ...s, world }
}

test('knows whose key it is', async () => {
  const who = (k: string) => raindrop.who(new Web(made().fetch, 0), k, { server: '', address: '' })
  assert.deepEqual(await who(key), { name: 'Ana Li on Raindrop.io', me: '32' })
  await assert.rejects(who('wrong'), /sign-in has ended/)
})

test('reads bookmarks with notes, highlights, covers and files, whatever a stranger’s host answers', async () => {
  const m = made(), s = new Shelf()
  for (let n = 100; n < 160; n++) m.world.marks.push(mark(n, `Mark ${n}`))
  await s.read(raindrop, m.fetch, { key })
  assert.deepEqual([s.items.size, s.done, s.warnings], [64, 'whole', []])
  const i = s.item('1')
  assert.deepEqual([i.title, i.place, i.starred, i.url, i.kind], ['Mend a hull', 'Boat / Repairs', true, 'https://boats.example/1', 'bookmark'])
  assert.equal(s.text('1'), 'All about tar.\nNote: For spring\nDry it first\nNote: Yes')
  assert.deepEqual([i.extra, i.parts!.filter(p => p.picture).length], [{ what: 'link', site: 'boats.example', labels: ['sea'] }, 1])
  assert.deepEqual([s.item('2').parts!.length, s.item('2').place, s.item('4').file], [1, 'Unsorted', '4/plan.pdf'])
})

test('asks for what changed only, and sees what was put in the bin or is gone', async () => {
  const m = made(), s = new Shelf()
  await s.read(raindrop, m.fetch, { key })
  m.asked.length = 0
  m.world.changed = [m.world.marks[0]!]
  await s.read(raindrop, m.fetch, { key })
  assert.deepEqual([m.asked.length, s.put, s.gone], [4, [], []])

  m.world.changed = [mark(2, 'Thick rope')]
  m.world.trash = [mark(3, 'At home')]
  await s.read(raindrop, m.fetch, { key })
  assert.deepEqual([s.put, s.gone, s.item('2').title], [['2'], ['3'], 'Thick rope'])

  m.world.marks.splice(1, 2)
  const c = JSON.parse(s.cursor)
  c.at.whole = 0
  s.cursor = JSON.stringify(c)
  await s.read(raindrop, m.fetch, { key })
  assert.deepEqual([s.done, s.put, s.gone], ['whole', [], ['2']])
})

test('leaves out collections and tags the user does not want', async () => {
  const s = new Shelf()
  await s.read(raindrop, made().fetch, { key, account: { skip: ['Boat'] } })
  assert.deepEqual([...s.items.keys()], ['2', '3', '4'])
})

test('fetches covers from public hosts only', () => {
  assert.deepEqual(['https://img.example/a.jpg', 'http://img.example/a.jpg', 'https://10.0.0.1/a', 'https://[::1]/a', 'https://localhost/a', 'https://nas.local/a', 'https://me:pw@img.example/a', '', null].map(away), [true, false, false, false, false, false, false, false, false])
})
