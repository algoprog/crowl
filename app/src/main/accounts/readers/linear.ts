import { type Work, reader, time } from '../service'
import { Later, SignedOut, type Web } from '../web'
import { type Attached, type Draft, HOUR, WEEK, attach, day, hand, links, unique } from './some'

interface List<T> { nodes: T[]; pageInfo?: { hasNextPage: boolean; endCursor: string | null } }
type By = { name: string | null } | null
interface Said { body: string; createdAt: string; user?: By; botActor?: By; externalUser?: By }
interface Thing { id: string; url: string; createdAt: string; updatedAt: string; trashed: boolean | null; creator: By }
interface Issue extends Thing {
  identifier: string; title: string; description: string | null; dueDate: string | null; priorityLabel: string; state: { name: string }; team: { name: string; key: string }; project: { name: string } | null; assignee: By
  labels: List<{ name: string }>; comments: List<Said>; attachments: List<{ title: string; subtitle: string | null; url: string }>
}
interface Project extends Thing { name: string; description: string | null; content: string | null; targetDate: string | null; lead?: By; owner?: By; status: { name: string } | string; teams?: List<{ name: string }>; updates: List<Said> }
interface Document extends Thing { title: string; content: string | null; project: { name: string } | null; initiative: { name: string } | null; team: { name: string } | null; issue: { identifier: string } | null; comments: List<Said> }

/** When everything that was new was read last, and when all was last gone through. */
interface Cursor { at: number; whole: number }

const THING = 'id url createdAt updatedAt trashed creator { name }'
const BY = 'body createdAt user { name }'
const SAID = `${BY} botActor { name } externalUser { name }`
const list = (of: string, type: string, first: number, fields: string) => `query($filter: ${type}, $after: String) { list: ${of}(filter: $filter, after: $after, first: ${first}, orderBy: updatedAt, includeArchived: true) { pageInfo { hasNextPage endCursor } nodes { ${THING} ${fields} } } }`
/** Linear counts points: each question may cost 10 000, and an hour 3 000 000. A page of issues costs about 6000. */
export const QUERIES = {
  who: '{ viewer { id } organization { name } }',
  issues: list('issues', 'IssueFilter', 40, `identifier title description dueDate priorityLabel state { name } team { name key } project { name } assignee { name } labels(first: 10) { nodes { name } } attachments(first: 10) { nodes { title subtitle url } } comments(first: 25) { nodes { ${SAID} } }`),
  projects: list('projects', 'ProjectFilter', 25, `name description content targetDate status { name } lead { name } teams(first: 5) { nodes { name } } updates: projectUpdates(first: 20) { nodes { ${BY} } }`),
  initiatives: list('initiatives', 'InitiativeFilter', 25, `name description content targetDate status owner { name } updates: initiativeUpdates(first: 20) { nodes { ${BY} } }`),
  documents: list('documents', 'DocumentFilter', 25, `title content project { name } initiative { name } team { name } issue { identifier } comments(first: 25) { nodes { ${SAID} } }`),
}

async function ask<T>(web: Web, query: string, variables: object = {}): Promise<T> {
  const a = await web.ask('https://api.linear.app/graphql', { body: { query, variables }, allow: [400] })
  const { data, errors } = await a.json() as { data?: T | null; errors?: { extensions?: { code?: string } }[] }, codes = (errors ?? []).map(e => e.extensions?.code)
  if (codes.includes('AUTHENTICATION_ERROR')) throw new SignedOut()
  if (codes.includes('RATELIMITED')) throw new Later('Linear asks for a longer pause. Crowler goes on later.')
  if (!data) throw new Error('Linear did not understand Crowler’s question. A newer version of Crowler may help.')
  return data
}
/** A personal key goes as it is, without "Bearer". Files lie at a host of Linear's own that asks for it too. */
const signIn = (web: Web, key: string) => web.sign(/^(api|uploads)\.linear\.app$/, { authorization: key })

export const linear = reader<Cursor>({
  // 2500 questions an hour
  id: 'linear', name: 'Linear', about: 'Issues with comments, projects, documents and initiatives', home: 'https://linear.app', colour: '#5e6ad2', version: 1, pause: 1500,
  key: {
    steps: ['Open the page below and sign in: it is “Security & access” in the settings of your account.', 'Under “Personal API keys”, make a new key named Crowler. Give it only the permission “Read”.', 'Copy the key, which starts with lin_api_, and paste it here. If you cannot make one, an admin of your workspace has to allow it.'],
    link: 'https://linear.app/settings/account/security',
  },
  async who(web, key) {
    signIn(web, key)
    const { viewer, organization } = await ask<{ viewer: { id: string }; organization: { name: string } }>(web, QUERIES.who)
    return { name: `${organization.name} on Linear`, me: viewer.id }
  },

  async read(w) {
    signIn(w.web, w.key)
    const now = Date.now(), c: Cursor = w.cursor ?? { at: 0, whole: 0 }, whole = now - c.whole > WEEK
    const from = whole ? w.since : c.at - HOUR, since = { updatedAt: { gte: new Date(from).toISOString() } }, some = { some: since }

    // the newest change comes first; a comment does not count as a change of its issue
    await each<Issue>(w, QUERIES.issues, { or: [since, { comments: some }] }, i => (w.wanted(i.team.name, i.team.key, i.project?.name ?? '') ? issue(i) : []))
    await each<Project>(w, QUERIES.projects, { or: [since, { projectUpdates: some }] }, p => (w.wanted(p.name, ...(p.teams?.nodes ?? []).map(t => t.name)) ? project('project', p, p.teams?.nodes[0]?.name ?? 'Projects') : []))
    await each<Project>(w, QUERIES.initiatives, { or: [since, { initiativeUpdates: some }] }, i => (w.wanted(i.name) ? project('initiative', i, 'Initiatives') : []))
    await each<Document>(w, QUERIES.documents, since, d => (w.wanted(d.project?.name ?? '', d.initiative?.name ?? '', d.team?.name ?? '') ? document(d) : []))
    if (w.stopped) return 'part'
    await w.keep({ at: now, whole: whole ? now : c.whole })
    return whole ? 'whole' : 'part'
  },
})

async function each<T extends Thing>(w: Work<Cursor>, query: string, filter: object, make: (t: T) => Draft[]): Promise<void> {
  for (let after: string | null = null, done = 0; ;) {
    const { list: l }: { list: List<T> } = await ask(w.web, query, { filter, after })
    await w.gone(...l.nodes.filter(t => t.trashed).map(t => t.id))
    await hand(w, ...l.nodes.filter(t => !t.trashed).flatMap(make))
    done += l.nodes.length
    if (!l.pageInfo?.hasNextPage || w.stopped) return
    after = l.pageInfo.endCursor
    // what was handed in is safe, and the next reading passes over it
    w.progress(done, done + 1)
    await w.keep(w.cursor ?? { at: 0, whole: 0 })
  }
}

const who = (s: Said) => s.user?.name ?? s.externalUser?.name ?? s.botActor?.name ?? ''
const talk = (all: Said[]) => [...all].filter(s => s.body.trim()).sort((a, b) => a.createdAt.localeCompare(b.createdAt)).map(s => ({ text: `${who(s) || 'Someone'}: ${s.body.trim()}`, place: day(s.createdAt) }))
/** Files put into a text lie at a host of Linear's, where the address ends without the name: that is in the words of the link. */
const uploads = (...texts: (string | null)[]) => links(texts.join('\n')).flatMap((l): Attached[] => {
  const id = /^https:\/\/uploads\.linear\.app\/(?:[\w-]+\/)*([\w-]+)$/.exec(l.url)?.[1]
  return id ? [{ id, name: l.picture ? `${id}.png` : l.words, url: l.url, words: l.words }] : []
})

function issue(i: Issue): Draft[] {
  const more = i.attachments.nodes.map(a => [a.title, a.subtitle, a.url].filter(Boolean).join(' · '))
  return attach({
    id: i.id, kind: 'task', title: `${i.title} (${i.identifier})`, url: i.url, place: [i.team.name, i.project?.name].filter(Boolean).join(' / '), author: i.creator?.name ?? '', people: unique([i.creator?.name, i.assignee?.name, ...i.comments.nodes.map(who)]), created: time(i.createdAt), modified: time(i.updatedAt),
    parts: [{ text: i.description?.trim() || i.title }, ...talk(i.comments.nodes), ...(more.length ? [{ text: more.join('\n'), place: 'Links' }] : [])],
    extra: { what: 'issue', status: i.state.name, labels: i.labels.nodes.map(l => l.name), ...(i.assignee ? { assignee: i.assignee.name } : {}), ...(i.priorityLabel === 'No priority' ? {} : { priority: i.priorityLabel }), ...(i.dueDate ? { due: i.dueDate } : {}) },
  }, uploads(i.description, ...i.comments.nodes.map(s => s.body)))
}
function project(what: string, p: Project, place: string): Draft[] {
  const lead = (p.lead ?? p.owner)?.name
  return attach({
    id: p.id, kind: 'document', title: p.name, url: p.url, place, author: p.creator?.name ?? '', people: unique([p.creator?.name, lead, ...p.updates.nodes.map(who)]), created: time(p.createdAt), modified: time(p.updatedAt),
    parts: [{ text: [p.description, p.content].filter(Boolean).join('\n\n') || p.name }, ...talk(p.updates.nodes)],
    extra: { what, status: typeof p.status === 'string' ? p.status : p.status.name, ...(lead ? { lead } : {}), ...(p.targetDate ? { due: p.targetDate } : {}) },
  }, uploads(p.content, ...p.updates.nodes.map(s => s.body)))
}
const document = (d: Document) => attach({
  id: d.id, kind: 'document', title: d.title, url: d.url, place: d.project?.name ?? d.initiative?.name ?? d.issue?.identifier ?? d.team?.name ?? 'Documents', author: d.creator?.name ?? '', people: unique([d.creator?.name, ...d.comments.nodes.map(who)]), created: time(d.createdAt), modified: time(d.updatedAt),
  parts: [{ text: d.content?.trim() || d.title }, ...talk(d.comments.nodes)], extra: { what: 'document' },
}, uploads(d.content, ...d.comments.nodes.map(s => s.body)))
