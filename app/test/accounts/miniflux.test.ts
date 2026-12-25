import assert from 'node:assert/strict'
import { test } from 'node:test'
import { miniflux } from '../../src/main/accounts/readers/miniflux'
import { Web } from '../../src/main/accounts/web'
import { Shelf, service } from './kit'

const key = 'made-up', server = 'https://news.example'
const entry = (id: number, title: string, status: string, starred = false, more = {}) => ({ id, status, title, url: `https://blog.example/${id}`, published_at: '2026-01-01T10:00:00+01:00', changed_at: '2026-01-02T00:00:00Z', content: `<p>About ${id} &amp; more.</p>`, author: 'Bo', starred, tags: ['sea'], feed: { title: 'Boat blog', category: { title: 'Hobbies' } }, ...more })

function made() {
  const world = { entries: [entry(1, 'Hulls', 'read', true), entry(2, '', 'unread', true), entry(3, 'Ropes', 'read', false, { feed: { title: 'Bank', category: { title: 'Money' } } }), entry(4, 'Not opened', 'unread')], refused: false }
  const s = service(({ url, headers, method }) => {
    assert.equal(method, 'GET')
    assert.equal(url.origin, server)
    if (headers['x-auth-token'] !== key) return new Response('{}', { status: 401 })
    if (url.pathname === '/v1/me') return { id: 5, username: 'ana' }
    if (url.pathname !== '/v1/entries') return
    if (world.refused) return new Response('{}', { status: 400 })
    const q = url.searchParams, l = world.entries.filter(e => (!q.has('starred') || e.starred) && (!q.has('status') || e.status === q.get('status')) && Date.parse(e.changed_at) / 1000 > Number(q.get('changed_after') ?? 0))
    return { total: l.length, entries: l.slice(Number(q.get('offset')), Number(q.get('offset')) + 100) }
  })
  return { ...s, world }
}
const read = (s: Shelf, m: ReturnType<typeof made>, more = {}) => s.read(miniflux, m.fetch, { key, account: { with: { server }, ...more } })

test('knows whose key it is', async () => {
  const who = (k: string) => miniflux.who(new Web(made().fetch, 0), k, { server, address: '' })
  assert.deepEqual(await who(key), { name: 'ana on news.example', me: '5' })
  await assert.rejects(who('wrong'))
})

test('reads what was starred or read, not what only came in', async () => {
  const s = new Shelf()
  await read(s, made())
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['1', '2', '3'], 'whole', []])
  const i = s.item('1')
  assert.deepEqual([i.title, i.place, i.starred, i.created, i.extra, s.text('1')], ['Hulls', 'Hobbies / Boat blog', true, Date.parse('2026-01-01T09:00:00Z'), { labels: ['sea'] }, 'About 1 & more.'])
  assert.equal(s.item('2').title, 'About 2 & more.')
})

test('asks only for what changed: read since, or no longer starred', async () => {
  const m = made(), s = new Shelf(), changed_at = new Date().toISOString()
  await read(s, m)
  m.asked.length = 0
  await read(s, m)
  assert.deepEqual([m.asked.length, s.put, s.gone], [1, [], []])
  Object.assign(m.world.entries[1]!, { starred: false, changed_at })
  Object.assign(m.world.entries[3]!, { status: 'read', changed_at })
  await read(s, m)
  assert.deepEqual([s.put, s.gone], [['4'], ['2']])

  const c = JSON.parse(s.cursor!) as { at: { whole: number } }
  c.at.whole = 0
  s.cursor = JSON.stringify(c)
  m.world.entries.shift()
  await read(s, m)
  assert.deepEqual([[...s.items.keys()].sort(), s.done], [['3', '4'], 'whole'])
})

test('leaves out what the user does not want, and says when articles are refused', async () => {
  const m = made(), s = new Shelf()
  await read(s, m, { skip: ['Money'] })
  assert.deepEqual([...s.items.keys()].sort(), ['1', '2'])
  m.world.refused = true
  await read(s, m, { skip: ['Money'] })
  assert.deepEqual([s.items.size, s.done, s.warnings], [2, 'part', ['Articles could not be read.']])
})
