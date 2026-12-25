import assert from 'node:assert/strict'
import { test } from 'node:test'
import { atlassian } from '../../src/main/accounts/readers/atlassian'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const SITE = 'https://acme.atlassian.net', BASIC = `Basic ${Buffer.from('ana@example.org:token').toString('base64')}`
const ana = { displayName: 'Ana Li' }, bo = { displayName: 'Bo Kim' }
const soon = () => new Date(Date.now() + 1000).toISOString()
const issue = (n: number, updated: string, more: Record<string, unknown> = {}, said: [typeof ana, string][] = []) => ({
  id: `${1000 + n}`, key: `BOAT-${n}`,
  fields: {
    summary: `Leak ${n}`, project: { key: 'BOAT', name: 'Boats' }, created: '2026-01-05T10:00:00.000+0100', updated, duedate: '2026-02-01', labels: ['hull'], status: { name: 'In Progress' }, issuetype: { name: 'Bug' }, priority: { name: 'High' }, assignee: ana, reporter: bo, attachment: [], customfield_7: [{ name: 'Sprint 1' }, { name: 'Sprint 2' }], customfield_8: {},
    comment: { total: said.length, comments: said.slice(-20).map(([author], i) => ({ id: `${n}-${i}`, author, created: '2026-01-06T00:00:00.000+0000' })) }, ...more,
  },
  renderedFields: { description: '<p>The hull <b>leaks</b>.</p>', customfield_8: '<ul><li>No water</li></ul>', comment: { comments: said.slice(-20).map(([, body], i) => ({ id: `${n}-${i}`, body: `<p>${body}</p>` })) } },
})
const page = (id: string, type: string, title: string, when: string, more = {}) => ({ id, type, title, space: { key: 'DOC', name: 'Handbook' }, body: { view: { value: `<h1>${title}</h1><p>Two ropes &amp; a knot.</p>` } }, history: { createdBy: ana, createdDate: '2026-01-01T00:00:00.000Z' }, version: { when, by: bo, number: 1 }, _links: { webui: `/spaces/DOC/${id}` }, ...more })

function made(o: { scoped?: boolean; jira?: boolean } = {}) {
  const many = Array.from({ length: 25 }, (_, i): [typeof ana, string] => [bo, `Word ${i}`])
  const world = {
    issues: [
      issue(1, '2026-01-06T10:00:00.000+0100', { attachment: [{ id: '51', filename: 'bow.png', size: 9, created: '2026-01-05T10:00:00.000+0100', author: bo }, { id: '52', filename: 'plan.pdf', size: 9, created: '2026-01-05T10:00:00.000+0100', author: ana }, { id: '53', filename: 'film.mp4', size: 9, created: '2026-01-05T10:00:00.000+0100' }] }, [[ana, 'Tar helps.']]),
      issue(2, '2026-01-07T10:00:00.000+0100', {}, many),
    ],
    pages: [page('1', 'page', 'How to moor', '2026-01-02T00:00:00.000Z'), page('2', 'blogpost', 'Summer trip', '2026-01-03T00:00:00.000Z')],
    around: [page('c1', 'comment', 'Re', '2026-01-04T00:00:00.000Z', { container: { id: '1' }, body: { view: { value: '<p>Three!</p>' } } }), page('att1', 'attachment', 'knot.png', '2026-01-04T00:00:00.000Z', { container: { id: '1' }, extensions: { fileSize: 9 } }), page('att2', 'attachment', 'tides.pdf', '2026-01-04T00:00:00.000Z', { container: { id: '2' }, extensions: { fileSize: 9 } })],
  }
  const at = o.scoped ? 'https://api.atlassian.com/ex' : SITE
  const s = service(({ url, headers, json, method }) => {
    if (url.host === 'media.example') { assert.equal(headers.authorization, undefined); return url.pathname.endsWith('png') ? picture() : new Response('%PDF-1.4 made up') }
    if (url.pathname === '/_edge/tenant_info') return { cloudId: 'cloud-1' }
    if (headers.authorization !== BASIC || !url.href.startsWith(at)) return new Response('', { status: 401 })
    const path = url.pathname.replace(/^\/ex\/\w+\/cloud-1/, '')
    assert.ok(method === 'GET' || path === '/rest/api/3/search/jql', `${method} ${path}`)
    if (path.startsWith('/rest/') && o.jira === false) return new Response('', { status: 404 })
    if (path === '/rest/api/3/myself' || path === '/wiki/rest/api/user/current') return { accountId: 'u1', displayName: 'Ana Li' }
    if (path === '/rest/api/3/field') return [{ id: 'summary', name: 'Summary' }, { id: 'customfield_7', name: 'Sprint', schema: { custom: 'com.pyxis.greenhopper.jira:gh-sprint' } }, { id: 'customfield_8', name: 'Done when', schema: { custom: 'com.atlassian.jira.plugin.system.customfieldtypes:textarea' } }]
    if (path === '/rest/api/3/search/jql') {
      const [, minutes, date] = /^updated >= (?:-(\d+)m|"([\d-]+)")/.exec(json.jql as string)!, from = minutes ? Date.now() - Number(minutes) * 60_000 : Date.parse(date!)
      const all = world.issues.filter(i => Date.parse(i.fields.updated) >= from), n = Number(json.nextPageToken ?? 0)
      return { issues: all.slice(n, n + 1), ...(n + 1 < all.length ? { nextPageToken: String(n + 1) } : { isLast: true }) }
    }
    if (path.startsWith('/rest/api/3/issue/1002/comment')) { const n = Number(url.searchParams.get('startAt')); return { total: 25, comments: many.slice(n, n + 10).map(([author, x], i) => ({ id: String(n + i), author, created: '2026-01-06T00:00:00.000+0000', renderedBody: `<p>${x}</p>` })) } }
    if (path.startsWith('/rest/api/3/attachment/content/')) return new Response('', { status: 303, headers: { location: `https://media.example/${path.endsWith('51') ? 'a.png' : 'b.pdf'}?signed=1` } })
    if (path === '/wiki/rest/api/content/search') {
      const cql = url.searchParams.get('cql')!, from = /lastmodified >= "([\d-]+)"/.exec(cql)?.[1], ids = [...cql.matchAll(/(?:container|id)=(\w+)/g)].map(m => m[1]!)
      const all = (cql.startsWith('type in (page') ? world.pages.filter(p => !ids.length || ids.includes(p.id)) : world.around.filter(x => !ids.length || ids.includes((x as unknown as { container: { id: string } }).container.id))).filter(x => !from || x.version.when.slice(0, 10) >= from)
      const n = Number(url.searchParams.get('cursor') ?? 0), next = new URLSearchParams(url.searchParams)
      next.set('cursor', String(n + 2))
      return { results: all.slice(n, n + 2), _links: n + 2 < all.length ? { next: `/rest/api/content/search?${next}` } : {} }
    }
    const file = /^\/wiki\/rest\/api\/content\/\d\/child\/attachment\/(\w+)\/download$/.exec(path)?.[1]
    if (file) return new Response('', { status: 302, headers: { location: `https://media.example/${file === 'att1' ? 'a.png' : 'b.pdf'}` } })
  })
  return { ...s, world }
}
const typed = { server: SITE, address: 'ana@example.org' }, key = 'token', account = { with: { ...typed, jira: SITE, wiki: SITE } }

test('knows who it is, which of the two are there, and keys with only some rights', async () => {
  const who = (o?: Parameters<typeof made>[0], k = key) => atlassian.who(new Web(made(o).fetch, 0), k, typed)
  assert.deepEqual(await who(), { name: 'Ana Li on acme.atlassian.net', me: 'u1', with: { jira: SITE, wiki: SITE } })
  assert.deepEqual((await who({ jira: false }))?.with, { jira: '', wiki: SITE })
  assert.deepEqual((await who({ scoped: true }))?.with, { jira: 'https://api.atlassian.com/ex/jira/cloud-1', wiki: 'https://api.atlassian.com/ex/confluence/cloud-1' })
  assert.equal(await who({}, 'wrong'), null)
})

test('reads issues with all their comments, pages, blog posts, pictures and documents', async () => {
  const m = made(), s = new Shelf()
  await s.read(atlassian, m.fetch, { key, account })
  assert.deepEqual([[...s.items.keys()].sort(), s.done], [['file:52', 'file:att2-1', 'issue:1001', 'issue:1002', 'page:1', 'page:2'], 'whole'])
  const i = s.item('issue:1001')
  assert.deepEqual([i.title, i.place, i.url, i.author, i.people, i.created], ['Leak 1 (BOAT-1)', 'Boats', `${SITE}/browse/BOAT-1`, 'Bo Kim', ['Bo Kim', 'Ana Li'], Date.parse('2026-01-05T09:00:00Z')])
  assert.deepEqual(i.extra, { what: 'Bug', status: 'In Progress', labels: ['hull'], assignee: 'Ana Li', priority: 'High', due: '2026-02-01', sprint: 'Sprint 2' })
  assert.equal(s.text(i.id), 'The hull leaks.\nDone when: - No water\nAna Li: Tar helps.\nbow.png')
  assert.ok(s.pictures.has('51/bow.png'))
  // more than the twenty a search gives
  assert.ok(s.text('issue:1002').includes('Word 0') && s.text('issue:1002').includes('Word 24'))
  const p = s.item('page:1')
  assert.deepEqual([p.title, p.kind, p.place, p.url, p.people], ['How to moor', 'document', 'Handbook', `${SITE}/wiki/spaces/DOC/1`, ['Ana Li', 'Bo Kim']])
  assert.equal(s.text('page:1'), 'How to moor\nTwo ropes & a knot.\nAna Li: Three!\nknot.png')
  assert.deepEqual([s.item('file:att2-1').file, s.item('file:att2-1').place], ['att2-1/tides.pdf', 'Handbook / Summer trip'])
})

test('asks only for what changed, and finds what is gone once a week', async () => {
  const m = made(), s = new Shelf()
  await s.read(atlassian, m.fetch, { key, account })
  m.asked.length = 0
  await s.read(atlassian, m.fetch, { key, account })
  assert.deepEqual([m.asked.length, s.put, s.gone, s.done], [3, [], [], 'part'])

  m.world.issues[0]!.fields.updated = soon()
  m.world.issues[0]!.fields.status = { name: 'Done' }
  m.world.around.push(page('c2', 'comment', 'Re', soon(), { container: { id: '2' }, body: { view: { value: 'Lovely.' } } }))
  await s.read(atlassian, m.fetch, { key, account })
  assert.deepEqual([s.put, s.item('issue:1001').extra?.status], [['issue:1001', 'page:2'], 'Done'])
  assert.ok(s.text('page:2').endsWith('Ana Li: Lovely.'))

  m.world.issues.pop()
  m.world.pages.shift()
  const c = JSON.parse(s.cursor)
  c.at.whole = 0
  s.cursor = JSON.stringify(c)
  await s.read(atlassian, m.fetch, { key, account })
  assert.deepEqual([s.gone.sort(), s.put, s.done], [['issue:1002', 'page:1'], [], 'whole'])
})

test('leaves out projects and spaces the user does not want', async () => {
  const s = new Shelf()
  await s.read(atlassian, made().fetch, { key, account: { ...account, skip: ['BOAT'] } })
  assert.deepEqual([...s.items.keys()].sort(), ['file:att2-1', 'page:1', 'page:2'])
  await s.read(atlassian, made().fetch, { key, account: { ...account, keep: ['Boats'] } })
  assert.deepEqual(s.put.sort(), ['file:52', 'issue:1001', 'issue:1002'])
})
