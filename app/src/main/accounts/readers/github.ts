import { type Item, type Piece, type Work, reader, time } from '../service'
import { Later, type Web } from '../web'

interface Page { hasNextPage: boolean; endCursor: string | null }
interface List<T> { nodes: (T | null)[]; pageInfo?: Page; totalCount?: number }
type By = { login: string } | null
interface Repo { id: string; nameWithOwner: string; url: string; description: string | null; isPrivate: boolean; stargazerCount: number; createdAt: string; pushedAt: string | null; owner: { login: string }; primaryLanguage: { name: string } | null; repositoryTopics: List<{ topic: { name: string } }> }
interface Gist { id: string; url: string; description: string | null; createdAt: string; updatedAt: string; files: ({ name: string | null; text: string | null } | null)[] }
interface Said { author: By; body: string; createdAt: string; path?: string; comments?: List<Said>; replies?: List<Said> }
interface Issue {
  __typename: 'Issue' | 'PullRequest' | 'Discussion'; number: number; title: string; body: string; url: string; createdAt: string; updatedAt: string; author: By; repository: { nameWithOwner: string; owner: { login: string } }
  state?: string; pull?: string; isDraft?: boolean; category?: { name: string }; labels?: List<{ name: string }> | null; assignees?: List<{ login: string }>; comments: List<Said>; reviews?: List<Said> | null
}

interface Cursor {
  /** For each search, the last change it has seen. */
  at: Record<string, string>
  /** When everything was last gone through, and what there was then. */
  whole: number
  had: string[]
}
type W = Work<Cursor>

const API = 'https://api.github.com/graphql'
const DAY = 86_400_000

const REPO = 'id nameWithOwner url description isPrivate stargazerCount createdAt pushedAt owner { login } primaryLanguage { name } repositoryTopics(first: 20) { nodes { topic { name } } }'
const SAID = 'author { login } body createdAt'
const SHARED = `number title body url createdAt updatedAt author { login } repository { nameWithOwner owner { login } } comments(first: 60) { nodes { ${SAID} } }`
const MARKS = 'labels(first: 20) { nodes { name } } assignees(first: 10) { nodes { login } }'
export const QUERIES = {
  who: 'query { viewer { login } }',
  repos: `query($after: String) { viewer { list: repositories(first: 100, after: $after, affiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER], ownerAffiliations: [OWNER, COLLABORATOR, ORGANIZATION_MEMBER], orderBy: { field: PUSHED_AT, direction: DESC }) { pageInfo { hasNextPage endCursor } nodes { ${REPO} } } } }`,
  stars: `query($after: String) { viewer { list: starredRepositories(first: 100, after: $after, orderBy: { field: STARRED_AT, direction: DESC }) { pageInfo { hasNextPage endCursor } edges { starredAt node { ${REPO} } } } } }`,
  readmes: `query($ids: [ID!]!) { nodes(ids: $ids) { ... on Repository { id ${['README.md', 'readme.md', 'README.rst', 'README'].map((n, i) => `r${i}: object(expression: "HEAD:${n}") { ... on Blob { text } }`).join(' ')} } } }`,
  gists: 'query($after: String) { viewer { list: gists(first: 100, after: $after, privacy: ALL, orderBy: { field: PUSHED_AT, direction: DESC }) { pageInfo { hasNextPage endCursor } nodes { id url description createdAt updatedAt files(limit: 20) { name } } } } }',
  files: 'query($ids: [ID!]!) { nodes(ids: $ids) { ... on Gist { id files(limit: 20) { name text(truncate: 100000) } } } }',
  issues: `query($q: String!, $after: String) { search(query: $q, type: ISSUE, first: 25, after: $after) { issueCount pageInfo { hasNextPage endCursor } nodes { __typename ... on Issue { ${SHARED} ${MARKS} state } ... on PullRequest { ${SHARED} ${MARKS} pull: state isDraft reviews(first: 30) { nodes { ${SAID} comments(first: 15) { nodes { ${SAID} path } } } } } } } }`,
  talks: `query($q: String!, $after: String) { search(query: $q, type: DISCUSSION, first: 25, after: $after) { issueCount: discussionCount pageInfo { hasNextPage endCursor } nodes { __typename ... on Discussion { ${SHARED.replace(/ comments\(.*$/, '')} category { name } comments(first: 40) { nodes { ${SAID} replies(first: 15) { nodes { ${SAID} } } } } } } } }`,
}

const signIn = (web: Web, key: string) => web.sign(/^api\.github\.com$/, { authorization: `Bearer ${key}` })

async function ask<T>(web: Web, query: string, variables: object = {}, warn?: (s: string) => void): Promise<T> {
  const a = await web.json<{ data: T | null; errors?: { type?: string; message: string }[] }>(API, { body: { query, variables } })
  if (a.errors?.some(e => e.type === 'RATE_LIMITED')) throw new Later('GitHub asks for a longer pause. Crowler goes on later.')
  if (a.errors?.some(e => /SAML|single sign-on/i.test(e.message))) warn?.('An organisation wants this key approved for its single sign-on first: on GitHub, open the key and choose “Configure SSO”.')
  if (!a.data) throw new Error('GitHub did not understand Crowler’s question. A newer version of Crowler may help.')
  return a.data
}

async function* list<T>(w: W, query: string): AsyncGenerator<T[]> {
  for (let after: string | null = null; ;) {
    const got: { viewer: { list: List<T> & { edges?: T[] } } } = await ask(w.web, query, { after }, w.warn), l = got.viewer.list
    yield (l.edges ?? l.nodes).filter((x): x is T => x !== null)
    if (!l.pageInfo?.hasNextPage || w.stopped) return
    after = l.pageInfo.endCursor
  }
}
const some = <T>(all: T[], n: number) => Array.from({ length: Math.ceil(all.length / n) }, (_, i) => all.slice(i * n, i * n + n))

export const github = reader<Cursor>({
  id: 'github', name: 'GitHub', about: 'Issues, pull requests, discussions, your repositories, stars and gists', home: 'https://github.com', colour: '#24292f', version: 1, pause: 400,
  key: {
    steps: ['Open the page below and sign in. The boxes Crowler needs are ticked already.', 'Choose how long the key should work, and press “Generate token”.', 'Copy the key, which starts with ghp_, and paste it here.'],
    link: 'https://github.com/settings/tokens/new?description=Crowler&scopes=repo,read:org,read:discussion,gist',
  },
  async who(web, key) {
    signIn(web, key)
    const { viewer } = await ask<{ viewer: { login: string } }>(web, QUERIES.who)
    return { name: `${viewer.login} on GitHub`, me: viewer.login }
  },

  async read(w) {
    signIn(w.web, w.key)
    const c: Cursor = w.cursor ?? { at: {}, whole: 0, had: [] }

    // the user's own things: all of them once a day, else only until nothing is new
    const whole = Date.now() - c.whole > DAY, there: string[] = []
    const same = async (all: { id: string; version: string }[]) => {
      const had = await w.known(all.map(i => i.id))
      const old = all.filter(i => had.get(i.id) === i.version)
      there.push(...all.map(i => i.id))
      await w.same(...old.map(i => i.id))
      return new Set(old.map(i => i.id))
    }
    const each = async <T>(query: string, name: (t: T) => { id: string; version: string } | null, make: (all: T[]) => Promise<Item[]>) => {
      for await (const all of list<T>(w, query)) {
        const named = all.flatMap(t => { const n = name(t); return n ? [{ ...n, t }] : [] })
        const old = await same(named), fresh = named.filter(n => !old.has(n.id))
        for (const part of some(fresh, 20)) {
          await w.put(...(await make(part.map(n => n.t))).map((i, k) => ({ ...i, id: part[k]!.id, version: part[k]!.version })))
          if (w.stopped) return
        }
        if (!whole && !fresh.length) return
      }
    }
    const wanted = (r: Repo) => w.wanted(r.nameWithOwner, r.owner.login)
    await each<Repo>(QUERIES.repos, r => (wanted(r) ? { id: `repo:${r.nameWithOwner}`, version: `${r.pushedAt} ${r.description}` } : null), async all => {
      const texts = await readmes(w, all)
      return all.map(r => ({ ...repo(r), parts: [{ text: about(r) }, ...texts(r)] }))
    })
    await each<{ starredAt: string; node: Repo }>(QUERIES.stars, s => (wanted(s.node) ? { id: `star:${s.node.nameWithOwner}`, version: `${s.starredAt} ${s.node.description}` } : null), async all => {
      const texts = await readmes(w, all.map(s => s.node))
      return all.map(s => ({ ...repo(s.node), kind: 'bookmark', starred: true, created: time(s.starredAt), modified: undefined, parts: [{ text: about(s.node) }, ...texts(s.node)] }))
    })
    await each<Gist>(QUERIES.gists, g => ({ id: `gist:${g.id}`, version: g.updatedAt }), async all => {
      const { nodes } = await ask<{ nodes: (Gist | null)[] }>(w.web, QUERIES.files, { ids: all.map(g => g.id) }, w.warn)
      return all.map(g => ({
        id: '', kind: 'code', title: g.description || g.files[0]?.name || 'Gist', url: g.url, place: 'Gists', created: time(g.createdAt), modified: time(g.updatedAt),
        parts: (nodes.find(n => n?.id === g.id)?.files ?? []).flatMap(f => (f?.text ? [{ text: f.text, place: f.name ?? '' }] : [])),
      }))
    })
    if (w.stopped) return 'part'
    if (whole) {
      const now = new Set(there)
      await w.gone(...c.had.filter(id => !now.has(id)))
      Object.assign(c, { whole: Date.now(), had: there })
    }
    await w.keep(c)

    // issues, pull requests and discussions, the oldest change first, so that a stop loses nothing
    const { viewer: { login } } = await ask<{ viewer: { login: string } }>(w.web, QUERIES.who)
    const names = w.account.keep.filter(k => !/[*?]/.test(k))
    const searches = names.length && names.length === w.account.keep.length ? names.map(n => (n.includes('/') ? `repo:${n}` : `user:${n}`)) : [`involves:${login}`, `user:${login}`]
    for (const [kind, query] of [['', QUERIES.issues], ['talk ', QUERIES.talks]] as const) for (const search of searches) {
      const key = kind + search
      let done = 0, after: string | null = null, at = c.at[key] ?? (w.since ? new Date(w.since).toISOString().slice(0, 19) + 'Z' : '2008-01-01T00:00:00Z'), from = at
      for (;;) {
        const q = `${search} updated:>=${from} sort:updated-asc`
        const got: { search: List<Issue> & { issueCount: number; pageInfo: Page } } = await ask(w.web, query, { q, after }, w.warn), r = got.search
        const all = r.nodes.filter((i): i is Issue => Boolean(i?.url))
        const had = await w.known(all.map(nameOf))
        for (const i of all) {
          at = i.updatedAt > at ? i.updatedAt : at
          if (had.get(nameOf(i)) === i.updatedAt || !w.wanted(i.repository.nameWithOwner, i.repository.owner.login)) continue
          await w.put(issue(i))
        }
        done += r.nodes.length
        w.progress(done, Math.max(done, r.issueCount))
        c.at[key] = at
        await w.keep(c)
        if (w.stopped) return 'part'
        if (r.pageInfo.hasNextPage) { after = r.pageInfo.endCursor; continue }
        // a search gives a thousand at most: the next one starts where this one ended
        if (done < 1000 || at === from) break
        from = at; after = null; done = 0
      }
    }
    return 'part'
  },
})

const about = (r: Repo) => [r.description, r.repositoryTopics.nodes.length ? `Topics: ${r.repositoryTopics.nodes.map(t => t?.topic.name).join(', ')}` : ''].filter(Boolean).join('\n') || r.nameWithOwner
const repo = (r: Repo): Item => ({
  id: '', kind: 'page', title: r.nameWithOwner, url: r.url, place: r.owner.login, author: r.owner.login, created: time(r.createdAt), modified: time(r.pushedAt),
  extra: { stars: r.stargazerCount, ...(r.primaryLanguage ? { language: r.primaryLanguage.name } : {}), ...(r.isPrivate ? { private: true } : {}) },
})
const clean = (s: string) => s.replace(/<!--[\s\S]*?-->/g, '').trim()

/** The front pages of these repositories. */
async function readmes(w: W, all: Repo[]): Promise<(r: Repo) => Piece[]> {
  const { nodes } = await ask<{ nodes: (Record<string, { text?: string | null } | null> & { id: unknown } | null)[] }>(w.web, QUERIES.readmes, { ids: all.map(r => r.id) }, w.warn)
  return r => {
    const n = nodes.find(x => x?.id === r.id), text = n && ['r0', 'r1', 'r2', 'r3'].map(k => n[k]?.text).find(Boolean)
    return text ? [{ text: clean(text).slice(0, 60_000), place: 'README' }] : []
  }
}

const nameOf = (i: Issue) => `${i.__typename === 'Discussion' ? 'talk' : 'issue'}:${i.repository.nameWithOwner}#${i.number}`
const login = (b: By) => b?.login ?? 'ghost'
function issue(i: Issue): Item {
  const got = <T>(l?: List<T> | null) => (l?.nodes ?? []).filter((x): x is T => x !== null)
  const said: Said[] = got(i.comments).flatMap(c => [c, ...got(c.replies)]).concat(got(i.reviews).flatMap(r => [r, ...got(r.comments)])).sort((a, b) => a.createdAt.localeCompare(b.createdAt))
  const status = i.state ?? i.pull
  const what = { Issue: 'issue', PullRequest: 'pull request', Discussion: 'discussion' }[i.__typename]
  return {
    id: nameOf(i), kind: i.__typename === 'Discussion' ? 'post' : 'task', title: `${i.title} (#${i.number})`, url: i.url, place: i.repository.nameWithOwner, author: login(i.author),
    people: [...new Set([login(i.author), ...got(i.assignees).map(a => a.login), ...said.map(s => login(s.author))])], created: time(i.createdAt), modified: time(i.updatedAt), version: i.updatedAt,
    parts: [{ text: clean(i.body) || i.title }, ...said.filter(s => clean(s.body)).map(s => ({ text: `${login(s.author)}${s.path ? ` on ${s.path}` : ''}: ${clean(s.body)}`, place: s.createdAt.slice(0, 10) }))],
    extra: { what, ...(status ? { status: i.isDraft && status === 'OPEN' ? 'draft' : status.toLowerCase() } : {}), ...(i.category ? { category: i.category.name } : {}), labels: got(i.labels).map(l => l.name) },
  }
}
