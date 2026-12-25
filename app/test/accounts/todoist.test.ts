import assert from 'node:assert/strict'
import { test } from 'node:test'
import { todoist } from '../../src/main/accounts/readers/todoist'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const DAY = 86_400_000, ago = (days: number) => new Date(Date.now() - days * DAY).toISOString()
const task = (id: string, content: string, more = {}) => ({ id, project_id: 'p1', section_id: null as string | null, parent_id: null, content, description: '', priority: 1, labels: [] as string[], due: null, added_by_uid: 'u1', responsible_uid: null, checked: false, is_deleted: false, added_at: ago(300), updated_at: ago(200), completed_at: null as string | null, ...more })
const note = (id: string, item_id: string, posted_uid: string, content: string, file_attachment: object | null = null) => ({ id, item_id, posted_uid, content, posted_at: ago(100), is_deleted: false, file_attachment })

function made() {
  const world = {
    items: [task('t1', 'Buy **rope** at [the shop](https://shop.example)', { description: 'Ten metres', section_id: 's1', priority: 4, labels: ['boat'], due: { date: '2026-02-01' }, responsible_uid: 'u2' }), task('t2', 'Coil it', { parent_id: 't1' })],
    done: [task('t3', 'Paint the hull', { checked: true, completed_at: ago(90), note_count: 1 })],
    notes: [note('n1', 't1', 'u2', 'Blue one', { file_name: 'rope.png', file_url: 'https://files.todoist.com/a/rope.png', file_size: 9 }), note('n2', 't1', 'u1', '', { file_name: 'bill.pdf', file_url: 'https://files.todoist.com/a/bill.pdf', file_size: 9 })],
    projects: [{ id: 'p1', name: 'Boat', description: 'All about it', is_deleted: false, created_at: ago(300), updated_at: ago(300) }],
    // what was changed since the last question
    fresh: { items: [] as object[], projects: [] as object[] }, stamp: 1,
  }
  const s = service(({ url, headers, json, method }) => {
    if (url.host === 'cdn.example') { assert.equal(headers.authorization, undefined); return url.pathname.endsWith('png') ? picture() : new Response('%PDF-1.4 made up') }
    if (headers.authorization !== 'Bearer made-up') return new Response('', { status: 401 })
    if (url.host === 'files.todoist.com') return new Response('', { status: 302, headers: { location: `https://cdn.example${url.pathname}` } })
    assert.equal(url.host, 'api.todoist.com')
    if (url.pathname === '/api/v1/sync') {
      assert.ok(!('commands' in json))
      const user = { id: 'u1', full_name: 'Ana Li', joined_at: ago(300) }, all = json.sync_token === '*'
      return { sync_token: `mark-${world.stamp}`, user, collaborators: [{ id: 'u2', full_name: 'Bo Kim' }], sections: all ? [{ id: 's1', name: 'Shopping', is_deleted: false }] : [], project_notes: [], ...(all ? { items: world.items, notes: world.notes, projects: world.projects } : { items: world.fresh.items, notes: [], projects: world.fresh.projects }) }
    }
    assert.equal(method, 'GET')
    if (url.pathname === '/api/v1/comments') return { results: [note('n3', 't3', 'u2', 'Two coats')], next_cursor: null }
    if (url.pathname === '/api/v1/tasks/completed/by_completion_date') {
      const from = url.searchParams.get('since')!, to = url.searchParams.get('until')!
      assert.ok(Date.parse(to) - Date.parse(from) < 89 * DAY)
      return { items: world.done.filter(t => t.completed_at! >= from && t.completed_at! < to), next_cursor: null }
    }
  })
  return { ...s, world }
}
const key = 'made-up'

test('knows whose key it is', async () => {
  assert.deepEqual(await todoist.who(new Web(made().fetch, 0), key, { server: '', address: '' }), { name: 'Ana Li on Todoist', me: 'u1' })
  await assert.rejects(todoist.who(new Web(made().fetch, 0), 'wrong', { server: '', address: '' }), /sign-in has ended/)
})

test('reads open and done tasks, comments, files and projects', async () => {
  const m = made(), s = new Shelf()
  await s.read(todoist, m.fetch, { key })
  assert.deepEqual([...s.items.keys()].sort(), ['file:n2', 'project:p1', 't1', 't2', 't3'])
  const t = s.item('t1')
  assert.deepEqual([t.title, t.place, t.kind, t.people, t.url], ['Buy rope at the shop', 'Boat / Shopping', 'task', ['Ana Li', 'Bo Kim'], 'https://app.todoist.com/app/task/t1'])
  assert.deepEqual(t.extra, { status: 'open', labels: ['boat'], due: '2026-02-01', priority: 'P1', assignee: 'Bo Kim' })
  assert.ok(s.text('t1').includes('Ten metres\nBo Kim: Blue one') && s.pictures.has('n1/rope.png'))
  assert.equal(s.item('t2').extra?.parent, 'Buy rope at the shop')
  assert.deepEqual([s.item('t3').extra?.status, s.text('t3')], ['done', 'Paint the hull\nBo Kim: Two coats'])
  assert.deepEqual([s.item('file:n2').file, s.item('file:n2').title], ['n2/bill.pdf', 'bill.pdf'])
})

test('asks once when nothing is new, and follows what was done, changed and deleted', async () => {
  const m = made(), s = new Shelf()
  await s.read(todoist, m.fetch, { key })
  m.asked.length = 0
  await s.read(todoist, m.fetch, { key })
  assert.deepEqual([m.asked.length, s.put, s.gone], [1, [], []])

  // one is done now, one is new, and a done one was deleted
  const [, coil] = m.world.items.splice(1, 1, task('t4', 'Row home'))
  assert.equal(coil, undefined)
  m.world.done = [task('t2', 'Coil it', { checked: true, completed_at: ago(0.001) })]
  m.world.fresh.items = [task('t2', 'Coil it', { checked: true }), task('t3', '', { is_deleted: true }), task('t4', 'Row home')]
  await s.read(todoist, m.fetch, { key })
  assert.deepEqual([s.put.sort(), s.gone, s.item('t2').extra?.status], [['t2', 't4'], ['t3'], 'done'])

  // its document goes with a task that was deleted
  m.world.fresh.items = [task('t1', '', { is_deleted: true })]
  m.world.items.shift()
  await s.read(todoist, m.fetch, { key })
  assert.deepEqual([...new Set(s.gone)], ['t1', 'file:n2'])

  // deleted, and not told so
  m.world.items.pop()
  await s.read(todoist, m.fetch, { key })
  assert.deepEqual([s.put, s.gone.includes('t4')], [[], true])
})

test('leaves out projects and labels the user does not want', async () => {
  const s = new Shelf()
  await s.read(todoist, made().fetch, { key, account: { skip: ['boat'] } })
  assert.equal(s.items.size, 0)
})
