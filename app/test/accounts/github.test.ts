import assert from 'node:assert/strict'
import { test } from 'node:test'
import { QUERIES, github } from '../../src/main/accounts/readers/github'
import { Shelf, service } from './kit'

const repo = (name: string, description = `About ${name}`) => ({ id: `R_${name}`, nameWithOwner: name, url: `https://github.com/${name}`, description, isPrivate: false, stargazerCount: 3, createdAt: '2020-01-01T00:00:00Z', pushedAt: '2026-03-01T10:00:00Z', owner: { login: name.split('/')[0] }, primaryLanguage: { name: 'Rust' }, repositoryTopics: { nodes: [{ topic: { name: 'boats' } }] } })
const said = (login: string | null, body: string, createdAt: string) => ({ author: login ? { login } : null, body, createdAt })
const issue = (n: number, updatedAt: string, more = {}) => ({
  __typename: 'Issue', number: n, title: `Leak number ${n}`, body: '<!-- form -->The hull leaks.', url: `https://github.com/ana/boat/issues/${n}`, createdAt: '2026-01-05T00:00:00Z', updatedAt, author: { login: 'bo' }, repository: { nameWithOwner: 'ana/boat', owner: { login: 'ana' } },
  state: 'OPEN', labels: { nodes: [{ name: 'bug' }] }, assignees: { nodes: [{ login: 'ana' }] }, comments: { nodes: [said(null, 'Tar helps.', '2026-01-06T00:00:00Z')] }, ...more,
})

function made() {
  const world = { repos: [repo('ana/boat'), repo('ana/oar')], stars: [{ starredAt: '2026-02-01T00:00:00Z', node: repo('zed/sail') }], issues: [issue(1, '2026-01-06T00:00:00Z'), issue(2, '2026-01-07T00:00:00Z', { __typename: 'PullRequest', state: undefined, pull: 'OPEN', isDraft: true, reviews: { nodes: [{ ...said('cy', '', '2026-01-08T00:00:00Z'), comments: { nodes: [{ ...said('cy', 'Use copper nails.', '2026-01-08T00:00:01Z'), path: 'hull.rs' }] } }] } })] }
  const page = <T>(nodes: T[]) => ({ nodes, pageInfo: { hasNextPage: false, endCursor: null } })
  const s = service(({ url, headers, json }) => {
    assert.equal(url.href, 'https://api.github.com/graphql')
    if (headers.authorization !== 'Bearer ghp_made_up') return new Response('', { status: 401 })
    const q = json.query as string, v = json.variables as { q?: string; ids?: string[] }
    switch (q) {
      case QUERIES.who: return { data: { viewer: { login: 'ana' } } }
      case QUERIES.repos: return { data: { viewer: { list: page(world.repos) } } }
      case QUERIES.stars: return { data: { viewer: { list: { edges: world.stars, pageInfo: page([]).pageInfo } } } }
      case QUERIES.gists: return { data: { viewer: { list: page([{ id: 'G1', url: 'https://gist.github.com/G1', description: '', createdAt: '2025-01-01T00:00:00Z', updatedAt: '2025-01-01T00:00:00Z', files: [{ name: 'knots.sh' }] }]) } } }
      case QUERIES.files: return { data: { nodes: [{ id: 'G1', files: [{ name: 'knots.sh', text: 'echo bowline' }] }] } }
      case QUERIES.readmes: return { data: { nodes: v.ids!.map(id => ({ id, r0: null, r1: id === 'R_zed/sail' ? { text: '# Sail\nSews sails.' } : null, r2: null, r3: null })) } }
      case QUERIES.issues: {
        const from = /updated:>=(\S+)/.exec(v.q!)![1]!, all = v.q!.startsWith('involves:ana') ? world.issues.filter(i => i.updatedAt >= from) : []
        return { data: { search: { issueCount: all.length, ...page(all) } } }
      }
      case QUERIES.talks: return { data: { search: { issueCount: 0, ...page([]) } } }
    }
  })
  return { ...s, world }
}

test('knows who the key belongs to', async () => {
  const { Web } = await import('../../src/main/accounts/web')
  assert.deepEqual(await github.who(new Web(made().fetch, 0), 'ghp_made_up', { server: '', address: '' }), { name: 'ana on GitHub', me: 'ana' })
  await assert.rejects(github.who(new Web(made().fetch, 0), 'wrong', { server: '', address: '' }), /sign-in has ended/)
})

test('reads all once, then only what changed', async () => {
  const m = made(), shelf = new Shelf(), key = 'ghp_made_up'
  await shelf.read(github, m.fetch, { key })
  assert.deepEqual([...shelf.items.keys()].sort(), ['gist:G1', 'issue:ana/boat#1', 'issue:ana/boat#2', 'repo:ana/boat', 'repo:ana/oar', 'star:zed/sail'])
  assert.equal(shelf.text('star:zed/sail'), 'About zed/sail\nTopics: boats\n# Sail\nSews sails.')
  assert.equal(shelf.item('gist:G1').title, 'knots.sh')
  assert.equal(shelf.text('issue:ana/boat#1'), 'The hull leaks.\nghost: Tar helps.')
  const pull = shelf.item('issue:ana/boat#2')
  assert.deepEqual([pull.kind, pull.extra?.what, pull.extra?.status, pull.people], ['task', 'pull request', 'draft', ['bo', 'ana', 'ghost', 'cy']])
  assert.ok(shelf.text('issue:ana/boat#2').includes('cy on hull.rs: Use copper nails.'))

  // nothing new: few questions and nothing put
  m.asked.length = 0
  await shelf.read(github, m.fetch, { key })
  assert.deepEqual([shelf.put, shelf.gone, shelf.warnings], [[], [], []])
  assert.ok(m.asked.length <= 8 && !m.asked.some(a => a.json.query === QUERIES.readmes), `${m.asked.length} questions`)

  // an issue that changed, a new star, and a repository that is gone (seen when all is gone through again)
  m.world.issues[0] = issue(1, '2026-03-01T00:00:00Z', { state: 'CLOSED' })
  m.world.stars.unshift({ starredAt: '2026-03-02T00:00:00Z', node: repo('zed/mast') })
  m.world.repos.pop()
  await shelf.read(github, m.fetch, { key })
  assert.deepEqual(shelf.put.sort(), ['issue:ana/boat#1', 'star:zed/mast'])
  assert.equal(shelf.item('issue:ana/boat#1').extra?.status, 'closed')
  const c = JSON.parse(shelf.cursor)
  c.at.whole = 0
  shelf.cursor = JSON.stringify(c)
  await shelf.read(github, m.fetch, { key })
  assert.deepEqual(shelf.gone, ['repo:ana/oar'])
})

test('keeps to what the user named, and starts again when that changes', async () => {
  const m = made(), shelf = new Shelf(), key = 'ghp_made_up'
  await shelf.read(github, m.fetch, { key, account: { skip: ['zed'] } })
  assert.ok(!shelf.items.has('star:zed/sail') && shelf.items.has('repo:ana/oar'))
  m.asked.length = 0
  await shelf.read(github, m.fetch, { key, account: { keep: ['ana/boat'] } })
  assert.deepEqual([...new Set(m.asked.flatMap(a => (a.json.variables as { q?: string }).q?.split(' ')[0] ?? []))], ['repo:ana/boat'])
})
