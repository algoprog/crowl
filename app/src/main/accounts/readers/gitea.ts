import { type Work, reader, time } from '../service'
import type { Web } from '../web'
import { type Attached, DAY, type Draft, type Files, HOUR, WEEK, attach, day, hand, handWith, links, names, only, part, serverOf, still, unique } from './some'

interface User { id: number; login: string; full_name?: string }
interface Repo { id: number; full_name: string; description: string; html_url: string; private: boolean; archived: boolean; empty: boolean; has_wiki: boolean; has_issues: boolean; has_pull_requests: boolean; language: string; topics?: string[] | null; created_at: string; updated_at: string }
interface Asset { id: number; uuid: string; name: string; size: number; browser_download_url: string; created_at: string }
interface Issue {
  id: number; number: number; title: string; body: string; html_url: string; state: string; user: User | null; assignees: User[] | null; labels: { name: string }[] | null; comments: number; created_at: string; updated_at: string; due_date: string | null; assets?: Asset[] | null
  pull_request: { merged: boolean; draft?: boolean } | null; repository?: { full_name: string } | null; original_author?: string
}
interface Said { body: string; user: User | null; original_author?: string; created_at: string; html_url: string; assets?: Asset[] | null }
interface Wiki { title: string; sub_url: string; html_url: string; last_commit?: { sha: string; author?: { name: string; date: string } } | null }

/** When each repository was last read (and what the user wrote or was given elsewhere: "mine"), when wikis were last looked at, and when all was last gone through. */
interface Cursor { at: Record<string, number>; daily: number; whole: number; files: Files }
type W = Work<Cursor>

const signIn = (web: Web, server: string, key: string) => web.sign(only(server), { authorization: `token ${key}` })
const nameOf = (u: User | null | undefined) => u?.full_name || u?.login || ''

async function* list<T>(w: W, url: string): AsyncGenerator<T[]> {
  for (let page = 1, done = 0; ; page++) {
    const a = await w.web.ask(`${url}${url.includes('?') ? '&' : '?'}limit=50&page=${page}`, { allow: [404] })
    if (!a.ok) return
    const l = await a.json() as T[] | null, all = Number(a.headers.get('x-total-count'))
    if (l?.length) yield l
    done += l?.length ?? 0
    // a server may give fewer at a time than it was asked for
    if (!l?.length || w.stopped || (all ? done >= all : l.length < 50)) return
  }
}

export const gitea = reader<Cursor>({
  id: 'gitea', name: 'Gitea and Forgejo', about: 'Issues, pull requests, wikis, your repositories and stars, also on Codeberg', home: 'https://codeberg.org', colour: '#609926', version: 1, pause: 300,
  key: {
    steps: ['On your server, open “Settings” and there “Applications”.', 'Under “Generate new token” name it Crowler and choose “All” repositories. Then open “Select permissions”, set “issue”, “repository” and “user” to “Read”, and press “Generate token”.', 'Copy the token, which is shown only once, and paste it here.'],
    label: 'Access token', server: 'https://codeberg.org',
  },
  async who(web, key, { server }) {
    signIn(web, server, key)
    const me = await web.json<User>(`${server}/api/v1/user`)
    return { name: `${me.login} on ${new URL(server).host}`, me: `${me.id}` }
  },

  async read(w) {
    const server = serverOf(w), api = `${server}/api/v1`, now = Date.now(), c: Cursor = w.cursor ?? { at: {}, daily: 0, whole: 0, files: {} }, whole = now - c.whole > WEEK, daily = whole || now - c.daily > DAY
    signIn(w.web, server, w.key)
    const wanted = (name: string) => w.wanted(...names(name)), repos: Repo[] = [], seen = new Set<number>()
    for await (const l of list<Repo>(w, `${api}/user/repos`)) repos.push(...l.filter(r => wanted(r.full_name)))
    const from = (name: string) => { const at = whole ? w.since : Math.max(w.since, (c.at[name] ?? HOUR) - HOUR); return at ? `&since=${encodeURIComponent(new Date(at).toISOString())}` : '' }
    const issues = async (url: string, repo = '') => {
      for await (const l of list<Issue>(w, url)) for (const i of l) {
        const of = repo || i.repository?.full_name || ''
        if (seen.has(i.id) || !wanted(of)) continue
        if (w.stopped) return
        seen.add(i.id)
        const id = `issue:${i.id}`
        if ((await w.known([id])).get(id) === i.updated_at) { await still(w, c.files, id); continue }
        const said = i.comments ? await w.web.json<Said[] | null>(`${api}/repos/${of}/issues/${i.number}/comments`, { allow: [404] }) : []
        await handWith(w, c.files, issue(server, of, i, said ?? []))
      }
    }

    let complete = true
    for (const [n, r] of repos.entries()) {
      if (w.stopped) return 'part'
      w.progress(n, repos.length + 1)
      const ok = await part(w, r.full_name, async () => {
        await front(w, api, `repo:${r.id}`, r)
        if (r.has_issues || r.has_pull_requests) await issues(`${api}/repos/${r.full_name}/issues?state=all${from(r.full_name)}`, r.full_name)
        if (r.has_wiki && daily) await wiki(w, api, r)
      })
      if (w.stopped) return 'part'
      if (ok) c.at[r.full_name] = now
      complete &&= ok
      await w.keep(c)
    }
    // what the user wrote or was given in other people's repositories
    complete = await part(w, 'What you wrote elsewhere', async () => { for (const what of ['created', 'assigned', 'mentioned', 'review_requested']) await issues(`${api}/repos/issues/search?state=all&${what}=true${from('mine')}`) }) && complete
    if (w.stopped) return 'part'
    if (whole) complete = await part(w, 'Your stars', async () => { for await (const l of list<Repo>(w, `${api}/user/starred`)) for (const r of l) if (wanted(r.full_name) && !w.stopped) await front(w, api, `star:${r.id}`, r, true) }) && complete
    if (w.stopped) return 'part'
    if (complete) await w.keep({ ...c, at: { ...c.at, mine: now }, ...(daily ? { daily: now } : {}), ...(whole ? { whole: now } : {}) })
    return whole && complete ? 'whole' : 'part'
  },
})

/** A repository with the page that tells about it. */
async function front(w: W, api: string, id: string, r: Repo, star = false): Promise<void> {
  const version = `${r.updated_at} ${r.description}`
  if ((await w.known([id])).get(id) === version) { await w.same(id); return }
  let text = ''
  for (const name of r.empty ? [] : ['README.md', 'readme.md', 'README']) {
    const a = await w.web.ask(`${api}/repos/${r.full_name}/raw/${name}`, { allow: [404], headers: { accept: '*/*' } })
    if (a.ok) { text = (await a.text()).slice(0, 200_000); break }
  }
  await hand(w, {
    id, kind: star ? 'bookmark' : 'page', title: r.full_name, url: r.html_url, place: star ? 'Stars' : 'Repositories', author: r.full_name.split('/')[0]!, created: time(r.created_at), modified: time(r.updated_at), starred: star, version,
    parts: [{ text: [r.description, r.topics?.length ? `Topics: ${r.topics.join(', ')}` : ''].filter(Boolean).join('\n') || r.full_name }, ...(text.trim() ? [{ text, place: 'README' }] : [])],
    extra: { what: 'repository', ...(r.language ? { language: r.language } : {}), ...(r.private ? { private: true } : {}), ...(r.archived ? { status: 'archived' } : {}) },
  })
}

async function wiki(w: W, api: string, r: Repo): Promise<void> {
  for await (const l of list<Wiki>(w, `${api}/repos/${r.full_name}/wiki/pages`)) {
    const had = await w.known(l.map(p => `wiki:${r.id}/${p.sub_url}`))
    for (const p of l) {
      const id = `wiki:${r.id}/${p.sub_url}`, version = p.last_commit?.sha ?? p.title
      if (had.get(id) === version) { await w.same(id); continue }
      if (w.stopped) return
      const { content_base64: text = '' } = await w.web.json<{ content_base64?: string } | null>(`${api}/repos/${r.full_name}/wiki/page/${encodeURIComponent(decode(p.sub_url))}`, { allow: [404] }) ?? {}
      await hand(w, { id, kind: 'document', title: p.title, url: p.html_url, place: `${r.full_name} / Wiki`, author: p.last_commit?.author?.name ?? '', modified: time(p.last_commit?.author?.date), version, parts: [{ text: Buffer.from(text, 'base64').toString('utf8').trim() || p.title }], extra: { what: 'wiki page' } })
    }
  }
}
const decode = (s: string) => { try { return decodeURIComponent(s) } catch { return s } }

function issue(server: string, of: string, i: Issue, said: Said[]): Draft[] {
  const by = i.original_author || nameOf(i.user), pull = i.pull_request, texts = [i.body, ...said.map(s => s.body)].join('\n')
  // a picture in a text names the file only by its number: the words are beside it
  const shown = new Map(links(texts).flatMap(l => { const uuid = /\/attachments\/([\w-]+)/.exec(l.url)?.[1]; return uuid ? [[uuid, l.words] as const] : [] }))
  const files = [...i.assets ?? [], ...said.flatMap(s => s.assets ?? [])].filter(a => /^[\w-]+$/.test(a.uuid)).map((a): Attached => ({ id: a.uuid, name: a.name, url: `${server}/attachments/${a.uuid}`, words: shown.get(a.uuid) || a.name, open: i.html_url, made: time(a.created_at), size: a.size }))
  return attach({
    id: `issue:${i.id}`, kind: 'task', title: `${i.title} (#${i.number})`, url: i.html_url, place: of, author: by, people: unique([by, ...(i.assignees ?? []).map(nameOf), ...said.map(s => s.original_author || nameOf(s.user))]), created: time(i.created_at), modified: time(i.updated_at), version: i.updated_at,
    parts: [{ text: i.body?.trim() || i.title }, ...said.filter(s => s.body.trim()).map(s => ({ text: `${s.original_author || nameOf(s.user) || 'Someone'}: ${s.body.trim()}`, place: day(s.created_at) }))],
    extra: { what: pull ? 'pull request' : 'issue', status: pull?.merged ? 'merged' : pull?.draft ? 'draft' : i.state, ...(i.labels?.length ? { labels: i.labels.map(l => l.name) } : {}), ...(i.assignees?.length ? { assignee: i.assignees.map(nameOf).join(', ') } : {}), ...(i.due_date ? { due: day(i.due_date) } : {}) },
  }, files)
}
