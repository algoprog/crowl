import assert from 'node:assert/strict'
import { test } from 'node:test'
import { QUERIES, gitlab } from '../../src/main/accounts/readers/gitlab'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const SECRET = 'a'.repeat(32), PLAN = 'b'.repeat(32)
const list = <T>(nodes: T[]) => ({ nodes, pageInfo: { hasNextPage: false, endCursor: null } })
const project = (n: number, fullPath: string, lastActivityAt: string) => ({ id: `gid://gitlab/Project/${n}`, fullPath, webUrl: `https://git.example.org/${fullPath}`, description: `About ${fullPath}`, starCount: 2, createdAt: '2020-01-01T00:00:00Z', lastActivityAt, topics: ['boats'], wikiEnabled: true })
const said = (username: string, body: string, filePath?: string) => ({ author: { username }, body, createdAt: '2026-01-06T00:00:00Z', position: filePath ? { filePath } : null })
const item = (iid: string, reference: string, updatedAt: string, more = {}) => ({
  iid, projectId: 7, title: `Leak ${iid}`, description: `<!-- form -->The hull leaks. ![The bow](/uploads/${SECRET}/bow.png) See [plan](/uploads/${PLAN}/plan.pdf)`, webUrl: `https://git.example.org/x/${iid}`, reference, createdAt: '2026-01-05T00:00:00Z', updatedAt,
  author: { username: 'bo' }, assignees: list([{ username: 'ana' }]), labels: list([{ title: 'bug' }]), milestone: { title: 'Spring' }, notes: list([said('cy', 'Tar helps.')]), ...more,
})
const soon = (hours: number) => new Date(Date.now() + hours * 3_600_000).toISOString()

function made() {
  const world = {
    projects: [project(7, 'acme/boat', soon(-1)), project(8, 'acme/oar', '2024-01-01T00:00:00Z')],
    issues: [item('1', 'acme/boat#1', '2026-01-06T00:00:00Z', { issue: 'opened', type: 'ISSUE', dueDate: '2026-02-01' }), item('2', 'acme/boat#2', '2026-01-07T00:00:00Z', { issue: 'closed', type: 'INCIDENT', description: '' })],
    merges: [item('3', 'acme/boat!3', '2026-01-08T00:00:00Z', { merge: 'opened', draft: true, description: 'Nails.', reviewers: list([{ username: 'di' }]), notes: list([said('di', 'Use copper.', 'hull.rs')]) })],
    elsewhere: [item('9', 'zed/sail#9', '2026-01-09T00:00:00Z', { issue: 'opened', type: 'ISSUE', description: 'Torn.' })], stars: [project(20, 'zed/sail', '2025-01-01T00:00:00Z')],
  }
  const s = service(({ url, headers, json, method }) => {
    assert.equal(url.host, 'git.example.org')
    if (headers.authorization !== 'Bearer glpat-made-up') return new Response('{"errors":[{"message":"Invalid token"}]}', { status: 401 })
    if (url.pathname !== '/api/graphql') {
      assert.equal(method, 'GET')
      if (url.pathname.endsWith('/7/wikis')) return [{ slug: 'how/to moor', title: 'How to moor', content: 'Two ropes.' }]
      if (url.pathname.endsWith('/8/wikis')) return undefined
      return url.pathname === `/api/v4/projects/7/uploads/${SECRET}/bow.png` ? picture() : new Response('%PDF-1.4 made up')
    }
    assert.ok((json.query as string).startsWith('query') || json.query === QUERIES.who)
    const v = json.variables as { path?: string; from?: string | null; after?: string | null }
    // one on a page
    const page = (all: { updatedAt: string }[]) => { const got = all.filter(i => !v.from || i.updatedAt >= v.from), at = Number(v.after ?? 0); return { nodes: got.slice(at, at + 1), pageInfo: { hasNextPage: at + 1 < got.length, endCursor: String(at + 1) } } }
    const front = { id: 'x', repository: { blobs: list([{ rawTextBlob: '# Boat\nIt floats.' }]) }, snippets: v.path === 'acme/boat' ? list([{ id: 'gid://gitlab/ProjectSnippet/5', title: 'Knots', description: '', webUrl: 'https://git.example.org/s/5', createdAt: '2025-01-01T00:00:00Z', updatedAt: '2025-01-01T00:00:00Z', author: { username: 'ana' }, blobs: list([{ name: 'knots.sh', rawPlainData: 'echo bowline' }]) }]) : null }
    switch (json.query) {
      case QUERIES.who: return { data: { currentUser: { id: '1', username: 'ana' } } }
      case QUERIES.projects: return { data: { list: list(world.projects) } }
      case QUERIES.stars: return { data: { of: { list: list(world.stars) } } }
      case QUERIES.front: case QUERIES.readme: return { data: { project: front } }
      case QUERIES.issues: return { data: { of: { list: page(v.path === 'acme/boat' ? world.issues : []) } } }
      case QUERIES.merges: return { data: { of: { list: page(v.path === 'acme/boat' ? world.merges : []) } } }
      case QUERIES.wrote: return { data: { list: page([...world.elsewhere, ...world.issues]) } }
      case QUERIES.given: return { data: { list: page([]) } }
      default: return { data: { of: { list: list([]) } } }
    }
  })
  return { ...s, world, asks: () => s.asked.map(a => Object.entries(QUERIES).find(([, q]) => q === a.json.query)?.[0] ?? a.url.pathname) }
}
const account = { with: { server: 'https://git.example.org' } }, key = 'glpat-made-up'
const later = (s: Shelf, more: object) => { const c = JSON.parse(s.cursor); Object.assign(c.at.at, more); s.cursor = JSON.stringify(c) }

test('knows who the key belongs to', async () => {
  assert.deepEqual(await gitlab.who(new Web(made().fetch, 0), key, { server: 'https://git.example.org', address: '' }), { name: 'ana on git.example.org', me: 'ana@git.example.org' })
  await assert.rejects(gitlab.who(new Web(made().fetch, 0), 'wrong', { server: 'https://git.example.org', address: '' }), /sign-in has ended/)
})

test('reads projects, issues, merge requests, wikis, snippets and stars', async () => {
  const m = made(), s = new Shelf()
  await s.read(gitlab, m.fetch, { key, account })
  assert.deepEqual([...s.items.keys()].sort(), [`file:${PLAN}`, 'issue:acme/boat#1', 'issue:acme/boat#2', 'issue:zed/sail#9', 'merge:acme/boat!3', 'project:acme/boat', 'project:acme/oar', 'snippet:5', 'star:zed/sail', 'wiki:acme/boat/how/to moor'])
  assert.equal(s.done, 'whole')
  const i = s.item('issue:acme/boat#1')
  assert.deepEqual([i.title, i.place, i.kind, i.people, i.created, i.extra], ['Leak 1 (#1)', 'acme/boat', 'task', ['bo', 'ana', 'cy'], Date.parse('2026-01-05T00:00:00Z'), { what: 'issue', status: 'opened', labels: ['bug'], milestone: 'Spring', due: '2026-02-01' }])
  assert.ok(s.text(i.id).startsWith('The hull leaks.') && s.text(i.id).includes('cy: Tar helps.'))
  assert.deepEqual(i.parts!.at(-1), { picture: `${SECRET}/bow.png`, text: 'The bow' })
  assert.deepEqual([s.item(`file:${PLAN}`).file, s.item(`file:${PLAN}`).title], [`${PLAN}/plan.pdf`, 'plan'])
  const merge = s.item('merge:acme/boat!3')
  assert.deepEqual([merge.extra?.status, merge.people], ['draft', ['bo', 'ana', 'di']])
  assert.ok(s.text(merge.id).includes('di on hull.rs: Use copper.'))
  assert.equal(s.item('wiki:acme/boat/how/to moor').url, 'https://git.example.org/acme/boat/-/wikis/how/to%20moor')
  assert.equal(s.text('project:acme/boat'), 'About acme/boat\nTopics: boats\n# Boat\nIt floats.')
  assert.deepEqual([s.item('star:zed/sail').kind, s.item('star:zed/sail').starred], ['bookmark', true])
})

test('asks little the next time, and sees what changed and what is gone', async () => {
  const m = made(), s = new Shelf()
  await s.read(gitlab, m.fetch, { key, account })
  m.asked.length = 0
  await s.read(gitlab, m.fetch, { key, account })
  assert.deepEqual([s.put, s.gone, s.warnings], [[], [], []])
  assert.deepEqual(m.asks(), ['projects', 'front', 'issues', 'merges', 'who', 'authored', 'assigned', 'reviews', 'wrote', 'given'])

  // hours later nothing moved: no project is looked at
  later(s, { 'gid://gitlab/Project/7': Date.now() + 5 * 3_600_000 })
  m.asked.length = 0
  await s.read(gitlab, m.fetch, { key, account })
  assert.ok(!m.asks().includes('front'))

  // a new comment
  m.world.projects[0]!.lastActivityAt = soon(6)
  Object.assign(m.world.issues[1]!, { updatedAt: soon(6), notes: list([said('cy', 'Tar helps.'), said('ana', 'It did.')]) })
  await s.read(gitlab, m.fetch, { key, account })
  assert.deepEqual(s.put, ['issue:acme/boat#2'])
  assert.ok(s.text('issue:acme/boat#2').endsWith('ana: It did.'))

  // once a week all is gone through again: an issue and a star that are no longer there
  m.world.issues.shift()
  m.world.stars.pop()
  const c = JSON.parse(s.cursor)
  c.at.whole = 0
  s.cursor = JSON.stringify(c)
  await s.read(gitlab, m.fetch, { key, account })
  assert.deepEqual([s.gone.sort(), s.put], [[`file:${PLAN}`, 'issue:acme/boat#1', 'star:zed/sail'], []])
})

test('keeps to what the user named, and takes nothing out when a project could not be read', async () => {
  const m = made(), s = new Shelf()
  await s.read(gitlab, m.fetch, { key, account: { ...account, skip: ['acme/oar', 'zed'] } })
  assert.ok(!s.items.has('project:acme/oar') && !s.items.has('star:zed/sail') && !s.items.has('issue:zed/sail#9') && s.items.has('project:acme/boat'))
  const again = new Shelf()
  await again.read(gitlab, async (url, init) => (init.body?.includes(JSON.stringify(QUERIES.front)) && init.body.includes('acme/oar') ? new Response('', { status: 403 }) : m.fetch(url, init)), { key, account })
  assert.deepEqual([again.done, again.warnings], ['part', ['acme/oar could not be read.']])
})
