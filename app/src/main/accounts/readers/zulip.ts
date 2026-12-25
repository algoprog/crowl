import { type Chat, ME, type Message, type Work, hash, reader, titleOf } from '../service'
import type { Web } from '../web'
import { type Begun, DAY, DOCUMENT, type Draft, HOUR, LATE, PICTURE, converse, hand, links, only, serverOf, unique, words } from './some'

interface Said {
  id: number; sender_id: number; sender_full_name: string; type: 'stream' | 'private'; stream_id?: number; subject: string; timestamp: number; content: string; flags?: string[]
  /** The name of a channel, or everyone in a direct message. */
  display_recipient: string | { id: number; full_name: string }[]
}

/** The last message read and when it was written, when changes were last looked for and all was last gone through, and the conversations that may still change. */
interface Cursor { last: number; at: number; looked: number; whole: number; chats: Record<string, Begun> }
type W = Work<Cursor>

const signIn = (web: Web, server: string, address: string, key: string) => web.sign(only(server), { authorization: `Basic ${Buffer.from(`${address}:${key}`).toString('base64')}` })
/** A conversation is named after its first message: "4/ab12:317". */
const firstOf = (b: Begun[number]) => Number(b[0].split(':').at(-1))

export const zulip = reader<Cursor>({
  // 200 questions a minute, of up to a thousand messages each
  id: 'zulip', name: 'Zulip', about: 'Channels by topic and direct messages, with files and pictures', home: 'https://zulip.com', colour: '#6492fe', version: 1, pause: 500,
  key: {
    steps: ['In Zulip, open “Settings” and there “Account & privacy”.', 'Under “API key” press “Manage your API key”, type your password and press “Get API key”.', 'Copy the key and paste it here, with the mail address you sign in with.'],
    label: 'API key', server: 'https://example.zulipchat.com', address: 'you@example.org',
  },
  async who(web, key, { server, address }) {
    signIn(web, server, address, key)
    const me = await web.json<{ user_id: number; full_name: string }>(`${server}/api/v1/users/me`), { realm_name } = await web.json<{ realm_name?: string }>(`${server}/api/v1/server_settings`)
    const place = realm_name || new URL(server).host
    return { name: `${me.full_name} on ${place}`, me: `${me.user_id}`, with: { place } }
  },

  async read(w) {
    const server = serverOf(w), now = Date.now(), c: Cursor = w.cursor ?? { last: 0, at: 0, looked: now, whole: now, chats: {} }
    signIn(w.web, server, String(w.account.with.address ?? ''), w.key)
    const p = { server, place: String(w.account.with.place ?? ''), me: (await w.web.json<{ user_id: number }>(`${server}/api/v1/users/me`)).user_id }
    // the first reading goes on where it was stopped; later ones go through everything now and then
    const whole = now - c.whole > 30 * DAY, again = !whole && now - c.looked > 6 * HOUR, last = c.last
    if (!whole && !again && last && !(await messages(w, server, `${last}`, 5)).list.some(m => m.id > last)) return 'part'

    // a new message may belong to the last conversation of its chat, so messages are read from where that one began
    const from = new Map<string, number>()
    if (!whole) for (const [key, begun] of Object.entries(c.chats)) {
      const b = again ? begun[0] : begun.at(-1)![2] > c.at - 4 * HOUR ? begun.at(-1) : undefined
      if (b) from.set(key, firstOf(b))
    }
    const mine = (key: string, m: Said) => whole || m.id > last || (from.has(key) ? m.id >= from.get(key)! : again && m.timestamp * 1000 > now - LATE)

    const open = new Map<string, Message[]>(), found = new Map<string, Map<string, Begun[number]>>(), before = new Map(Object.entries(c.chats))
    let anchor = whole || !last ? await start(w, server) : `${Math.min(last, ...from.values())}`
    for (let end = false, done = 0, had = -1; !end;) {
      // the last one of the page before comes along again
      const { list: got, newest } = await messages(w, server, anchor, 1000), list = got.filter(m => m.id > had)
      if (w.stopped) return 'part'
      const page = new Map<string, Said[]>()
      for (const m of list) {
        const key = chatOf(m)
        if (mine(key, m) && m.timestamp * 1000 >= w.since && w.wanted(...typeof m.display_recipient === 'string' ? [m.display_recipient, m.subject] : m.display_recipient.map(x => x.full_name), p.place)) page.set(key, [...page.get(key) ?? [], m])
      }
      for (const [key, said] of page) {
        const as = chat(p, key, said[0]!), all = [...open.get(key) ?? [], ...said.map(m => message(p, m))], begun = await converse(w, as, all)
        await hand(w, ...said.flatMap(m => documents(p, as, m)))
        const f = found.get(key) ?? new Map<string, Begun[number]>()
        for (const b of begun) f.set(b[0], b)
        found.set(key, f)
        // the last conversation may go on in the next page
        open.set(key, all.filter(m => m.at >= (begun.at(-1)?.[1] ?? Infinity)))
        c.chats[key] = [...(before.get(key) ?? []).filter(b => !whole && firstOf(b) < (from.get(key) ?? last + 1)), ...f.values()].filter(b => b[2] > now - LATE)
      }
      const top = list.at(-1)
      end = newest || !top
      if (top) anchor = `${had = top.id}`
      w.progress(done += list.length, done + (end ? 0 : 1000))
      if (!top || top.id <= c.last) continue
      c.last = top.id
      c.at = top.timestamp * 1000
      if (!whole && !again) await w.keep(c)
    }

    // what began there before and is no longer found was deleted, or moved to another topic
    for (const [key, begun] of before) {
      const out = begun.filter(b => !found.get(key)?.has(b[0]) && (whole || firstOf(b) >= (from.get(key) ?? Infinity)))
      await w.gone(...out.map(b => b[0]))
      const left = (c.chats[key] ?? []).filter(b => !out.includes(b) && b[2] > now - LATE)
      if (left.length) c.chats[key] = left
      else delete c.chats[key]
    }
    await w.keep({ ...c, ...(again || whole ? { looked: now } : {}), ...(whole ? { whole: now } : {}) })
    return whole ? 'whole' : 'part'
  },
})

/** Messages from this one on, the oldest first. Asking marks nothing as read. */
async function messages(w: W, server: string, anchor: string, n: number): Promise<{ list: Said[]; newest: boolean }> {
  const a = await w.web.json<{ messages: Said[]; found_newest: boolean }>(`${server}/api/v1/messages?${new URLSearchParams({ anchor, num_before: '0', num_after: `${n}`, narrow: '[]', apply_markdown: 'false', client_gravatar: 'true' })}`)
  return { list: a.messages, newest: a.found_newest }
}
/** Where to begin when only the last months are wanted. Servers before Zulip 12 cannot be asked for a day: there all is gone through. */
async function start(w: W, server: string): Promise<string> {
  if (!w.since) return 'oldest'
  const a = await w.web.json<{ messages: Said[] } | null>(`${server}/api/v1/messages?${new URLSearchParams({ anchor: 'date', anchor_date: new Date(w.since).toISOString(), num_before: '0', num_after: '1', narrow: '[]', apply_markdown: 'false' })}`, { allow: [400] })
  return a?.messages[0] ? `${a.messages[0].id}` : 'oldest'
}

const chatOf = (m: Said) => (typeof m.display_recipient === 'string' ? `${m.stream_id}/${hash(m.subject.toLowerCase())}` : `dm/${m.display_recipient.map(x => x.id).sort((a, b) => a - b).join('-')}`)
/** Zulip writes "." for "%" in its addresses. */
const inUrl = (s: string) => encodeURIComponent(s).replace(/[.()]/g, x => `%${x.charCodeAt(0).toString(16).toUpperCase()}`).replaceAll('%', '.')

interface Place { server: string; place: string; me: number }
function chat(p: Place, key: string, m: Said): Chat {
  const near = (id: string) => `/near/${id}`
  if (typeof m.display_recipient === 'string') return { id: key, name: `#${m.display_recipient} > ${m.subject || 'general chat'}`, group: true, people: [], place: p.place, url: f => `${p.server}/#narrow/channel/${m.stream_id}/topic/${inUrl(m.subject)}${near(f.id)}` }
  const others = m.display_recipient.filter(x => x.id !== p.me).map(x => x.full_name), ids = m.display_recipient.map(x => x.id).join(',')
  return { id: key, name: others.join(', ') || 'Notes to self', group: others.length > 1, people: others, place: p.place, url: f => `${p.server}/#narrow/dm/${ids}-dm${near(f.id)}` }
}

/** What was put into a message as a file. */
const uploads = (p: Place, m: Said) => links(m.content).flatMap(l => {
  const path = /^(?:https?:\/\/[^/]+)?(\/user_uploads\/[^?#]+)/.exec(l.url)?.[1], url = path && URL.parse(path, p.server)
  if (!url || (/^https?:/.test(l.url) && !l.url.startsWith(`${p.server}/`))) return []
  let name = url.pathname.split('/').at(-1)!
  try { name = decodeURIComponent(name) } catch { /* as it is written */ }
  return [{ id: hash(url.pathname), name, url: url.href, words: l.words }]
})

function message(p: Place, m: Said): Message {
  const text = m.content
    .replace(/!?\[([^\]]*)\]\((?:https?:\/\/[^/\s)]+)?\/user_uploads\/[^)]*\)/g, (_all, name: string) => (PICTURE.test(name) || !name ? words(name) : name))
    .replace(/@_?\*\*([^*|]+)(\|\d+)?\*\*/g, '@$1').replace(/#\*\*([^*>]+)(?:>([^*@]+))?(?:@\d+)?\*\*/g, (_all, c: string, t?: string) => (t ? `#${c} > ${t}` : `#${c}`))
  const pictures = uploads(p, m).filter(f => PICTURE.test(f.name)).map(f => ({ name: `${f.id}/${f.name}`, url: f.url, words: words(f.words) }))
  return { id: `${m.id}`, at: m.timestamp * 1000, who: m.sender_id === p.me ? ME : m.sender_full_name, text, starred: Boolean(m.flags?.includes('starred')), ...(pictures.length ? { pictures } : {}) }
}

/** Documents people shared, each an item of its own. */
const documents = (p: Place, as: Chat, m: Said): Draft[] => uploads(p, m).filter(f => DOCUMENT.test(f.name)).map(f => {
  const by = m.sender_id === p.me ? ME : m.sender_full_name, file = `${f.id}/${f.name}`, said = message(p, m)
  return {
    id: `file:${f.id}`, kind: 'file', title: titleOf(f.words || f.name), url: typeof as.url === 'string' ? as.url : as.url(said), place: `${p.place} / ${as.group ? as.name : 'Direct messages'}`, author: by, people: unique([by, ...as.people]), created: said.at, version: '1', text: said.text,
    file, at: { [file]: f.url },
  }
})
