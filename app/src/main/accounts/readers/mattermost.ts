import { type Chat, ME, type Message, type Work, reader, titleOf } from '../service'
import type { Web } from '../web'
import { type Begun, DAY, DOCUMENT, type Draft, HOUR, LATE, converse, hand, only, part, serverOf, settle, some, unique, words } from './some'

interface Person { id: string; username: string; nickname?: string; first_name?: string; last_name?: string }
interface Team { id: string; name: string; display_name: string }
/** O and P are channels, D a chat of two, G one of a few. */
interface Channel { id: string; type: 'O' | 'P' | 'D' | 'G'; team_id: string; name: string; display_name: string; last_post_at: number }
interface File { id: string; name: string; size: number; mime_type: string; has_preview_image?: boolean; create_at: number }
interface Attachment { pretext?: string; author_name?: string; title?: string; text?: string; fallback?: string; fields?: { title?: string; value?: unknown }[] | null }
interface Post { id: string; create_at: number; delete_at: number; user_id: string; root_id: string; message: string; type: string; props?: { override_username?: string; from_webhook?: string; attachments?: Attachment[] }; metadata?: { files?: File[] } }
interface Posts { order: string[]; posts: Record<string, Post> }

/** How far a channel was read: its last message, when changes were last looked for, and the conversations and threads that may still change. */
interface Seen { last: number; looked: number; begun: Begun; threads: Record<string, Begun> }
interface Cursor { chats: Record<string, Seen>; people: Record<string, string>; whole: number }
type W = Work<Cursor>
interface Place { server: string; me: Person; teams: Map<string, Team>; people: Record<string, string> }

const nameOf = (p: Person) => [p.first_name, p.last_name].filter(Boolean).join(' ') || p.nickname || p.username
const signIn = (web: Web, server: string, key: string) => web.sign(only(server), { authorization: `Bearer ${key}` })

export const mattermost = reader<Cursor>({
  id: 'mattermost', name: 'Mattermost', about: 'Channels, threads and direct messages, with files and pictures', home: 'https://mattermost.com', colour: '#1e325c', version: 1, pause: 250,
  key: {
    steps: ['In Mattermost, click your picture and open “Profile”, “Security”, “Personal Access Tokens”.', 'Press “Create Token”, describe it as Crowler, choose when it ends, and press “Save”.', 'Copy the access token (not the token ID) and paste it here. When there are no “Personal Access Tokens”, the people who run your server have to allow them first.'],
    label: 'Access token', server: 'https://chat.example.org',
  },
  async who(web, key, { server }) {
    signIn(web, server, key)
    const me = await web.json<Person>(`${server}/api/v4/users/me`)
    return { name: `${nameOf(me)} on ${new URL(server).host}`, me: me.id }
  },

  async read(w) {
    const server = serverOf(w), now = Date.now(), c: Cursor = w.cursor ?? { chats: {}, people: {}, whole: 0 }, whole = now - c.whole > 30 * DAY
    signIn(w.web, server, w.key)
    const get = <T>(path: string) => w.web.json<T>(`${server}/api/v4${path}`)
    const me = await get<Person>('/users/me'), teams = new Map((await get<Team[]>('/users/me/teams')).map(t => [t.id, t]))
    if (whole) c.people = {}
    const p: Place = { server, me, teams, people: c.people }
    const todo = (await get<Channel[]>('/users/me/channels?include_deleted=true')).map(i => ({ i, seen: c.chats[i.id] })).filter(({ i, seen }) => whole || !seen || i.last_post_at > seen.last || late(i, seen, now))
    // where people talked last comes first
    todo.sort((a, b) => b.i.last_post_at - a.i.last_post_at)
    await meet(w, p, todo.flatMap(({ i }) => (i.type === 'D' ? i.name.split('__') : [])))
    let complete = true
    for (const [n, { i, seen }] of todo.entries()) {
      if (w.stopped) return 'part'
      w.progress(n, todo.length)
      const as = chat(p, i)
      if (!w.wanted(as.name, i.display_name, as.place)) { delete c.chats[i.id]; continue }
      const ok = await part(w, as.name, async () => { c.chats[i.id] = await channel(w, p, i, as, seen, whole) ?? c.chats[i.id]! })
      if (w.stopped) return 'part'
      complete &&= ok
      await w.keep(c)
    }
    if (whole && complete) await w.keep({ ...c, whole: now })
    return whole && complete ? 'whole' : 'part'
  },
})

/** Whether changes in what was said of late are to be looked for again. */
const late = (i: Channel, seen: Seen, now: number) => i.last_post_at > now - LATE && now - seen.looked > 6 * HOUR

async function channel(w: W, p: Place, i: Channel, as: Chat, seen: Seen | undefined, whole: boolean): Promise<Seen | null> {
  const now = Date.now(), again = !seen || late(i, seen, now)
  // a new message may belong to the last conversation, so that one is read again
  const from = whole || !seen ? w.since : Math.max(w.since, (again ? seen.begun[0] : seen.begun.at(-1))?.[1] ?? seen.last + 1)
  const all: Post[] = []
  for (let before = ''; ;) {
    const a = await w.web.json<Posts>(`${p.server}/api/v4/channels/${i.id}/posts?per_page=200&skipFetchThreads=true${before && `&before=${before}`}`)
    const page = a.order.flatMap(id => a.posts[id] ?? [])
    all.push(...page.filter(x => x.create_at >= from && says(x)))
    if (page.length < 200 || page.at(-1)!.create_at < from) break
    // the newest come first: when stopped here the older ones are missing, so nothing is handed in
    if (w.stopped) return null
    before = page.at(-1)!.id
  }

  // a thread is a talk of its own, with the message it began with. When that one is here, all the answers to it are too
  const threads = new Map<string, Post[]>(), here = new Map(all.map(x => [x.id, x]))
  for (const x of all) if (x.root_id) threads.set(x.root_id, [...threads.get(x.root_id) ?? [], x])
  for (const [root, said] of threads) {
    if (here.has(root)) { threads.set(root, [...said, here.get(root)!]); continue }
    const a = await w.web.json<Posts | null>(`${p.server}/api/v4/posts/${root}/thread`, { allow: [404] })
    if (a) threads.set(root, Object.values(a.posts).filter(says))
  }
  await meet(w, p, [...all, ...[...threads.values()].flat()].map(x => x.user_id))
  const kept: Record<string, Begun> = {}
  for (const [root, said] of threads) {
    const found = await settle(w, seen?.threads[root] ?? [], 0, await converse(w, { ...as, id: `${i.id}/${root}`, group: true }, said.map(x => message(p, x))))
    if (found.length) kept[root] = found
  }
  for (const [root, begun] of Object.entries(seen?.threads ?? {})) {
    if (threads.has(root)) continue
    // its first message should have been among these: it was deleted
    if (begun[0]![1] >= from) await w.gone(...begun.map(b => b[0]))
    else if (begun.at(-1)![2] > now - LATE) kept[root] = begun
  }
  const begun = await settle(w, seen?.begun ?? [], from, await converse(w, as, all.filter(x => !x.root_id && !threads.has(x.id)).map(x => message(p, x))))
  await hand(w, ...new Map([...all, ...[...threads.values()].flat()].map(x => [x.id, x])).values().flatMap(x => documents(p, as, x)))
  return { last: Math.max(i.last_post_at, seen?.last ?? 0), looked: again ? now : seen.looked, begun, threads: kept }
}

/** Not that somebody joined or a name was changed. */
const says = (x: Post) => !x.delete_at && !x.type.startsWith('system_')

/** Learns the names of people not met before. */
async function meet(w: W, p: Place, ids: string[]): Promise<void> {
  for (const l of some(unique(ids).filter(id => !p.people[id]), 100)) {
    for (const x of await w.web.json<Person[]>(`${p.server}/api/v4/users/ids`, { body: l })) p.people[x.id] = nameOf(x)
    for (const id of l) p.people[id] ??= 'Someone'
  }
}

/** Opens a message in any team the user is in, when the chat belongs to none. */
const link = (p: Place, i: { team_id: string }, id: string) => `${p.server}/${(p.teams.get(i.team_id) ?? [...p.teams.values()][0])?.name ?? '_redirect'}/pl/${id}`

function chat(p: Place, i: Channel): Chat {
  const t = p.teams.get(i.team_id), as = { id: i.id, url: (m: Message) => link(p, i, m.id), place: t?.display_name ?? new URL(p.server).host }
  if (i.type === 'D') {
    const other = i.name.split('__').find(id => id !== p.me.id), name = other ? p.people[other] ?? 'Someone' : 'Notes to self'
    return { ...as, name, group: false, people: other ? [name] : [] }
  }
  const people = i.type === 'G' ? i.display_name.split(', ').filter(n => n !== p.me.username) : []
  return { ...as, name: i.type === 'G' ? people.join(', ') : `#${i.display_name}`, group: true, people }
}

const who = (p: Place, x: Post) => (x.props?.from_webhook === 'true' && x.props.override_username) || (x.user_id === p.me.id ? ME : p.people[x.user_id] ?? 'Someone')
const files = (x: Post) => x.metadata?.files ?? []
const isPicture = (f: File) => f.mime_type.startsWith('image/')
function message(p: Place, x: Post): Message {
  const more = (x.props?.attachments ?? []).map(a => [a.pretext, a.author_name, a.title, a.text || (a.title ? '' : a.fallback), ...(a.fields ?? []).map(f => `${f.title ?? ''}: ${String(f.value ?? '')}`)].filter(Boolean).join('\n').slice(0, 2000))
  const pictures = files(x).filter(f => isPicture(f) && (f.has_preview_image || f.size < 8 << 20)).map(f => ({ name: `${f.id}.jpg`, url: `${p.server}/api/v4/files/${f.id}${f.has_preview_image ? '/preview' : ''}`, words: words(f.name) }))
  return { id: x.id, at: x.create_at, who: who(p, x), text: [x.message, ...more, ...files(x).filter(f => !isPicture(f)).map(f => f.name)].filter(Boolean).join('\n'), ...(pictures.length ? { pictures } : {}) }
}

/** Documents people shared, each an item of its own. */
const documents = (p: Place, as: Chat, x: Post): Draft[] => files(x).filter(f => DOCUMENT.test(f.name) && f.size < 25 << 20).map(f => {
  const by = who(p, x), file = `${f.id}/${f.name.replaceAll('/', '-')}`
  return {
    id: `file:${f.id}`, kind: 'file', title: titleOf(f.name), url: typeof as.url === 'string' ? as.url : as.url({ id: x.id, at: x.create_at, who: by, text: '' }), place: `${as.place} / ${as.group ? as.name : 'Direct messages'}`, author: by, people: unique([by, ...as.people]), created: f.create_at || x.create_at, version: '1', text: x.message,
    file, at: { [file]: `${p.server}/api/v4/files/${f.id}` },
  }
})
