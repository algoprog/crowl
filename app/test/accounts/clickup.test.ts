import assert from 'node:assert/strict'
import { test } from 'node:test'
import { clickup } from '../../src/main/accounts/readers/clickup'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const key = 'pk_made_up', ana = { id: 1, username: 'Ana' }, bo = { id: 2, username: 'Bo' }, T = Date.parse('2026-01-01T00:00:00Z')
const at = (days: number) => String(T + days * 86_400_000)
const task = (id: string, name: string, days: number, more = {}) => ({
  id, custom_id: null, name, text_content: '', markdown_description: '', status: { status: 'to do', type: 'open' }, date_created: at(0), date_updated: at(days), due_date: null, parent: null, url: `https://app.clickup.com/t/${id}`, creator: ana, assignees: [], tags: [], checklists: [], custom_fields: [],
  list: { id: 'l1', name: 'Repairs' }, folder: { id: 'f1', name: 'hidden', hidden: true }, space: { id: 's1' }, ...more,
})

function made() {
  const world = {
    tasks: [
      task('t1', 'Mend the hull', 3, {
        markdown_description: '**Before** spring', assignees: [bo], tags: [{ name: 'wood' }], due_date: at(30), checklists: [{ name: 'Tools', items: [{ name: 'Saw', resolved: true }, { name: 'Glue', resolved: false }] }],
        custom_fields: [{ name: 'Size', type: 'drop_down', type_config: { options: [{ id: 'a', name: 'Small', orderindex: 0 }, { id: 'b', name: 'Large', orderindex: 1 }] }, value: 1 }, { name: 'Port', type: 'short_text', value: 'Old harbour' }, { name: 'Empty', type: 'number' }],
      }),
      task('t2', 'Buy rope', 2, { parent: 't1' }), task('t3', 'Payroll', 1, { list: { id: 'l2', name: 'Money' } }),
    ],
    files: { t1: [{ id: 'a1.png', title: 'Hull.png', extension: 'png', url: 'https://t1.p.files.example/a1/Hull.png', date: T, size: 9 }, { id: 'a2.pdf', title: 'Plan', extension: 'pdf', url: 'https://t1.p.files.example/a2/Plan.pdf', date: T, size: 9 }] } as Record<string, object[]>,
    docs: [{ id: 'd1', name: 'Handbook', date_updated: T, parent: { id: 's1', type: 4 }, creator: 1 }],
    pages: [{ id: 'p1', name: 'Start', content: 'Welcome', date_created: T, creator_id: 1, pages: [{ id: 'p2', name: 'Knots', content: 'A bowline.\n![Bowline](https://t1.p.files.example/knot.png)', date_created: T, date_edited: T + 5, creator_id: 2 }] }],
    noDocs: false,
  }
  const s = service(({ url, headers, method }) => {
    assert.equal(method, 'GET')
    if (url.host === 't1.p.files.example') { assert.equal(headers.authorization, undefined); return url.pathname.endsWith('.pdf') ? new Response('%PDF made up') : picture() }
    assert.equal(url.host, 'api.clickup.com')
    if (headers.authorization !== key) return new Response('{}', { status: 401 })
    const q = url.searchParams, path = url.pathname.replace('/api', '')
    if (path === '/v2/user') return { user: { ...ana, email: 'x' } }
    if (path === '/v2/team') return { teams: [{ id: '9', name: 'Yard', members: [{ user: ana }, { user: bo }] }] }
    if (path === '/v2/team/9/space') return { spaces: [{ id: 's1', name: 'Boats' }] }
    if (path === '/v2/team/9/task') return { tasks: world.tasks.filter(t => Number(t.date_updated) > Number(q.get('date_updated_gt') ?? 0)), last_page: true }
    if (path === '/v2/task/t1/comment') return { comments: [{ id: 'c1', comment_text: 'Which wood?', user: bo, date: at(1), reply_count: '1' }] }
    if (path === '/v2/comment/c1/reply') return { comments: [{ id: 'c2', comment_text: 'Oak', user: ana, date: at(2) }] }
    if (/comment$/.test(path)) return { comments: [] }
    if (path.startsWith('/v2/task/')) return { attachments: world.files[path.split('/').at(-1)!] ?? [] }
    if (path === '/v3/workspaces/9/docs') return world.noDocs ? new Response('{}', { status: 403 }) : { docs: world.docs, next_cursor: '' }
    if (path === '/v3/workspaces/9/docs/d1/pages') return world.pages
  })
  return { ...s, world }
}

test('knows whose token it is', async () => {
  assert.deepEqual(await clickup.who(new Web(made().fetch, 0), key, { server: '', address: '' }), { name: 'Ana on ClickUp', me: '1' })
  await assert.rejects(clickup.who(new Web(made().fetch, 0), 'pk_wrong', { server: '', address: '' }))
})

test('reads tasks with comments, fields and files, and the pages of documents', async () => {
  const s = new Shelf()
  await s.read(clickup, made().fetch, { key })
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['file:a2.pdf', 'page:p1', 'page:p2', 't1', 't2', 't3'], 'whole', []])
  assert.equal(s.text('t1'), '**Before** spring\nSize: Large\nPort: Old harbour\n[x] Saw\n[ ] Glue\nBo: Which wood?\nAna: Oak\nHull.png')
  assert.deepEqual([s.item('t1').place, s.item('t1').people, s.item('t1').modified, s.item('t1').extra], ['Yard / Boats / Repairs', ['Ana', 'Bo'], T + 3 * 86_400_000, { status: 'to do', assignee: 'Bo', labels: ['wood'], due: '2026-01-31' }])
  assert.deepEqual([s.item('page:p2').title, s.item('page:p2').place, s.item('page:p2').author, s.item('page:p2').url], ['Knots', 'Yard / Boats / Handbook / Start', 'Bo', 'https://app.clickup.com/9/v/dc/d1/p2'])
  assert.equal(s.pictures.size, 3)
})

test('asks only for what changed, and sees what is gone', async () => {
  const m = made(), s = new Shelf()
  await s.read(clickup, m.fetch, { key })
  m.asked.length = 0
  await s.read(clickup, m.fetch, { key })
  assert.deepEqual([m.asked.length, s.put, s.gone], [4, [], []])

  // changed just now: a task without its document, and a document without a page
  const later = Date.now()
  Object.assign(m.world.tasks[0]!, { name: 'Mend the hull now', date_updated: String(later) })
  m.world.files.t1!.pop()
  m.world.docs[0]!.date_updated = later
  m.world.pages[0]!.pages = []
  await s.read(clickup, m.fetch, { key })
  assert.deepEqual([s.put, s.gone.sort(), s.item('t1').title], [['t1'], ['file:a2.pdf', 'page:p2'], 'Mend the hull now'])

  // once a week all is gone through, without asking for the comments of each task again
  const c = JSON.parse(s.cursor!) as { at: { whole: number } }
  c.at.whole = 0
  s.cursor = JSON.stringify(c)
  m.world.tasks.pop()
  m.asked.length = 0
  await s.read(clickup, m.fetch, { key })
  assert.deepEqual([[...s.items.keys()].sort(), s.done, m.asked.length], [['page:p1', 't1', 't2'], 'whole', 5])
})

test('leaves out what the user does not want, and goes on when documents are refused', async () => {
  const m = made(), s = new Shelf()
  m.world.noDocs = true
  await s.read(clickup, m.fetch, { key, account: { skip: ['Money'] } })
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['file:a2.pdf', 't1', 't2'], 'part', ['The documents of Yard could not be read.']])
})
