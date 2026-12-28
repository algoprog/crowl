import { type Work, reader, time } from '../service'
import type { Web } from '../web'
import { type Attached, type Draft, type Files, HOUR, WEEK, attach, day, hand, handWith, part, still, unique, without } from './some'

interface Board { id: string; name: string; desc: string; url: string; closed: boolean; dateLastActivity: string | null; organization?: { displayName: string } | null; lists: { id: string; name: string }[] }
interface Card {
  id: string; name: string; desc: string; shortUrl: string; closed: boolean; idList: string; dateLastActivity: string; due: string | null; dueComplete: boolean; labels: { name: string | null; color: string | null }[]; members: { fullName: string }[]
  checklists: { name: string; checkItems: { name: string; state: string; pos: number }[] }[]; actions: { id: string; date: string; data: { text?: string }; memberCreator?: { fullName: string } | null }[]
  attachments: { id: string; name: string; fileName?: string; url: string; isUpload: boolean; mimeType: string | null; bytes: number | null; date: string; previews?: { url: string; width: number }[] }[]
}

/** The last change of each board at the last look, and when all was last gone through. */
interface Cursor { boards: Record<string, string>; whole: number; files: Files }

const API = 'https://api.trello.com/1'
const CARD = new URLSearchParams({
  fields: 'name,desc,shortUrl,closed,idList,dateLastActivity,due,dueComplete,labels', members: 'true', member_fields: 'fullName', checklists: 'all', attachments: 'true',
  actions: 'commentCard,copyCommentCard', actions_limit: '300', action_fields: 'date,data', action_memberCreator_fields: 'fullName', action_member: 'false',
})
const BOARDS = `${API}/members/me/boards?filter=all&fields=name,desc,url,closed,dateLastActivity&lists=all&organization=true&organization_fields=displayName`

/** Two keys: one of the "app" the user made, 32 letters long, and the one that opens the account. In whichever field each was pasted. */
function signIn(web: Web, ...pasted: string[]): boolean {
  const all = pasted.join(' ').match(/\w{20,}/g) ?? [], app = all.find(k => k.length === 32), own = all.find(k => k !== app)
  // files are only given to those who sign in the way of the header
  if (app && own) web.sign(/^(api\.)?trello\.com$/, { authorization: `OAuth oauth_consumer_key="${app}", oauth_token="${own}"` })
  return Boolean(app && own)
}

export const trello = reader<Cursor>({
  // 100 questions in 10 seconds
  id: 'trello', name: 'Trello', about: 'Boards and cards with lists to tick off, comments and files', home: 'https://trello.com', colour: '#0c66e4', version: 1, pause: 200,
  key: {
    steps: [
      'Open the page below and press “New”. Choose that your app uses no Power-Up capabilities, name it Crowler, choose any workspace, and press “Create”.', 'Open “Trello Auth” and press “Generate a new API key”. Copy the key and paste it here.',
      'Beside the key, click the word “Token” and press “Allow”. Copy the long token too, and paste it below the key.',
    ],
    link: 'https://trello.com/apps/admin', label: 'Token', address: '32 letters and digits', called: 'API key',
  },
  async who(web, key, { address }) {
    if (!signIn(web, address, key)) throw new Error('One of the two is not right: the API key has 32 letters and digits, and the token is longer.')
    const me = await web.json<{ id: string; fullName: string; username: string } | null>(`${API}/members/me?fields=fullName,username`, { allow: [400] })
    return me && { name: `${me.fullName || me.username} on Trello`, me: me.id }
  },

  async read(w) {
    signIn(w.web, String(w.account.with.address ?? ''), w.key)
    const now = Date.now(), c: Cursor = w.cursor ?? { boards: {}, whole: 0, files: {} }, whole = now - c.whole > WEEK
    const boards = (await w.web.json<Board[]>(BOARDS)).filter(b => w.wanted(b.name, b.organization?.displayName ?? ''))
    await hand(w, ...boards.map(board))
    let complete = true
    const todo = boards.filter(b => whole || c.boards[b.id] !== `${b.dateLastActivity}`)
    for (const [n, b] of todo.entries()) {
      if (w.stopped) return 'part'
      w.progress(n, todo.length)
      const ok = await part(w, b.name, () => cards(w, c.files, b, c.boards[b.id] ? now - 2 * WEEK : 0))
      if (ok) c.boards[b.id] = `${b.dateLastActivity}`
      complete &&= ok
      await w.keep(c)
    }
    if (w.stopped) return 'part'
    if (whole) await w.keep({ ...c, whole: now })
    return whole && complete ? 'whole' : 'part'
  },
})

async function cards(w: Work<Cursor>, files: Files, b: Board, recent: number): Promise<void> {
  // first only which there are and when each was changed
  for (let before = ''; ;) {
    const all = await w.web.json<{ id: string; dateLastActivity: string }[]>(`${API}/boards/${b.id}/cards/all?fields=dateLastActivity&sort=-id&limit=1000${before && `&before=${before}`}`)
    const had = await w.known(all.map(i => i.id)), late = all.filter(i => (time(i.dateLastActivity) ?? 0) >= w.since)
    for (const i of late) {
      if (w.stopped) return
      if (had.get(i.id) !== i.dateLastActivity) await handWith(w, files, card(b, await w.web.json<Card>(`${API}/cards/${i.id}?${CARD}`)))
      else await still(w, files, i.id)
    }
    if (all.length < 1000) break
    before = all.at(-1)!.id
  }
  // cards that were deleted of late
  if (recent) {
    const out = await w.web.json<{ data: { card?: { id: string } } }[]>(`${API}/boards/${b.id}/actions?filter=deleteCard&fields=data&memberCreator=false&member=false&limit=1000&since=${new Date(recent - HOUR).toISOString()}`)
    await without(w, files, ...out.flatMap(a => a.data.card?.id ?? []))
  }
}

const place = (b: Board) => b.organization?.displayName ?? 'Boards'
const board = (b: Board): Draft => ({ id: `board:${b.id}`, kind: 'page', title: b.name, url: b.url, place: place(b), text: b.desc || b.name, extra: b.closed ? { status: 'closed' } : {} })

function card(b: Board, i: Card): Draft[] {
  const list = b.lists.find(l => l.id === i.idList)?.name, said = i.actions.filter(a => a.data.text?.trim()).sort((x, y) => x.date.localeCompare(y.date)), web = i.attachments.filter(a => !a.isUpload)
  const files = i.attachments.filter(a => a.isUpload).map((a): Attached => {
    const picture = a.mimeType?.startsWith('image/'), small = a.previews?.filter(p => p.width <= 1600).sort((x, y) => y.width - x.width)[0], name = a.fileName ?? a.name
    return { id: a.id, name: picture && !/\.\w{3,4}$/.test(name) ? `${name}.png` : name, words: a.name, url: (picture && small?.url) || a.url, open: i.shortUrl, made: time(a.date), size: a.bytes ?? 0 }
  })
  return attach({
    // the first half of the name of a card is when it was made
    id: i.id, kind: 'task', title: i.name, url: i.shortUrl, place: [place(b), b.name].join(' / '), people: unique([...i.members.map(m => m.fullName), ...said.map(a => a.memberCreator?.fullName)]), created: parseInt(i.id.slice(0, 8), 16) * 1000, modified: time(i.dateLastActivity), version: i.dateLastActivity,
    parts: [
      { text: i.desc.trim() || i.name },
      ...i.checklists.map(l => ({ text: [l.name, ...[...l.checkItems].sort((x, y) => x.pos - y.pos).map(x => `- [${x.state === 'complete' ? 'x' : ' '}] ${x.name}`)].join('\n') })),
      ...(web.length ? [{ text: web.map(a => (a.name && a.name !== a.url ? `${a.name}: ${a.url}` : a.url)).join('\n'), place: 'Links' }] : []),
      ...said.map(a => ({ text: `${a.memberCreator?.fullName ?? 'Someone'}: ${a.data.text!.trim()}`, place: day(a.date) })),
    ],
    extra: { status: i.closed || b.closed ? 'archived' : i.dueComplete ? 'done' : list ?? 'open', ...(list ? { list } : {}), labels: i.labels.flatMap(l => l.name || l.color || []), ...(i.due ? { due: i.due } : {}) },
  }, files)
}
