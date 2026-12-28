import { type Item, type Work, reader, time } from '../service'
import { Later, type Web } from '../web'
import { type Attached, DAY, type Draft, HOUR, WEEK, attach, day, hand, links, names, only, part, serverOf, unique } from './some'

interface Page { hasNextPage: boolean; endCursor: string | null }
interface List<T> { nodes: (T | null)[]; pageInfo?: Page }
type By = { username: string } | null
interface Project { id: string; fullPath: string; webUrl: string; description: string | null; starCount: number; createdAt: string; lastActivityAt: string; topics: string[] | null; wikiEnabled: boolean | null }
interface Front { id: string; repository: { blobs: List<{ rawTextBlob: string | null }> | null } | null; snippets: List<Snippet> | null }
interface Snippet { id: string; title: string; description: string | null; webUrl: string; createdAt: string; updatedAt: string; author: By; blobs: List<{ name: string | null; rawPlainData: string | null }> | null }
interface Issue {
  iid: string; projectId: number; title: string; description: string | null; webUrl: string; reference: string; createdAt: string; updatedAt: string; author: By; assignees: List<{ username: string }> | null; labels: List<{ title: string }> | null; milestone: { title: string } | null
  notes: List<{ author: By; body: string; createdAt: string; position: { filePath: string } | null }>; issue?: string; merge?: string; type?: string; dueDate?: string | null; draft?: boolean; reviewers?: List<{ username: string }> | null
}

interface Cursor {
  /** When each project was last looked at, and what is the user's own elsewhere. */
  at: Record<string, number>
  daily: number
  whole: number
}
type W = Work<Cursor>

const PROJECT = 'id fullPath webUrl description starCount createdAt lastActivityAt topics wikiEnabled'
const PAGE = 'pageInfo { hasNextPage endCursor }'
const SHARED = 'iid projectId title description webUrl reference(full: true) createdAt updatedAt author { username } assignees { nodes { username } } labels { nodes { title } } milestone { title } notes(filter: ONLY_COMMENTS, first: 100) { nodes { author { username } body createdAt position { filePath } } }'
const ISSUES = `${PAGE} nodes { ${SHARED} issue: state type dueDate }`
const MERGES = `${PAGE} nodes { ${SHARED} merge: state draft reviewers { nodes { username } } }`
const SNIPPETS = `nodes { id title description webUrl createdAt updatedAt author { username } blobs { nodes { name rawPlainData } } }`
const README = 'repository { blobs(paths: ["README.md", "readme.md", "README.rst", "README.adoc", "README"]) { nodes { rawTextBlob } } }'
const mine = (list: string) => `query($from: Time, $after: String) { of: currentUser { list: ${list}(updatedAfter: $from, sort: UPDATED_ASC, first: 25, after: $after) { ${MERGES} } } }`
const issuesOf = (who: string) => `query($me: [String!], $name: String, $from: Time, $after: String) { list: issues(${who}, updatedAfter: $from, sort: UPDATED_ASC, first: 25, after: $after) { ${ISSUES} } }`
/** A question may count for 250 points at most, about one for each field and item. */
export const QUERIES = {
  who: '{ currentUser { id username } }',
  projects: `query($after: String) { list: projects(membership: true, archived: INCLUDE, sort: "latest_activity_desc", first: 100, after: $after) { ${PAGE} nodes { ${PROJECT} } } }`,
  stars: `query($after: String) { of: currentUser { list: starredProjects(first: 100, after: $after) { ${PAGE} nodes { ${PROJECT} } } } }`,
  readme: `query($path: ID!) { project(fullPath: $path) { id ${README} } }`,
  front: `query($path: ID!) { project(fullPath: $path) { id ${README} snippets(first: 20) { ${SNIPPETS} } } }`,
  snippets: `query($after: String) { of: currentUser { list: snippets(first: 20, after: $after) { ${PAGE} ${SNIPPETS} } } }`,
  issues: `query($path: ID!, $from: Time, $after: String) { of: project(fullPath: $path) { list: issues(updatedAfter: $from, sort: UPDATED_ASC, first: 25, after: $after) { ${ISSUES} } } }`,
  merges: `query($path: ID!, $from: Time, $after: String) { of: project(fullPath: $path) { list: mergeRequests(updatedAfter: $from, sort: UPDATED_ASC, first: 25, after: $after) { ${MERGES} } } }`,
  authored: mine('authoredMergeRequests'), assigned: mine('assignedMergeRequests'), reviews: mine('reviewRequestedMergeRequests'),
  wrote: issuesOf('authorUsername: $name').replace('$me: [String!], ', ''),
  given: issuesOf('assigneeUsernames: $me').replace('$name: String, ', ''),
}

async function ask<T>(web: Web, server: string, query: string, variables: object = {}): Promise<T> {
  const a = await web.json<{ data?: T | null; errors?: { message: string }[] }>(`${server}/api/graphql`, { body: { query, variables } })
  if (!a.data && a.errors?.some(e => /rate limit|too many/i.test(e.message))) throw new Later('GitLab asks for a longer pause. Crowler goes on later.')
  if (!a.data) throw new Error('GitLab did not understand Crowler’s question. A newer version of Crowler may help.')
  return a.data
}

async function* list<T>(w: W, query: string, variables: object = {}): AsyncGenerator<T[]> {
  for (let after: string | null = null; ;) {
    const got: { list?: List<T>; of?: { list: List<T> | null } | null } = await ask(w.web, serverOf(w), query, { ...variables, after }), l = got.list ?? got.of?.list
    yield nodes(l)
    if (!l?.pageInfo?.hasNextPage || w.stopped) return
    after = l.pageInfo.endCursor
  }
}
const nodes = <T>(l: List<T> | null | undefined) => (l?.nodes ?? []).filter((x): x is T => x !== null)

export const gitlab = reader<Cursor>({
  // on gitlab.com a free account may ask 5000 times an hour and 100 times a minute, the user's own programs included
  id: 'gitlab', name: 'GitLab', about: 'Issues, merge requests, projects, wikis, snippets and stars', home: 'https://gitlab.com', colour: '#e24329', version: 1, pause: 1000,
  key: {
    steps: ['Open the page below and sign in. On a server of your own: your picture, “Edit profile”, “Access”, “Personal access tokens”.', 'Press “Generate token” (choose “Legacy token” if it asks), name it Crowler and tick only “read_api”.', 'Choose how long the key should work, press “Generate token”, copy the key and paste it here.'],
    link: 'https://gitlab.com/-/user_settings/personal_access_tokens?name=Crowler&scopes=read_api', server: 'gitlab.example.org', usual: 'gitlab.com',
  },
  async who(web, key, { server }) {
    web.sign(only(server), { authorization: `Bearer ${key}` })
    const { currentUser: me } = await ask<{ currentUser: By }>(web, server, QUERIES.who), host = new URL(server).host
    return me && { name: `${me.username} on ${host === 'gitlab.com' ? 'GitLab' : host}`, me: `${me.username}@${host}` }
  },

  async read(w) {
    const server = serverOf(w), now = Date.now(), c: Cursor = w.cursor ?? { at: {}, daily: 0, whole: 0 }
    w.web.sign(only(server), { authorization: `Bearer ${w.key}` })
    const whole = now - c.whole > WEEK, daily = whole || now - c.daily > DAY
    // GitLab notes the last activity of a project once an hour, so the hours before the last look are looked at again
    const from = (at: number | undefined) => { const t = whole || !at ? w.since : at - 2 * HOUR; return t ? new Date(t).toISOString() : null }
    const items = async (query: string, variables: object) => { for await (const all of list<Issue>(w, query, variables)) await hand(w, ...all.filter(i => w.wanted(...names(pathOf(i)))).flatMap(i => issue(server, i))) }
    let complete = true

    const active: Project[] = [], seen = new Set<string>()
    for await (const all of list<Project>(w, QUERIES.projects)) {
      const fresh = all.filter(p => whole || time(p.lastActivityAt)! > (c.at[p.id] ?? 0) - 2 * HOUR)
      active.push(...fresh.filter(p => w.wanted(...names(p.fullPath))))
      for (const p of all) seen.add(p.id)
      if (!fresh.length) break
    }
    for (const [n, p] of active.entries()) {
      if (w.stopped) return 'part'
      w.progress(n, active.length)
      const path = p.fullPath, ok = await part(w, path, async () => {
        const { project: f } = await ask<{ project: Front | null }>(w.web, server, QUERIES.front, { path })
        await hand(w, project(p, f), ...nodes(f?.snippets).map(s => snippet(s, path)))
        await items(QUERIES.issues, { path, from: from(c.at[p.id]) })
        await items(QUERIES.merges, { path, from: from(c.at[p.id]) })
        if (daily && p.wikiEnabled) await hand(w, ...await wiki(w, p))
      })
      if (ok) c.at[p.id] = now
      complete &&= ok
      await w.keep(c)
    }

    // what the user wrote or was given in other people's projects
    const { currentUser: me } = await ask<{ currentUser: By }>(w.web, server, QUERIES.who), name = me?.username ?? '', since = from(c.at.mine)
    for (const q of [QUERIES.authored, QUERIES.assigned, QUERIES.reviews]) await items(q, { from: since })
    // servers older than GitLab 15.6 cannot be asked this
    try {
      await items(QUERIES.wrote, { name, from: since })
      await items(QUERIES.given, { me: [name], from: since })
    } catch (e) { if (w.stopped || e instanceof Later) throw e; complete = false }
    c.at.mine = now
    await w.keep(c)

    if (daily) {
      for await (const all of list<Snippet>(w, QUERIES.snippets)) await hand(w, ...all.map(s => snippet(s, 'Snippets')))
      for await (const all of list<Project>(w, QUERIES.stars)) for (const p of all) {
        if (!w.wanted(...names(p.fullPath))) continue
        const id = `star:${p.fullPath}`, version = `${p.description}`
        if ((await w.known([id])).get(id) === version) { await w.same(id); continue }
        const { project: f } = await ask<{ project: Front | null }>(w.web, server, QUERIES.readme, { path: p.fullPath })
        await hand(w, { ...project(p, f), id, version, kind: 'bookmark', starred: true, modified: undefined })
      }
      c.daily = now
    }
    if (w.stopped) return 'part'
    if (whole) { c.whole = now; c.at = Object.fromEntries(Object.entries(c.at).filter(([id]) => id === 'mine' || seen.has(id))) }
    await w.keep(c)
    return whole && complete ? 'whole' : 'part'
  },
})

const pathOf = (i: Issue) => i.reference.replace(/[#!]\d+$/, '')
const about = (p: Project) => [p.description, p.topics?.length ? `Topics: ${p.topics.join(', ')}` : ''].filter(Boolean).join('\n') || p.fullPath
function project(p: Project, f: Front | null): Item {
  const text = nodes(f?.repository?.blobs).find(b => b.rawTextBlob)?.rawTextBlob
  return {
    id: `project:${p.fullPath}`, kind: 'page', title: p.fullPath, url: p.webUrl, place: names(p.fullPath).at(-3) ?? p.fullPath, created: time(p.createdAt), extra: { stars: p.starCount },
    parts: [{ text: about(p) }, ...(text ? [{ text: clean(text).slice(0, 60_000), place: 'README' }] : [])],
  }
}
const snippet = (s: Snippet, place: string): Item => ({
  id: `snippet:${/\d+$/.exec(s.id)?.[0]}`, kind: 'code', title: s.title || nodes(s.blobs)[0]?.name || 'Snippet', url: s.webUrl, place, author: s.author?.username ?? '', created: time(s.createdAt), modified: time(s.updatedAt),
  parts: [{ text: s.description ?? '' }, ...nodes(s.blobs).map(b => ({ text: (b.rawPlainData ?? '').slice(0, 100_000), place: b.name ?? '' }))].filter(p => p.text),
})
async function wiki(w: W, p: Project): Promise<Item[]> {
  const all = await w.web.json<{ slug: string; title: string; content?: string }[] | null>(`${serverOf(w)}/api/v4/projects/${/\d+$/.exec(p.id)?.[0]}/wikis?with_content=1`, { allow: [403, 404] })
  return (all ?? []).map(x => ({ id: `wiki:${p.fullPath}/${x.slug}`, kind: 'document', title: x.title, url: `${p.webUrl}/-/wikis/${x.slug.split('/').map(encodeURIComponent).join('/')}`, place: `${p.fullPath} / Wiki`, text: clean(x.content ?? '') || x.title }))
}
const clean = (s: string) => s.replace(/<!--[\s\S]*?-->/g, '').trim()

/** An issue or a merge request, and each document that is attached to it. */
function issue(server: string, i: Issue): Draft[] {
  const said = nodes(i.notes).filter(n => clean(n.body)), who = (b: By) => b?.username ?? 'ghost'
  const uploads = links([i.description, ...said.map(n => n.body)].join('\n')).flatMap((l): Attached[] => {
    const m = /^(?:https?:\/\/[^/]+)?(?:\/-\/project\/\d+|\/[\w./-]+?)?\/uploads\/([0-9a-f]{32})\/([^/?#]+)/.exec(l.url)
    if (!m || (/^http/.test(l.url) && !l.url.startsWith(`${server}/`))) return []
    const at = `${i.projectId}/uploads/${m[1]}/${m[2]}`
    return [{ id: m[1]!, name: m[2]!, words: l.words, url: `${server}/api/v4/projects/${at}`, open: `${server}/-/project/${at}` }]
  })
  return attach({
    id: `${i.merge ? 'merge' : 'issue'}:${i.reference}`, kind: 'task', title: `${i.title} (${i.merge ? '!' : '#'}${i.iid})`, url: i.webUrl, place: pathOf(i), author: who(i.author), created: time(i.createdAt), modified: time(i.updatedAt),
    people: unique([who(i.author), ...nodes(i.assignees).map(a => a.username), ...nodes(i.reviewers).map(a => a.username), ...said.map(n => who(n.author))]),
    parts: [{ text: clean(i.description ?? '') || i.title }, ...said.map(n => ({ text: `${who(n.author)}${n.position ? ` on ${n.position.filePath}` : ''}: ${clean(n.body)}`, place: day(n.createdAt) }))],
    extra: { what: i.merge ? 'merge request' : (i.type ?? 'issue').toLowerCase().replaceAll('_', ' '), status: i.draft && i.merge === 'opened' ? 'draft' : i.issue ?? i.merge, labels: nodes(i.labels).map(l => l.title), ...(i.milestone ? { milestone: i.milestone.title } : {}), ...(i.dueDate ? { due: day(i.dueDate) } : {}) },
  }, uploads)
}
