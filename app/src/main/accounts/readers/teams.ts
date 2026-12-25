import { type Chat, ME, type Message, type Reader, type Shown, type Work, hash, plain, putTalks, reader, talks, time } from '../service'
import { Refused, SignedOut, type Web } from '../web'
import { Changed, lenient, list, open } from './form'
import { type App, type Pass, pass } from './microsoft'
import { DAY, HOUR, WEEK, hand, unique } from './some'

interface Said {
  id: string; version?: string | number; messagetype?: string; content?: string; from?: string; imdisplayname?: string | null; originalarrivaltime?: string; composetime?: string
  rootMessageId?: string; conversationLink?: string
  properties?: { deletetime?: string | number; subject?: string; title?: string; files?: unknown; cards?: unknown } | null
}
interface Conversation {
  id: string; lastMessage?: Partial<Said> | null
  threadProperties?: { topic?: string; threadType?: string; productThreadType?: string; topicThreadTopic?: string; spaceThreadTopic?: string; groupId?: string } | null
}
interface Older { _metadata?: { backwardLink?: string } }
interface Channel { team: string; name: string; group: string }
interface File { fileName?: string; title?: string; objectUrl?: string; itemid?: string; fileInfo?: { fileUrl?: string } }

interface Seen {
  /** Tells whether something was said since. */
  stamp: string
  /** The first messages of the conversations of the last days: what is said, changed or deleted later is looked for from there on. */
  starts: string[]
  /** In a channel: the newest change. */
  last: number
  looked: number
}
interface Cursor {
  chats: Record<string, Seen>
  people: Record<string, string>
  /** The whole list of chats was gone through once: later its top is enough. */
  whole: boolean
}
type W = Work<Cursor>

/** Changed and deleted messages are followed for so long. */
const LATE = WEEK
/** What the page's own token is for. It is exchanged for one that chats are read with. */
const WORK = 'api.spaces.skype.com', HOME = 'auth.fl.teams.microsoft.com'
const VIEW = 'view=msnp24Equivalent%7CsupportsMessageProperties&pageSize=200'
const TEAMS = /^teams\.(microsoft\.com|cloud\.microsoft|live\.com)$|^[a-z0-9-]+\.ng\.msg\.teams\.microsoft\.com$/
/** Pictures put into a message are kept here. Any other address in a message may be a stranger's: it is not asked. */
const MEDIA = /^[a-z0-9-]+\.(asm\.skype\.com|asyncgw\.teams\.microsoft\.com)$/
/** Messages about the chat itself, and calls. */
const NOISE = /^(ThreadActivity|Event|Control)\//

const at = (m: Partial<Said>) => time(m.originalarrivaltime) ?? time(m.composetime) ?? (Number(m.id) || 0)
const changed = (m: Partial<Said>) => Math.max(Number(m.version) || 0, at(m))
/** People are named by an address that ends with their number: "…/contacts/8:orgid:…". */
const from = (m: Said) => m.from?.split('/').pop() ?? ''
const root = (m: Said) => m.rootMessageId || /;messageid=(\d+)/.exec(m.conversationLink ?? '')?.[1] || m.id

/** The connection to Teams, as its own page has it. */
class Line {
  readonly web: Web
  readonly #app: App
  readonly #personal: boolean
  #until = 0
  who!: Pass
  /** The user's own number. */
  me = ''
  chats = ''
  #threads = ''
  #people = ''
  #teams = ''

  constructor(web: Web, app: App, personal: boolean) { this.web = web; this.#app = app; this.#personal = personal }

  /** Exchanges what the page has for a token to read chats with. False: nobody has signed in. */
  async enter(again = false): Promise<boolean> {
    const p = await pass(this.web, this.#app, this.#personal ? HOME : WORK, again)
    if (!p) return false
    const own = { origin: p.host, referer: `${p.host}/` }
    const a = await this.web.json<{ tokens?: { skypeToken?: string; expiresIn?: number }; skypeToken?: { skypetoken?: string; expiresIn?: number }; regionGtms?: Record<string, string> }>(
      `${p.host}${this.#personal ? '/api/auth/v2.0/authz/consumer' : '/api/authsvc/v1.0/authz'}`, { body: {}, headers: { ...own, authorization: `Bearer ${p.token}` } })
    const token = a.tokens?.skypeToken ?? a.skypeToken?.skypetoken
    if (!token) throw new Changed(this.#app.name, 'signing in')
    // where this account's chats are; only an address of Teams itself gets the token
    const place = (...names: string[]) => names.map(n => URL.parse(a.regionGtms?.[n] ?? '')).find(u => u?.protocol === 'https:' && TEAMS.test(u.host))?.href.replace(/\/$/, '')
    const chats = `${this.#personal ? `${p.host}/api/chatsvc/consumer` : place('chatServiceAfd', 'chatService') ?? `${p.host}/api/chatsvc/amer`}/v1`
    this.chats = `${chats}/users/ME/conversations`
    this.#threads = `${chats}/threads`
    this.#people = this.#personal ? '' : place('middleTier') ?? ''
    this.#teams = this.#personal ? '' : place('chatServiceAggregator') ?? `${p.host}/api/csa/amer`
    this.who = p
    const id = open<{ skypeid?: string }>(Buffer.from(token.split('.')[1] ?? '', 'base64url').toString())?.skypeid ?? ''
    this.me = id && !id.startsWith('8:') ? `8:${id}` : id
    this.#until = Math.min(p.until, Date.now() + ((a.tokens?.expiresIn ?? a.skypeToken?.expiresIn) || 3600) * 1000)
    this.web.sign(TEAMS, {
      ...own, authentication: `skypetoken=${token}`, 'x-skypetoken': token, 'x-ms-client-version': '1415/1.0.0.2025010401',
      ...(this.#personal ? { 'ms-ic3-product': 'tfl', 'ms-ic3-additional-product': 'Sfl' } : { authorization: `Bearer ${p.token}` }),
    })
    this.web.sign(MEDIA, { authorization: `skype_token ${token}` })
    return true
  }

  /** The first reading can take longer than a token lasts. */
  async ask<T>(url: string, body?: unknown, headers?: Record<string, string>): Promise<T> {
    if (Date.now() > this.#until - 300_000) await this.enter(true)
    const r = { ...(body === undefined ? {} : { body }), ...(headers ? { headers } : {}) }
    try { return await this.web.json<T>(url, r) } catch (e) {
      if (!(e instanceof SignedOut)) throw e
      await this.enter(true)
      return this.web.json<T>(url, r)
    }
  }
  /** The next page of a list goes back in time. Its address may name a host inside Microsoft: only what is asked counts. */
  older(a: Older, base: string): string { const q = URL.parse(a._metadata?.backwardLink ?? '')?.search; return q ? base + q : '' }

  async members(id: string): Promise<string[]> {
    const a = await this.ask<{ members?: { id?: string }[] }>(`${this.#threads}/${encodeURIComponent(id)}?view=msnp24Equivalent`)
    return (a.members ?? []).map(m => m.id ?? '').filter(Boolean)
  }
  /** The names of people, asked as the page does. It is a question, though sent as a POST. */
  async named(ids: string[]): Promise<{ mri?: string; displayName?: string }[]> {
    if (!this.#people) return []
    const a = await this.ask<{ value?: unknown }>(`${this.#people}/beta/users/fetchShortProfile?isMailAddress=false&enableGuest=true&skypeTeamsInfo=true&canBeSmtpAddress=false&includeIBBarredUsers=true&includeDisabledAccounts=true&includeBots=true`, ids)
    return list(this.#app.name, 'names', a.value)
  }
  /** The channels of all teams, by their numbers. */
  async channels(): Promise<Map<string, Channel>> {
    const all = new Map<string, Channel>()
    if (!this.#teams) return all
    const p = await pass(this.web, this.#app, 'chatsvcagg.teams.microsoft.com')
    const a = await this.ask<{ teams?: unknown }>(`${this.#teams}/api/v3/teams/users/me?isPrefetch=false&enableMembershipSummary=true`, undefined, p ? { authorization: `Bearer ${p.token}` } : {})
    for (const t of list<{ displayName?: string; teamSiteInformation?: { groupId?: string }; channels?: { id?: string; displayName?: string }[] }>(this.#app.name, 'teams', a.teams)) {
      for (const c of t.channels ?? []) if (c.id) all.set(c.id, { team: t.displayName ?? '', name: c.displayName ?? '', group: t.teamSiteInformation?.groupId ?? '' })
    }
    return all
  }
}

function teams(o: { id: string; name: string; about: string; start: string; hosts: RegExp; app: App; personal: boolean }): Reader {
  return reader<Cursor>({
    id: o.id, name: o.name, about: o.about, home: new URL(o.start).origin, colour: '#5b5fc7', version: 1, pause: 1000,
    window: { start: o.start, hosts: o.hosts },
    async who(web) {
      const p = await pass(web, o.app, o.personal ? HOME : WORK)
      return p && { name: `${p.name || p.user || 'You'} on Teams`, me: p.user }
    },

    async read(all) {
      const { w, tell } = lenient(all, o.app.name)
      const l = new Line(w.web, o.app, o.personal)
      if (!await l.enter()) throw new SignedOut()
      const c: Cursor = w.cursor ?? { chats: {}, people: {}, whole: false }, names = new Names(l, c.people)
      let channels = new Map<string, Channel>()
      try { channels = await l.channels() } catch (e) {
        if (w.stopped || e instanceof SignedOut) throw e
        w.warn('The list of your teams could not be read, so some channels are missing or without a name.')
      }

      const chats = new Map<string, Conversation>()
      for (let next = `${l.chats}?view=msnp24Equivalent&pageSize=200`; next && !w.stopped;) {
        const a = await l.ask<{ conversations?: unknown } & Older>(next), page = list<Conversation>(o.app.name, 'chats', a.conversations).filter(x => x.id), had = chats.size
        for (const x of page) if (!chats.has(x.id)) chats.set(x.id, x)
        if (chats.size === had || (c.whole && page.every(x => skip(x) || c.chats[x.id]?.stamp === stamp(x)))) break
        next = l.older(a, l.chats)
      }
      if (w.stopped) return 'part'
      for (const id of channels.keys()) if (!chats.has(id)) chats.set(id, { id })

      const now = Date.now(), todo = [...chats.values()].filter(x => !skip(x)).flatMap(x => {
        const seen = c.chats[x.id], late = seen !== undefined && now - seen.looked > (x.lastMessage ? 6 * HOUR : DAY) && (!x.lastMessage || now - at(x.lastMessage) < LATE)
        // one that only its team names has nothing to compare: it is looked at once a day
        return !seen || late || (x.lastMessage && seen.stamp !== stamp(x)) ? [{ x, seen, late }] : []
      })
      let bad = 0, why: Refused | undefined
      for (const [n, { x, seen, late }] of todo.entries()) {
        if (w.stopped) return 'part'
        w.progress(n, todo.length)
        try {
          const got = await conversation(w, l, names, x, channels.get(x.id), seen, late)
          if (w.stopped) return 'part'
          c.chats[x.id] = got
        } catch (e) {
          if (!(e instanceof Refused)) throw e
          bad++
          why = e
          // left, or no longer there: asked for again when something new is said in it
          if (e.status === 403 || e.status === 404) c.chats[x.id] = { starts: [], last: 0, ...seen, stamp: stamp(x), looked: now }
          continue
        }
        await w.keep(c)
      }
      tell()
      if (why && bad === todo.length && bad > 3) throw why
      if (why) w.warn(`${bad} of ${todo.length} chats could not be read: ${why.message}`)
      c.whole = true
      await w.keep(c)
      return 'part'
    },
  })
}

/** Teams keeps lists of its own as chats: mentions, calls, what was saved. The notes to oneself are one too. */
const skip = (x: Conversation) => x.id.startsWith('48:') && x.id !== '48:notes'
const stamp = (x: Conversation) => (x.lastMessage ? `${x.lastMessage.id ?? ''} ${x.lastMessage.version ?? ''} ${x.lastMessage.composetime ?? ''}` : '')

async function conversation(w: W, l: Line, names: Names, x: Conversation, channel: Channel | undefined, seen: Seen | undefined, late: boolean): Promise<Seen> {
  const done: Seen = { stamp: stamp(x), starts: seen?.starts ?? [], last: seen?.last ?? 0, looked: Date.now() }
  const p = x.threadProperties ?? {}, isChannel = channel !== undefined || /^(topic|space)$/.test(p.threadType ?? '') || (!p.threadType && x.id.includes('@thread.tacv2'))
  if (isChannel) {
    const team = channel?.team || p.spaceThreadTopic || 'Teams', name = channel?.name || p.topicThreadTopic || p.topic || 'General'
    if (!w.wanted(name, team)) return done
    await posts(w, l, names, { id: x.id, name, group: true, people: [], url: '', place: team }, channel?.group ?? p.groupId ?? '', seen, done)
    return done
  }

  const before = await names.chat(x)
  if (before.name && !w.wanted(before.name, before.place)) return done
  const start = Number((late ? seen?.starts[0] : seen?.starts.at(-1)) ?? 0) || w.since
  const all = (await history(w, l, x.id, start)).filter(m => (Number(m.id) || at(m)) >= start)
  if (w.stopped) return done
  names.learn(all)
  // of personal accounts, people's names come with their messages only
  const as = before.name ? before : { ...await names.chat(x) }
  as.name ||= 'Chat'
  if (!w.wanted(as.name, as.place)) return done
  as.url = m => link(l, x.id, m.id)
  const said = all.flatMap(m => message(names, m)), now = talks(as, said).items.map(i => i.id.slice(as.id.length + 1))
  await w.gone(...done.starts.filter(s => Number(s) >= start && !now.includes(s)).map(s => `${as.id}:${s}`))
  await putTalks(w, as, said)
  await shared(w, names, all, as, as.url)
  const starts = [...done.starts.filter(s => Number(s) < start), ...now]
  return { ...done, starts: starts.filter((s, i) => i === starts.length - 1 || Number(s) > Date.now() - LATE) }
}

/** The posts of a channel, each with its answers a talk of its own. */
async function posts(w: W, l: Line, names: Names, as: Chat, group: string, seen: Seen | undefined, done: Seen): Promise<void> {
  const start = seen?.last ? seen.last + 1 : w.since
  const all = (await history(w, l, as.id, start)).filter(m => changed(m) >= start)
  if (w.stopped) return
  names.learn(all)
  for (const [first, some] of Map.groupBy(all, root)) {
    // an answer to an older post: the whole of it once more
    const whole = !seen && some.some(m => m.id === first) ? some : await history(w, l, `${as.id};messageid=${first}`, 0)
    if (w.stopped) return
    names.learn(whole)
    const url = (m: { id: string }) => link(l, as.id, m.id, first, group), post: Chat = { ...as, id: `${as.id}/${first}`, url }
    const said = whole.flatMap(m => message(names, m)), now = new Set(talks(post, said).items.map(i => i.id))
    await w.gone(...unique([...whole, ...some].filter(m => m.properties?.deletetime).map(m => `${post.id}:${m.id}`)).filter(id => !now.has(id)))
    await putTalks(w, post, said)
    await shared(w, names, some, as, url)
  }
  done.last = all.reduce((n, m) => Math.max(n, changed(m)), done.last)
}

/** What was said or changed since then, in any order. */
async function history(w: W, l: Line, id: string, since: number): Promise<Said[]> {
  const base = `${l.chats}/${encodeURIComponent(id)}/messages`, got = new Map<string, Said>()
  for (let next = `${base}?${VIEW}&startTime=${Math.max(1, Math.floor(since) - 1000)}`; next && !w.stopped;) {
    const a = await l.ask<{ messages?: unknown } & Older>(next), page = list<Said>('Microsoft Teams', 'messages', a.messages), had = got.size
    // a message that was changed can come twice: the newest form counts
    for (const m of page) if (m.id && (!got.has(m.id) || Number(got.get(m.id)!.version ?? 0) < Number(m.version ?? 0))) got.set(m.id, m)
    if (got.size === had || page.every(m => changed(m) < since)) break
    next = l.older(a, base)
  }
  return [...got.values()]
}

function link(l: Line, chat: string, id: string, first?: string, group = ''): string {
  const q = new URLSearchParams({ tenantId: l.who.tenant, ...(first ? { groupId: group, parentMessageId: first, createdTime: id } : { context: '{"contextType":"chat"}' }) })
  return `${l.who.host}/l/message/${encodeURIComponent(chat)}/${id}?${q}`
}

const inside = (tag: string, name: string) => new RegExp(`\\s${name}=(?:"([^"]*)"|'([^']*)')`, 'i').exec(tag)?.slice(1).find(v => v !== undefined)?.replaceAll('&amp;', '&') ?? ''
/** Pictures in a message, in the size they were sent. Accounts that came from Skype have an older form too. */
function pictures(html: string): Shown[] {
  const urls = [
    ...[...html.matchAll(/<img\b[^>]*>/gi)].map(m => inside(m[0], 'src').replace(/\/views\/imgo(?=$|\?)/, '/views/imgpsh_fullsize')),
    ...[...html.matchAll(/<URIObject\b[^>]*>/gi)].flatMap(m => (/^Picture/i.test(inside(m[0], 'type')) ? [`${inside(m[0], 'uri')}/views/imgpsh_fullsize`] : [])),
  ]
  return unique(urls).flatMap(url => { const u = URL.parse(url), id = /\/objects\/([\w.-]+)/.exec(u?.pathname ?? '')?.[1]; return u?.protocol === 'https:' && MEDIA.test(u.host) && id ? [{ name: `${id}.png`, url }] : [] })
}

/** What a message says, as people read it: not the message it answers, which stands above it. */
function text(m: Said): string {
  const html = (m.content ?? '').replace(/<blockquote\b[^>]*schema\.skype\.com\/(Reply|Forward)[\s\S]*?<\/blockquote>/gi, '').replace(/<img\b[^>]*AMSImage[^>]*>/gi, '')
  const own = /<URIObject\b/i.test(html) ? inside(/<OriginalName\b[^>]*>/i.exec(html)?.[0] ?? '', 'v') : plain(html)
  const cards = (open<unknown[]>(m.properties?.cards) ?? []).flatMap(c => words(c)).join('\n').slice(0, 2000)
  return [m.properties?.subject || m.properties?.title, own, cards, ...files(m).map(f => f.name)].filter(Boolean).join('\n')
}
/** The words on a card that a program sent. */
function words(v: unknown): string[] {
  if (Array.isArray(v)) return v.flatMap(words)
  if (!v || typeof v !== 'object') return []
  const o = v as Record<string, unknown>
  return [...['title', 'subtitle', 'text', 'value'].flatMap(k => (typeof o[k] === 'string' ? [plain(o[k])] : [])), ...['content', 'body', 'items', 'columns', 'facts', 'sections'].flatMap(k => words(o[k]))]
}
const files = (m: Said) => (open<File[]>(m.properties?.files) ?? []).flatMap(f => { const name = f?.fileName || f?.title, url = f?.objectUrl || f?.fileInfo?.fileUrl || ''; return name ? [{ name, id: f.itemid || hash(url, name), url: /^https:/i.test(url) ? url : '' }] : [] })

function message(names: Names, m: Said): Message[] {
  if (NOISE.test(m.messagetype ?? '') || m.properties?.deletetime) return []
  return [{ id: m.id, at: at(m), who: names.who(m), text: text(m), pictures: pictures(m.content ?? '') }]
}

/** Files people shared, by name. They are not opened: SharePoint shows others who has opened a file. */
async function shared(w: W, names: Names, all: Said[], as: Chat, url: (m: Message) => string): Promise<void> {
  await hand(w, ...all.filter(m => !m.properties?.deletetime).flatMap(m => files(m).map(f => {
    const who = names.who(m)
    return { id: `file:${f.id}`, kind: 'file' as const, title: f.name, url: f.url || url({ id: m.id } as Message), place: `${as.place} / ${as.name}`, author: who, people: unique([who, ...as.people]), created: at(m), text: text(m) }
  })))
}

/** Who is who. The cursor keeps the names, so that they are asked for once. */
class Names {
  readonly #l: Line
  readonly #all: Record<string, string>
  readonly #asked = new Set<string>()
  constructor(l: Line, all: Record<string, string>) { this.#l = l; this.#all = all }

  learn(said: Said[]): void { for (const m of said) if (m.imdisplayname && from(m)) this.#all[from(m)] = m.imdisplayname }
  who(m: Said): string { return from(m) === this.#l.me ? ME : m.imdisplayname || this.#all[from(m)] || 'someone' }

  async #meet(ids: string[]): Promise<void> {
    const some = ids.filter(id => !this.#all[id] && !this.#asked.has(id)).slice(0, 200)
    if (!some.length) return
    for (const id of some) this.#asked.add(id)
    try { for (const p of await this.#l.named(some)) if (p.mri && p.displayName) this.#all[p.mri] = p.displayName } catch (e) { if (!(e instanceof Refused || e instanceof Changed)) throw e }
  }

  /** A chat as Teams shows it: with its topic, or the names of the others. The name is empty while nobody is known. */
  async chat(x: Conversation): Promise<Chat> {
    const p = x.threadProperties ?? {}, chat = { id: x.id, url: '', place: p.threadType === 'meeting' || x.id.includes(':meeting_') ? 'Meetings' : 'Chats' }
    if (x.id === '48:notes') return { ...chat, name: 'Notes to self', group: false, people: [] }
    const two = /^19:([0-9a-f-]{36})_([0-9a-f-]{36})@unq\.gbl\.spaces$/i.exec(x.id)
    const all = two ? [`8:orgid:${two[1]}`, `8:orgid:${two[2]}`] : /^(8|28):/.test(x.id) ? [x.id] : p.topic && chat.place === 'Meetings' ? [] : await this.#l.members(x.id).catch(e => { if (e instanceof Refused) return []; throw e })
    const others = unique(all).filter(id => id !== this.#l.me)
    await this.#meet(others)
    const people = unique(others.map(id => this.#all[id]))
    return { ...chat, name: p.topic || (people.length > 4 ? `${people.slice(0, 3).join(', ')} and ${others.length - 3} more` : people.join(', ')), group: others.length > 1 || chat.place === 'Meetings', people }
  }
}

/** For work and school. The page may be at either of two hosts: Microsoft is moving from the first to the second. */
export const teamsWork = teams({
  id: 'teams', name: 'Microsoft Teams', about: 'Chats, channels and meeting chats of your work or school, with pictures and names of files', start: 'https://teams.microsoft.com/v2/', hosts: /^teams\.(microsoft\.com|cloud\.microsoft)$/, personal: false,
  app: { name: 'Microsoft Teams', pages: ['https://teams.microsoft.com/robots.txt', 'https://teams.cloud.microsoft/robots.txt'], back: '/v2/authv2' },
})
export const teamsHome = teams({
  id: 'teams-personal', name: 'Teams, personal', about: 'Chats of a personal Microsoft account, also those that came from Skype', start: 'https://teams.live.com/v2/', hosts: /^teams\.live\.com$/, personal: true,
  app: { name: 'Microsoft Teams', pages: ['https://teams.live.com/robots.txt'], back: '/v2/authv2' },
})
