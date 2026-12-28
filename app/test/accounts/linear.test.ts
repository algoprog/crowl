import assert from 'node:assert/strict'
import { test } from 'node:test'
import { QUERIES, linear } from '../../src/main/accounts/readers/linear'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const said = (name: string, body: string, createdAt: string, more = {}) => ({ body, createdAt, user: { name }, ...more })
const thing = (id: string, updatedAt: string) => ({ id, url: `https://linear.app/acme/${id}`, createdAt: '2026-01-01T00:00:00.000Z', updatedAt, trashed: null as true | null, creator: { name: 'Bo Kim' } })
const issue = (n: number, updatedAt: string, more = {}) => ({
  ...thing(`i${n}`, updatedAt), identifier: `BOAT-${n}`, title: `Leak ${n}`, description: 'The hull leaks.\n![The bow](https://uploads.linear.app/w1/f1/p1)\n[plan.pdf](https://uploads.linear.app/w1/f2/d1) ![](https://elsewhere.example/x.png)', dueDate: '2026-02-01', priorityLabel: 'High', state: { name: 'In Progress' }, team: { name: 'Boats', key: 'BOAT' }, project: { name: 'Spring' }, assignee: { name: 'Ana Li' },
  labels: { nodes: [{ name: 'bug' }] }, attachments: { nodes: [{ title: 'Fix the hull', subtitle: null, url: 'https://git.example/1' }] }, comments: { nodes: [said('Ana Li', 'It did.', '2026-01-03T00:00:00.000Z'), said('Cy', 'Tar helps.', '2026-01-02T00:00:00.000Z')] }, ...more,
})

function made() {
  const world = {
    issues: [issue(2, '2026-01-07T00:00:00.000Z', { description: null }), issue(1, '2026-01-06T00:00:00.000Z')],
    projects: [{ ...thing('p1', '2026-01-05T00:00:00.000Z'), name: 'Spring', description: 'All boats ready', content: '# Plan', targetDate: '2026-04-01', status: { name: 'Started' }, lead: { name: 'Ana Li' }, teams: { nodes: [{ name: 'Boats' }] }, updates: { nodes: [said('Ana Li', 'Half done.', '2026-01-05T00:00:00.000Z')] } }],
    initiatives: [{ ...thing('n1', '2026-01-05T00:00:00.000Z'), name: 'Go further', description: null, content: null, targetDate: null, status: 'Active', owner: { name: 'Bo Kim' }, updates: { nodes: [] } }],
    documents: [{ ...thing('d1', '2026-01-05T00:00:00.000Z'), title: 'How to moor', content: 'Two ropes.', project: { name: 'Spring' }, initiative: null, team: null, issue: null, comments: { nodes: [] } }],
  }
  type Row = { updatedAt: string; comments?: { nodes: { createdAt: string }[] } }
  const s = service(({ url, headers, json, method }) => {
    if (url.host === 'elsewhere.example') throw new Error('asked elsewhere')
    if (headers.authorization !== 'lin_api_made_up') return new Response('{"errors":[{"extensions":{"code":"AUTHENTICATION_ERROR"}}]}', { status: 400 })
    if (url.host === 'uploads.linear.app') { assert.equal(method, 'GET'); return url.pathname.endsWith('p1') ? picture() : new Response('%PDF-1.4 made up') }
    assert.equal(url.href, 'https://api.linear.app/graphql')
    if (json.query === QUERIES.who) return { data: { viewer: { id: 'u1' }, organization: { name: 'Acme' } } }
    const of = Object.entries(QUERIES).find(([, q]) => q === json.query)![0] as keyof typeof world, v = json.variables as { filter: { or?: { updatedAt?: { gte: string } }[]; updatedAt?: { gte: string } }; after: string | null }
    const from = (v.filter.updatedAt ?? v.filter.or![0]!.updatedAt)!.gte, at = Number(v.after ?? 0)
    const all = (world[of] as Row[]).filter(x => x.updatedAt >= from || (v.filter.or && x.comments?.nodes.some(c => c.createdAt >= from)))
    return { data: { list: { nodes: all.slice(at, at + 1), pageInfo: { hasNextPage: at + 1 < all.length, endCursor: String(at + 1) } } } }
  })
  return { ...s, world }
}
const key = 'lin_api_made_up'

test('knows whose key it is', async () => {
  assert.deepEqual(await linear.who(new Web(made().fetch, 0), key, { server: '', address: '' }), { name: 'Acme on Linear', me: 'u1' })
  await assert.rejects(linear.who(new Web(made().fetch, 0), 'wrong', { server: '', address: '' }), /sign-in has ended/)
})

test('reads issues, projects, initiatives and documents', async () => {
  const m = made(), s = new Shelf()
  await s.read(linear, m.fetch, { key })
  assert.deepEqual([[...s.items.keys()].sort(), s.done], [['d1', 'file:d1', 'i1', 'i2', 'n1', 'p1'], 'whole'])
  const i = s.item('i1')
  assert.deepEqual([i.title, i.place, i.kind, i.author, i.people, i.extra], ['Leak 1 (BOAT-1)', 'Boats / Spring', 'task', 'Bo Kim', ['Bo Kim', 'Ana Li', 'Cy'], { what: 'issue', status: 'In Progress', labels: ['bug'], assignee: 'Ana Li', priority: 'High', due: '2026-02-01' }])
  assert.ok(s.text('i1').includes('Cy: Tar helps.\nAna Li: It did.\nFix the hull · https://git.example/1'))
  assert.deepEqual(i.parts!.at(-1), { picture: 'p1/p1.png', text: 'The bow' })
  assert.deepEqual([s.item('file:d1').file, s.item('file:d1').place], ['d1/plan.pdf', 'Boats / Spring / Leak 1 (BOAT-1)'])
  assert.deepEqual([s.text('p1'), s.item('p1').kind, s.item('p1').extra?.status], ['All boats ready\n\n# Plan\nAna Li: Half done.', 'document', 'Started'])
  assert.equal(s.text('n1'), 'Go further')
})

test('asks only for what is new: a comment, a change, what was put in the trash', async () => {
  const m = made(), s = new Shelf()
  await s.read(linear, m.fetch, { key })
  m.asked.length = 0
  await s.read(linear, m.fetch, { key })
  assert.deepEqual([m.asked.length, s.put, s.gone, s.done], [4, [], [], 'part'])

  const now = new Date(Date.now() + 1000).toISOString()
  m.world.issues[1]!.comments.nodes.push(said('Bo Kim', 'Thanks!', now))
  Object.assign(m.world.issues[0]!, { trashed: true, updatedAt: now })
  Object.assign(m.world.documents[0]!, { content: 'Three ropes.', updatedAt: now })
  await s.read(linear, m.fetch, { key })
  assert.deepEqual([s.put.sort(), s.gone], [['d1', 'i1'], ['i2']])
  assert.ok(s.text('i1').includes('Bo Kim: Thanks!'))
})

test('leaves out what the user does not want, and stops when asked to come back later', async () => {
  const m = made(), s = new Shelf()
  await s.read(linear, m.fetch, { key, account: { skip: ['BOAT'] } })
  assert.deepEqual([...s.items.keys()].sort(), ['d1', 'n1', 'p1'])
  await s.read(linear, async () => Response.json({ errors: [{ extensions: { code: 'RATELIMITED' } }] }, { status: 400 }), { key, account: { skip: ['BOAT'] } })
  assert.deepEqual([s.done, s.warnings], ['part', ['Linear asks for a longer pause. Crowler goes on later.']])
})
