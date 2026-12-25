import assert from 'node:assert/strict'
import { test } from 'node:test'
import { asana } from '../../src/main/accounts/readers/asana'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const key = 'made-up-token', ANA = { gid: 'u1', name: 'Ana Li' }, BO = { gid: 'u2', name: 'Bo Kim' }, BOAT = { gid: 'p1', name: 'Boat' }
const project = (gid: string, name: string, more = {}) => ({ gid, name, notes: '', permalink_url: `https://app.asana.com/0/${gid}`, archived: false, completed: false, created_at: '2026-01-01T00:00:00.000Z', due_on: null, owner: BO, members: [ANA, BO], team: null, current_status_update: null, project_brief: null, ...more })
const task = (gid: string, name: string, more = {}) => ({ gid, name, notes: '', permalink_url: `https://app.asana.com/0/0/${gid}`, completed: false, created_at: '2026-01-02T00:00:00.000Z', modified_at: '2026-01-03T00:00:00.000Z', due_on: null, assignee: null, created_by: BO, parent: null, num_subtasks: 0, tags: [], memberships: [{ project: BOAT, section: { gid: 's1', name: 'Doing' } }], custom_fields: [], ...more })

function made() {
  const world = {
    projects: [project('p1', 'Boat', { notes: 'All about it', team: { gid: 'g1', name: 'Yard' }, current_status_update: { title: 'On its way', text: 'Paint is dry.' }, project_brief: { text: 'A boat for four.' } })],
    lists: {
      p1: [
        task('t1', 'Mend the hull', { notes: 'It leaks at the bow.', assignee: ANA, num_subtasks: 1, tags: [{ gid: 'l1', name: 'urgent' }], due_on: '2026-02-01', custom_fields: [{ name: 'Size', display_value: 'Large' }, { name: 'Cost', display_value: null }] }),
        task('t2', 'Buy rope', { completed: true }),
      ],
      me: [task('t1', 'seen before'), task('t4', 'Call the harbour', { memberships: [], assignee: ANA })],
    } as Record<string, ReturnType<typeof task>[]>,
    subs: [task('t3', 'Dry it', { parent: { gid: 't1', name: 'Mend the hull' }, memberships: [] })],
    said: { t1: [{ text: 'Done soon', created_at: '2026-01-03T00:00:00.000Z', created_by: BO }] } as Record<string, object[]>,
    files: { t1: [
      { gid: 'f1', name: 'bow.png', resource_subtype: 'asana', download_url: 'https://files.example/bow.png?signed', view_url: null, permanent_url: 'https://app.asana.com/f1', created_at: '2026-01-03T00:00:00.000Z' },
      { gid: 'f2', name: 'plan.pdf', resource_subtype: 'asana', download_url: 'https://files.example/plan.pdf?signed', view_url: null, permanent_url: 'https://app.asana.com/f2', created_at: '2026-01-03T00:00:00.000Z' },
      { gid: 'f3', name: 'Tides', resource_subtype: 'gdrive', download_url: null, view_url: 'https://drive.example/tides', permanent_url: null, created_at: '2026-01-03T00:00:00.000Z' },
    ] } as Record<string, object[]>,
  }
  const s = service(({ url, headers, method }) => {
    assert.equal(method, 'GET')
    if (url.host === 'files.example') { assert.equal(headers.authorization, undefined); return url.pathname.endsWith('png') ? picture() : new Response('%PDF-1.4 made up') }
    assert.equal(url.host, 'app.asana.com')
    if (headers.authorization !== `Bearer ${key}`) return new Response('', { status: 401 })
    const q = url.searchParams, path = url.pathname.replace('/api/1.0', ''), [, id, what] = /^\/tasks\/(\w+)\/(\w+)$/.exec(path) ?? []
    // two pages, to see that both are asked for
    const page = (all: object[]) => (q.get('offset') || all.length < 2 ? { data: q.get('offset') ? all.slice(1) : all, next_page: null } : { data: all.slice(0, 1), next_page: { offset: 'more' } })
    if (path === '/users/me') return { data: { ...ANA, workspaces: [{ gid: 'w1', name: 'Harbour' }] } }
    if (path === '/projects') return page(world.projects)
    if (path === '/tasks') return page(world.lists[q.get('project') ?? 'me']!.filter(t => t.modified_at >= (q.get('modified_since') ?? '')))
    if (path === '/attachments') return page(world.files[q.get('parent')!] ?? [])
    if (what === 'subtasks') return page(id === 't1' ? world.subs : [])
    if (what === 'stories') { assert.equal(q.get('resource_subtype'), 'comment_added'); return page(world.said[id!] ?? []) }
  })
  return { ...s, world }
}

test('knows whose key it is', async () => {
  const who = (k: string) => asana.who(new Web(made().fetch, 0), k, { server: '', address: '' })
  assert.deepEqual(await who(key), { name: 'Ana Li on Asana', me: 'u1' })
  await assert.rejects(who('wrong'), /sign-in has ended/)
})

test('reads projects, tasks and subtasks with comments, pictures and documents', async () => {
  const m = made(), s = new Shelf()
  await s.read(asana, m.fetch, { key })
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['file:f2', 'project:p1', 't1', 't2', 't3', 't4'], 'whole', []])
  const i = s.item('t1')
  assert.deepEqual([i.title, i.place, i.author, i.people], ['Mend the hull', 'Harbour / Boat', 'Bo Kim', ['Bo Kim', 'Ana Li']])
  assert.deepEqual(i.extra, { status: 'Doing', assignee: 'Ana Li', labels: ['urgent'], due: '2026-02-01' })
  assert.equal(s.text('t1'), 'It leaks at the bow.\nSize: Large\nTides: https://drive.example/tides\nBo Kim: Done soon\nbow.png')
  assert.deepEqual([s.item('t2').extra?.status, s.item('t3').place, s.item('t4').place], ['done', 'Harbour / Boat / Mend the hull', 'Harbour'])
  assert.equal(s.text('project:p1'), 'All about it\nA boat for four.\nOn its way\nPaint is dry.')
  assert.equal(s.item('file:f2').file, 'f2/plan.pdf')
})

test('asks for little when nothing changed, and sees what changed and what is gone', async () => {
  const m = made(), s = new Shelf()
  await s.read(asana, m.fetch, { key })
  m.asked.length = 0
  await s.read(asana, m.fetch, { key })
  assert.deepEqual([m.asked.length, s.put, s.gone], [4, [], []])

  m.world.lists.p1![1] = task('t2', 'Buy thick rope', { modified_at: new Date().toISOString() })
  await s.read(asana, m.fetch, { key })
  assert.deepEqual([s.put, s.gone, s.item('t2').title], [['t2'], [], 'Buy thick rope'])

  // a week later: one was deleted, and what did not change keeps its documents
  m.world.lists.me!.pop()
  const c = JSON.parse(s.cursor)
  c.at.whole = 0
  s.cursor = JSON.stringify(c)
  await s.read(asana, m.fetch, { key })
  assert.deepEqual([s.done, s.put, s.gone], ['whole', [], ['t4']])
})

test('reads only the user’s own projects in a large workspace, and none that is not wanted', async () => {
  const m = made(), s = new Shelf()
  for (let n = 0; n < 60; n++) m.world.projects.push(project(`o${n}`, `Other ${n}`, { members: [BO] }))
  await s.read(asana, m.fetch, { key })
  assert.deepEqual([...s.items.keys()].filter(k => k.startsWith('project:')), ['project:p1'])
  const other = new Shelf()
  await other.read(asana, made().fetch, { key, account: { skip: ['Yard'] } })
  assert.deepEqual([...other.items.keys()], ['t4'])
})

test('goes on when a project is refused, and takes nothing for deleted then', async () => {
  const m = made(), s = new Shelf()
  await s.read(asana, async (url, init) => (url.includes('project=p1') ? new Response('', { status: 403 }) : m.fetch(url, init)), { key })
  assert.deepEqual([s.done, s.warnings], ['part', ['Boat could not be read.']])
})
