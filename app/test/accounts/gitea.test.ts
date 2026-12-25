import assert from 'node:assert/strict'
import { test } from 'node:test'
import { gitea } from '../../src/main/accounts/readers/gitea'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const key = 'made-up', server = 'https://git.example', ANA = { id: 1, login: 'ana', full_name: 'Ana Li' }, BO = { id: 2, login: 'bo', full_name: '' }
const repo = (id: number, full_name: string, more = {}) => ({ id, full_name, description: 'All about it', html_url: `${server}/${full_name}`, private: true, archived: false, empty: false, has_wiki: false, has_issues: true, has_pull_requests: true, language: 'Go', topics: ['boats'], created_at: '2026-01-01T00:00:00Z', updated_at: '2026-01-02T00:00:00Z', ...more })
const issue = (id: number, number: number, title: string, more = {}) => ({ id, number, title, body: '', html_url: `${server}/x/${number}`, state: 'open', user: BO as object | null, assignees: null as object[] | null, labels: [] as object[], comments: 0, created_at: '2026-01-02T00:00:00Z', updated_at: '2026-01-03T00:00:00Z', due_date: null as string | null, assets: [] as object[], pull_request: null as object | null, ...more })
const asset = (uuid: string, name: string) => ({ id: 1, uuid, name, size: 9, browser_download_url: `https://elsewhere.example/${uuid}`, created_at: '2026-01-02T00:00:00Z' })

function made() {
  const world = {
    repos: [repo(1, 'ana/boat', { has_wiki: true }), repo(2, 'yard/tools', { empty: true, topics: null })],
    issues: {
      'ana/boat': [
        issue(11, 1, 'Hull leaks', { body: 'See ![the bow](/attachments/aaa-1)', comments: 1, assignees: [ANA], labels: [{ name: 'bug' }], due_date: '2026-02-01T00:00:00Z', assets: [asset('aaa-1', 'image.png'), asset('aaa-2', 'plan.pdf')] }),
        issue(12, 2, 'Add tar', { pull_request: { merged: true }, state: 'closed' }),
      ],
      'yard/tools': [],
    } as Record<string, ReturnType<typeof issue>[]>,
    elsewhere: [issue(13, 7, 'A wish', { user: ANA, repository: { full_name: 'other/thing' } })],
    wiki: [{ title: 'How to tar', sub_url: 'How-to-tar', html_url: `${server}/w`, last_commit: { sha: 's1', author: { name: 'Bo', date: '2026-01-02T00:00:00Z' } } }],
  }
  const s = service(({ url, headers, method }) => {
    assert.deepEqual([method, url.host], ['GET', 'git.example'])
    if (headers.authorization !== `token ${key}`) return new Response('', { status: 401 })
    const path = url.pathname.replace('/api/v1', ''), q = url.searchParams
    if (path === '/attachments/aaa-1') return picture()
    if (path === '/attachments/aaa-2') return new Response('%PDF-1.4 made up')
    // one at a time, though fifty were asked for
    const list = (all: object[]) => { const n = Number(q.get('page')); return Response.json(all.slice(n - 1, n), { headers: { 'x-total-count': `${all.length}` } }) }
    if (path === '/user') return ANA
    if (path === '/user/repos') return list(world.repos)
    if (path === '/user/starred') return list([repo(9, 'other/star')])
    if (path === '/repos/issues/search') return list(q.has('created') ? world.elsewhere : [])
    const [, name, what] = /^\/repos\/(\w+\/\w+)\/(.+)$/.exec(path) ?? []
    if (what === 'issues') return list(world.issues[name!]!.filter(i => !q.has('since') || i.updated_at >= q.get('since')!))
    if (what === 'issues/1/comments') return [{ body: 'Not any more', user: ANA, created_at: '2026-01-03T00:00:00Z', html_url: '', assets: [] }]
    if (what === 'raw/README.md' && name !== 'yard/tools') return new Response('# Boat')
    if (what === 'wiki/pages') return list(world.wiki)
    if (what === 'wiki/page/How-to-tar') return { content_base64: Buffer.from('Heat it först').toString('base64') }
  })
  return { ...s, world }
}
const account = { with: { server } }
const back = (s: Shelf, more: object) => { const c = JSON.parse(s.cursor); Object.assign(c.at, more); s.cursor = JSON.stringify(c) }

test('knows whose key it is', async () => {
  const who = (k: string) => gitea.who(new Web(made().fetch, 0), k, { server, address: '' })
  assert.deepEqual(await who(key), { name: 'ana on git.example', me: '1' })
  await assert.rejects(who('wrong'), /sign-in has ended/)
})

test('reads repositories, issues, pull requests, wikis and stars', async () => {
  const s = new Shelf()
  await s.read(gitea, made().fetch, { key, account })
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['file:aaa-2', 'issue:11', 'issue:12', 'issue:13', 'repo:1', 'repo:2', 'star:9', 'wiki:1/How-to-tar'], 'whole', []])
  const i = s.item('issue:11')
  assert.deepEqual([i.title, i.place, i.author, i.people], ['Hull leaks (#1)', 'ana/boat', 'bo', ['bo', 'Ana Li']])
  assert.deepEqual(i.extra, { what: 'issue', status: 'open', labels: ['bug'], assignee: 'Ana Li', due: '2026-02-01' })
  assert.equal(s.text('issue:11'), 'See ![the bow](/attachments/aaa-1)\nAna Li: Not any more\nthe bow')
  assert.deepEqual([s.item('issue:12').extra?.status, s.item('issue:13').place, s.item('file:aaa-2').file, s.text('wiki:1/How-to-tar')], ['merged', 'other/thing', 'aaa-2/plan.pdf', 'Heat it först'])
  assert.deepEqual([s.text('repo:1'), s.item('star:9').kind], ['All about it\nTopics: boats\n# Boat', 'bookmark'])
})

test('asks little when nothing changed, and sees what changed and what is gone', async () => {
  const m = made(), s = new Shelf()
  await s.read(gitea, m.fetch, { key, account })
  m.asked.length = 0
  await s.read(gitea, m.fetch, { key, account })
  assert.deepEqual([m.asked.length, s.put, s.gone], [8, [], []])

  Object.assign(m.world.issues['ana/boat']![1]!, { title: 'Add more tar', updated_at: new Date().toISOString() })
  await s.read(gitea, m.fetch, { key, account })
  assert.deepEqual([s.put, s.gone], [['issue:12'], []])

  m.world.elsewhere = []
  m.world.wiki = []
  back(s, { whole: 0 })
  await s.read(gitea, m.fetch, { key, account })
  assert.deepEqual([s.done, s.put, s.gone.sort()], ['whole', [], ['issue:13', 'wiki:1/How-to-tar']])
})

test('leaves out what the user does not want, and goes on when a repository is refused', async () => {
  const m = made(), s = new Shelf()
  await s.read(gitea, async (url, init) => (url.includes('/yard/tools/issues') ? new Response('', { status: 403 }) : m.fetch(url, init)), { key, account: { ...account, skip: ['ana', 'other'] } })
  assert.deepEqual([[...s.items.keys()], s.done, s.warnings], [['repo:2'], 'part', ['yard/tools could not be read.']])
})
