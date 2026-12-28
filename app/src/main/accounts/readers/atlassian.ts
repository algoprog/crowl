import { type Work, plain, reader, time } from '../service'
import { SignedOut, type Web } from '../web'
import { type Attached, DAY, type Draft, HOUR, WEEK, attach, day, hand, only, serverOf, some, unique } from './some'

type By = { displayName?: string } | null | undefined
interface Issue {
  id: string; key: string; renderedFields?: Record<string, unknown> & { description?: string | null; comment?: { comments: { id: string; body: string }[] } }
  fields: Record<string, unknown> & {
    summary: string; created: string; updated: string; duedate?: string | null; labels?: string[]; status?: { name: string }; issuetype?: { name: string }; priority?: { name: string } | null; project: { key: string; name: string }; parent?: { key: string; fields?: { summary?: string } }
    assignee?: By; reporter?: By; comment?: { comments: Said[]; total?: number }; attachment?: File[]
  }
}
interface Said { id: string; author?: By; created: string; renderedBody?: string }
interface File { id: string; filename: string; size: number; created: string; author?: By }
interface Page {
  id: string; type: 'page' | 'blogpost' | 'comment' | 'attachment'; title: string; space?: { key: string; name: string }; container?: { id: string }; body?: { view?: { value: string } }; extensions?: { fileSize?: number }
  history?: { createdBy?: By; createdDate?: string }; version?: { when?: string; by?: By; number: number }; _links: { webui: string }
}

interface Cursor {
  /** The last change seen in Jira, and when Confluence was last read. */
  jira: number
  wiki: number
  whole: number
  /** Jira's own numbers for the sprint and for longer texts that people here added to its forms. */
  sprint: string
  texts: [string, string][]
}
type W = Work<Cursor>

const FIELDS = ['summary', 'description', 'comment', 'status', 'issuetype', 'priority', 'labels', 'assignee', 'reporter', 'project', 'created', 'updated', 'duedate', 'attachment', 'parent']
const API = 'https://api.atlassian.com/ex'

const signIn = (web: Web, server: string, address: string, key: string) => {
  const headers = { authorization: `Basic ${Buffer.from(`${address}:${key}`).toString('base64')}` }
  web.sign(only(server), headers)
  web.sign(/^api\.atlassian\.com$/, headers)
}

export const atlassian = reader<Cursor>({
  id: 'atlassian', name: 'Jira and Confluence', about: 'Issues with comments, pages, blog posts, pictures and documents', home: 'https://www.atlassian.com', colour: '#1868db', version: 1, pause: 400,
  key: {
    steps: ['Open the page below and sign in with the mail address you use for Jira or Confluence.', 'Press “Create API token”, name it Crowler, choose how long it should work (a year at most), and press “Create”.', 'Copy the key and paste it here, with your mail address and the address of your site, as it stands in the browser when you use Jira.'],
    link: 'https://id.atlassian.com/manage-profile/security/api-tokens', label: 'API token', server: 'yours.atlassian.net', address: 'ann@example.org',
  },
  async who(web, key, { server, address }) {
    signIn(web, server, address, key)
    const ask = async (url: string) => {
      try { const a = await web.json<{ accountId?: string; displayName?: string } | null>(url, { allow: [400, 403, 404] }); return a?.accountId ? a : null } catch (e) { if (e instanceof SignedOut) return null; throw e }
    }
    const both = async (jira: string, wiki: string) => {
      const a = await ask(`${jira}/rest/api/3/myself`), b = await ask(`${wiki}/wiki/rest/api/user/current`), me = a ?? b
      return me && { name: `${me.displayName} on ${new URL(server).host}`, me: me.accountId!, with: { jira: a ? jira : '', wiki: b ? wiki : '' } }
    }
    const own = await both(server, server)
    if (own) return own
    // a key that was given only some rights works at another address, which has the site's number in it
    const { cloudId } = await web.json<{ cloudId?: string }>(`${server}/_edge/tenant_info`, { allow: [403, 404] }) ?? {}
    return cloudId ? both(`${API}/jira/${cloudId}`, `${API}/confluence/${cloudId}`) : null
  },

  async read(w) {
    signIn(w.web, serverOf(w), String(w.account.with.address), w.key)
    const now = Date.now(), c: Cursor = w.cursor ?? { jira: 0, wiki: 0, whole: 0, sprint: '', texts: [] }, whole = now - c.whole > WEEK
    if (w.account.with.jira) await issues(w, String(w.account.with.jira), c, whole)
    if (w.account.with.wiki && !w.stopped) await pages(w, String(w.account.with.wiki), c, whole)
    if (w.stopped) return 'part'
    await w.keep({ ...c, wiki: now, whole: whole ? now : c.whole })
    return whole ? 'whole' : 'part'
  },
})

/** A day in a search. The service takes it in the user's own time zone, so it is a day earlier. */
const since = (t: number) => (t > DAY ? new Date(t - DAY).toISOString().slice(0, 10) : '2001-01-01')

// ---- Jira

async function* search(w: W, at: string, jql: string, fields: string[], maxResults: number): AsyncGenerator<Issue[]> {
  for (let nextPageToken: string | undefined; ;) {
    const a: { issues: Issue[]; nextPageToken?: string } = await w.web.json(`${at}/rest/api/3/search/jql`, { body: { jql, fields, maxResults, ...(fields.length > 5 ? { expand: 'renderedFields' } : {}), ...(nextPageToken ? { nextPageToken } : {}) } })
    yield a.issues
    nextPageToken = a.nextPageToken
    if (!nextPageToken || w.stopped) return
  }
}

async function issues(w: W, at: string, c: Cursor, whole: boolean): Promise<void> {
  if (whole) {
    const all = await w.web.json<{ id: string; name: string; schema?: { custom?: string } }[]>(`${at}/rest/api/3/field`), of = (end: string) => all.filter(f => f.schema?.custom?.endsWith(end))
    c.sprint = of(':gh-sprint')[0]?.id ?? ''
    c.texts = of(':textarea').slice(0, 20).map(f => [f.id, f.name])
  }
  const wanted = (i: Issue) => w.wanted(i.fields.project.key, i.fields.project.name)
  // the oldest change first, so that a stop loses nothing; "so many minutes ago" is the same in every time zone
  const from = c.jira ? `-${Math.ceil((Date.now() - c.jira) / 60_000) + 5}m` : `"${since(w.since)}"`
  let done = 0
  for await (const all of search(w, at, `updated >= ${from} order by updated asc`, [...FIELDS, ...(c.sprint ? [c.sprint] : []), ...c.texts.map(t => t[0])], 50)) {
    const had = await w.known(all.map(nameOf))
    for (const i of all) {
      if (wanted(i) && had.get(nameOf(i)) !== i.fields.updated) await hand(w, ...issue(w, at, c, i, await comments(w, at, i)))
      c.jira = Math.max(c.jira, time(i.fields.updated) ?? 0)
    }
    w.progress(done += all.length, done + 1)
    await w.keep(c)
  }
  // which there are still
  if (whole) for await (const all of search(w, at, `updated >= "${since(w.since)}"`, ['project', 'attachment'], 1000)) await w.same(...all.filter(wanted).flatMap(i => [nameOf(i), ...(i.fields.attachment ?? []).map(f => `file:${f.id}`)]))
}

/** A search gives the last twenty comments of an issue at most. */
async function comments(w: W, at: string, i: Issue): Promise<Said[]> {
  const said = i.fields.comment?.comments ?? [], text = new Map((i.renderedFields?.comment?.comments ?? []).map(s => [s.id, s.body]))
  if (said.length < 20 && said.length >= (i.fields.comment?.total ?? 0)) return said.map(s => ({ ...s, renderedBody: text.get(s.id) ?? '' }))
  const all: Said[] = []
  for (;;) {
    const a = await w.web.json<{ comments: Said[]; total: number }>(`${at}/rest/api/3/issue/${i.id}/comment?expand=renderedBody&orderBy=created&maxResults=100&startAt=${all.length}`)
    all.push(...a.comments)
    if (!a.comments.length || all.length >= Math.min(a.total, 1000)) return all
  }
}

const nameOf = (i: Issue) => `issue:${i.id}`
const who = (b: By) => b?.displayName ?? ''
function issue(w: W, at: string, c: Cursor, i: Issue, said: Said[]): Draft[] {
  const f = i.fields, text = (id: string) => plain(String(i.renderedFields?.[id] ?? '')), sprints = (c.sprint ? f[c.sprint] : null) as { name: string }[] | null
  const more = c.texts.flatMap(([id, name]) => (text(id) ? [{ text: `${name}: ${text(id)}` }] : []))
  return attach({
    id: nameOf(i), kind: 'task', title: `${f.summary} (${i.key})`, url: `${serverOf(w)}/browse/${i.key}`, place: f.project.name, author: who(f.reporter), people: unique([who(f.reporter), who(f.assignee), ...said.map(s => who(s.author))]), created: time(f.created), modified: time(f.updated), version: f.updated,
    parts: [{ text: text('description') || f.summary }, ...more, ...said.map(s => ({ text: `${who(s.author) || 'Someone'}: ${plain(s.renderedBody ?? '')}`, place: day(s.created) }))],
    extra: {
      what: f.issuetype?.name ?? 'issue', status: f.status?.name, labels: f.labels ?? [], ...(f.assignee ? { assignee: who(f.assignee) } : {}), ...(f.priority ? { priority: f.priority.name } : {}), ...(f.duedate ? { due: f.duedate } : {}),
      ...(sprints?.length ? { sprint: sprints.at(-1)!.name } : {}), ...(f.parent ? { parent: f.parent.fields?.summary ?? f.parent.key } : {}),
    },
  }, (f.attachment ?? []).map(a => ({ id: a.id, name: a.filename, url: `${at}/rest/api/3/attachment/content/${a.id}`, by: who(a.author), made: time(a.created), size: a.size })))
}

// ---- Confluence

async function* find(w: W, at: string, cql: string, expand: string, limit = 50): AsyncGenerator<Page[]> {
  for (let next: string | undefined = `/rest/api/content/search?${new URLSearchParams({ cql, expand, limit: String(limit) })}`; next && !w.stopped;) {
    const a: { results: Page[]; _links: { next?: string } } = await w.web.json(`${at}/wiki${next}`)
    yield a.results
    next = a._links.next
  }
}
const MADE = 'history,version', BODY = `body.view,space,${MADE}`

async function pages(w: W, at: string, c: Cursor, whole: boolean): Promise<void> {
  const from = whole ? w.since : c.wiki - HOUR, late = (p: Page) => whole || time(p.version?.when)! >= from, wanted = (p: Page) => w.wanted(p.space?.key ?? '', p.space?.name ?? '')
  const put = async (all: Page[]) => {
    for (const part of some(all.filter(wanted), 25)) {
      const around: Page[] = []
      for await (const x of find(w, at, `type in (comment, attachment) and (${part.map(p => `container=${p.id}`).join(' or ')}) order by created asc`, `container,body.view,${MADE}`)) around.push(...x)
      if (w.stopped) return
      await hand(w, ...part.flatMap(p => page(w, at, p, around.filter(x => x.container?.id === p.id))))
    }
    await w.keep(c)
  }
  const seen = new Set<string>()
  for await (const all of find(w, at, `type in (page, blogpost) and lastmodified >= "${since(from)}" order by lastmodified asc`, BODY)) {
    const fresh = all.filter(late)
    for (const p of fresh) seen.add(p.id)
    await put(fresh)
  }
  if (whole) return
  // a new comment or file does not count as a change of its page
  const touched = new Set<string>()
  for await (const all of find(w, at, `type in (comment, attachment) and lastmodified >= "${since(from)}"`, 'container,version')) for (const x of all) if (x.container && late(x) && !seen.has(x.container.id)) touched.add(x.container.id)
  for (const ids of some([...touched], 25)) for await (const all of find(w, at, `type in (page, blogpost) and (${ids.map(id => `id=${id}`).join(' or ')})`, BODY)) await put(all)
}

function page(w: W, at: string, p: Page, around: Page[]): Draft[] {
  const said = around.filter(x => x.type === 'comment'), text = (x: Page) => plain(x.body?.view?.value ?? '')
  return attach({
    id: `page:${p.id}`, kind: 'document', title: p.title, url: `${serverOf(w)}/wiki${p._links.webui}`, place: p.space?.name ?? 'Confluence', author: who(p.history?.createdBy), people: unique([who(p.history?.createdBy), who(p.version?.by), ...said.map(s => who(s.history?.createdBy))]),
    created: time(p.history?.createdDate), modified: time(p.version?.when),
    parts: [{ text: text(p) || p.title }, ...said.filter(text).map(s => ({ text: `${who(s.history?.createdBy) || 'Someone'}: ${text(s)}`, place: day(s.history?.createdDate) }))], extra: { what: p.type === 'page' ? 'page' : 'blog post' },
  }, around.filter(x => x.type === 'attachment').map((x): Attached => ({
    // a new version of a file is a new file
    id: `${x.id}-${x.version?.number ?? 1}`, name: x.title, url: `${at}/wiki/rest/api/content/${p.id}/child/attachment/${x.id}/download`, open: `${serverOf(w)}/wiki${x._links.webui}`, by: who(x.history?.createdBy), made: time(x.history?.createdDate), size: x.extensions?.fileSize,
  })))
}
