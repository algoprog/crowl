import assert from 'node:assert/strict'
import { test } from 'node:test'
import { linkding } from '../../src/main/accounts/readers/linkding'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const key = 'made-up', server = 'https://links.example'
const mark = (id: number, title: string, more = {}) => ({ id, url: `https://www.news.example/${id}`, title, description: '', notes: '', preview_image_url: null, is_archived: false, unread: false, tag_names: [], date_added: '2026-01-01T00:00:00.000Z', date_modified: '2026-01-02T00:00:00.000Z', ...more })

function made() {
  const world = { marks: [mark(1, 'Hulls', { description: 'How to mend one', notes: 'For *spring*', tag_names: ['boats'], preview_image_url: 'http://127.0.0.1:9090/static/abc.jpg' }), mark(2, '', { unread: true }), mark(3, 'Pay', { tag_names: ['money'] })], old: [mark(4, 'Ropes', { is_archived: true })], refused: false }
  const s = service(({ url, headers, method }) => {
    assert.equal(method, 'GET')
    assert.equal(url.origin, server)
    if (url.pathname === '/static/abc.jpg') return picture()
    if (headers.authorization !== `Token ${key}`) return new Response('{}', { status: 401 })
    if (url.pathname === '/api/user/profile/') return { theme: 'auto' }
    const q = url.searchParams, n = Number(q.get('offset')), all = url.pathname === '/api/bookmarks/' ? world.marks : url.pathname === '/api/bookmarks/archived/' && !world.refused ? world.old : null
    if (!all) return new Response('{}', { status: 403 })
    const l = all.filter(b => Date.parse(b.date_modified) > Date.parse(q.get('modified_since') ?? '1970-01-01'))
    return { count: l.length, next: l.length > n + 100 ? 'x' : null, results: l.slice(n, n + 100) }
  })
  return { ...s, world }
}
const read = (s: Shelf, m: ReturnType<typeof made>, more = {}) => s.read(linkding, m.fetch, { key, account: { with: { server }, ...more } })

test('knows that the token is right', async () => {
  const who = (k: string) => linkding.who(new Web(made().fetch, 0), k, { server, address: '' })
  assert.deepEqual(await who(key), { name: 'Linkding on links.example', me: '' })
  await assert.rejects(who('wrong'))
})

test('reads bookmarks, the archived ones too', async () => {
  const s = new Shelf()
  await read(s, made())
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['1', '2', '3', '4'], 'whole', []])
  assert.deepEqual([s.item('1').parts, s.item('1').place, s.item('1').url], [[{ text: 'How to mend one' }, { text: 'For *spring*', place: 'Note' }, { picture: '1/abc.jpg' }], 'news.example', 'https://www.news.example/1'])
  assert.deepEqual([s.item('2').title, s.item('2').extra, s.item('4').extra], ['https://www.news.example/2', { status: 'unread' }, { status: 'archived' }])
})

test('asks only for what changed, and sees what is gone', async () => {
  const m = made(), s = new Shelf()
  await read(s, m)
  m.asked.length = 0
  Object.assign(m.world.marks[1]!, { title: 'Tides', date_modified: new Date().toISOString() })
  await read(s, m)
  assert.deepEqual([m.asked.length, s.put, s.gone, s.item('2').title], [2, ['2'], [], 'Tides'])

  const c = JSON.parse(s.cursor!) as { at: { whole: number } }
  c.at.whole = 0
  s.cursor = JSON.stringify(c)
  m.world.marks.shift()
  await read(s, m)
  assert.deepEqual([[...s.items.keys()].sort(), s.done], [['2', '3', '4'], 'whole'])
})

test('leaves out what the user does not want, and removes nothing when a part is refused', async () => {
  const m = made(), s = new Shelf()
  m.world.refused = true
  await read(s, m, { skip: ['money'] })
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['1', '2'], 'part', ['Archived bookmarks could not be read.']])
})
