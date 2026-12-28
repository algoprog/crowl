import { type Piece, type Work, reader, time } from '../service'
import { Later, Refused, SignedOut, TooLarge, type Web } from '../web'
import { DAY, type Draft, WEEK, day, hand, part, some, unique } from './some'

interface Folder { id: string; name: string }
interface File { key: string; name: string; thumbnail_url?: string; last_modified: string; where: string[] }
interface Node { id: string; name: string; type: string; visible?: boolean; characters?: string; children?: Node[]; absoluteBoundingBox?: { width: number; height: number } | null }
interface Said { id: string; message: string; user: { handle: string }; created_at: string; resolved_at: string | null; parent_id?: string }

/** Until when files are left alone, the files whose comments are still to be read, when comments were last looked for, and when in all files. */
interface Cursor { wait: number; ask: string[]; daily: number; whole: number }
type W = Work<Cursor>

const API = 'https://api.figma.com'
/** So many pictures of one file, and of one page in it. */
const PICTURES = 24, OF_A_PAGE = 6

/** The addresses of teams, folders and files: Figma does not say which ones an account has. */
function named(addresses: unknown): { teams: string[]; folders: string[]; files: string[] } {
  const all = String(addresses ?? '').trim().split(/[\s,]+/), of = (p: RegExp) => unique(all.map(x => p.exec(x)?.[1]))
  return { teams: of(/\/team\/(\d+)/), folders: of(/\/(?:project|folder)\/(\d+)/), files: of(/figma\.com\/(?:file|design|board|slides|buzz|site|make)\/([\w-]{10,})/) }
}
const signIn = (web: Web, token: string) => web.sign(/^api\.figma\.com$/, { 'x-figma-token': token.trim() })

export const figma = reader<Cursor>({
  // the contents of files may be asked for ten times a minute, and by people who can only view them twenty times a month
  id: 'figma', name: 'Figma', about: 'Files of your teams: their names, texts and comments, and pictures of their frames', home: 'https://www.figma.com', colour: '#a259ff', version: 1, pause: 3000,
  key: {
    steps: [
      'Open the page below, or in Figma click your picture and open “Settings”, “Security”. Under “Personal access tokens” press “Generate new token”.', 'Name it Crowler, and tick to read: current user, file content, file metadata, comments and folders. Press “Generate token” and paste it here.',
      'Then open your team in Figma, copy the address of that page, and paste it here too. You can add more teams, folders or single files, with a space between. Figma does not tell Crowler by itself which ones you have.',
    ],
    link: 'https://www.figma.com/settings', label: 'Token', address: 'https://www.figma.com/files/team/1234/Boats', called: 'Teams, folders or files',
  },
  async who(web, key, { address }) {
    if (!Object.values(named(address)).flat().length) throw new Error('This is not the address of a team, a folder or a file. One looks like https://www.figma.com/files/team/1234/Boats.')
    signIn(web, key)
    const me = await web.json<{ id: string; handle: string } | null>(`${API}/v1/me`, { allow: [403] })
    return me && { name: `${me.handle} on Figma`, me: me.id }
  },

  async read(w) {
    const p = named(w.account.with.address), now = Date.now(), c: Cursor = w.cursor ?? { wait: 0, ask: [], daily: 0, whole: 0 }, weekly = now - c.whole > WEEK, daily = weekly || now - c.daily > DAY
    signIn(w.web, w.key)
    // Figma answers a key that has ended with 403, not 401
    if (!await w.web.json(`${API}/v1/me`, { allow: [403] })) throw new SignedOut()
    const { files, complete } = await listed(w, p)
    if (w.stopped) return 'part'

    // each file by its name and its small picture first: that is little to ask for
    const had = await w.known(files.map(f => f.key)), todo: File[] = []
    for (const f of files) {
      const version = had.get(f.key)
      if (version !== f.last_modified) todo.push(f)
      if (version) await w.same(f.key)
      else await hand(w, { ...bones(f), version: 'name only', parts: [{ text: f.name }, ...(f.thumbnail_url ? [{ picture: `${f.key}/small.png` }] : [])], at: { [`${f.key}/small.png`]: f.thumbnail_url ?? '' } })
      if (w.stopped) return 'part'
    }
    // a comment does not count as a change of its file
    const here = new Map(files.map(f => [f.key, f]))
    c.ask = unique([...files.filter(f => weekly || (daily && time(f.last_modified)! > now - 60 * DAY) || !had.has(f.key)).map(f => f.key), ...c.ask]).filter(k => here.has(k))
    await w.same(...(await w.known(files.map(f => `comments:${f.key}`))).keys())
    Object.assign(c, daily ? { daily: now } : {}, weekly ? { whole: now } : {})
    await w.keep(c)

    if (now > c.wait) try {
      while (c.ask.length) {
        if (w.stopped) return 'part'
        await comments(w, here.get(c.ask[0]!)!)
        c.ask.shift()
        await w.keep(c)
      }
      for (const [n, f] of todo.entries()) {
        if (w.stopped) return 'part'
        w.progress(n, todo.length)
        await contents(w, f)
      }
    } catch (e) {
      if (!(e instanceof Later)) throw e
      c.wait = now + DAY / 2
      w.warn('Figma lets this account read only a few files at a time. Crowler goes on with them later.')
      await w.keep(c)
    }
    return complete && !w.stopped ? 'whole' : 'part'
  },
})

/** All files in the teams and folders the user named, the last changed first. */
async function listed(w: W, p: ReturnType<typeof named>): Promise<{ files: File[]; complete: boolean }> {
  const files = new Map<string, File>(), todo: (Folder & { where: string[] })[] = [], seen = new Set<string>()
  let complete = true
  for (const id of p.teams) complete = await part(w, 'A team', async () => {
    const t = await w.web.json<{ name: string; folders: Folder[] }>(`${API}/v2/teams/${id}/folders`)
    todo.push(...t.folders.map(f => ({ ...f, where: [t.name] })))
  }) && complete
  todo.push(...p.folders.map(id => ({ id, name: '', where: [] })))
  for (let f = todo.shift(); f && !w.stopped; f = todo.shift()) {
    const { id, name, where } = f
    if (seen.has(id)) continue
    seen.add(id)
    complete = await part(w, name || 'A folder', async () => {
      const a = await w.web.json<{ name: string; files: Omit<File, 'where'>[] }>(`${API}/v2/folders/${id}/files`), here = [...where, a.name || name]
      for (const x of a.files) if (w.wanted(...here, x.name) && time(x.last_modified)! >= w.since) files.set(x.key, { ...x, where: here })
      todo.push(...(await w.web.json<{ folders: Folder[] }>(`${API}/v2/folders/${id}/folders`)).folders.map(x => ({ ...x, where: here })))
    }) && complete
  }
  for (const key of p.files) if (!files.has(key)) complete = await part(w, 'A file', async () => {
    const { file: x } = await w.web.json<{ file: { name: string; folder_name?: string; last_touched_at: string; thumbnail_url?: string } }>(`${API}/v1/files/${key}/meta`)
    if (w.wanted(x.folder_name ?? '', x.name)) files.set(key, { key, name: x.name, last_modified: x.last_touched_at, where: unique([x.folder_name]), ...(x.thumbnail_url ? { thumbnail_url: x.thumbnail_url } : {}) })
  }) && complete
  return { files: [...files.values()].sort((a, b) => b.last_modified.localeCompare(a.last_modified)), complete }
}

const bones = (f: File): Draft => ({ id: f.key, kind: 'document', title: f.name, url: `https://www.figma.com/file/${f.key}`, place: f.where.join(' / ') || 'Figma', modified: time(f.last_modified), version: f.last_modified })

async function comments(w: W, f: File): Promise<void> {
  const a = await w.web.json<{ comments: Said[] } | null>(`${API}/v1/files/${f.key}/comments`, { allow: [400, 403, 404] }), id = `comments:${f.key}`
  const all = (a?.comments ?? []).filter(s => s.message.trim()).sort((x, y) => x.created_at.localeCompare(y.created_at))
  if (!a) return
  if (!all.length) return (await w.known([id])).size ? w.gone(id) : undefined
  await hand(w, {
    id, kind: 'message', title: `Comments on ${f.name}`, url: `https://www.figma.com/file/${f.key}?comments-enabled=1`, place: [...f.where, f.name].join(' / '), author: all[0]!.user.handle, people: unique(all.map(s => s.user.handle)), created: time(all[0]!.created_at), modified: time(all.at(-1)!.created_at),
    parts: all.map(s => ({ text: `${s.user.handle}: ${s.message.trim()}`, place: day(s.created_at) })), extra: { messages: all.length, open: all.filter(s => !s.parent_id && !s.resolved_at).length },
  })
}

/** The texts of a file by page, and pictures of its first frames. */
async function contents(w: W, f: File): Promise<void> {
  let doc: Node
  try { doc = (await w.web.json<{ document: Node }>(`${API}/v1/files/${f.key}`)).document } catch (e) {
    if (!(e instanceof Refused || e instanceof TooLarge)) throw e
    // it stays known by its name until it changes
    w.warn(`The contents of a file (${f.name}) could not be read.`)
    await hand(w, { ...bones(f), parts: [{ text: f.name }] })
    return
  }
  const pages = (doc.children ?? []).filter(p => p.visible !== false).map(p => ({ name: p.name, frames: (p.children ?? []).filter(x => x.visible !== false) }))
  const drawn = pages.flatMap(p => p.frames.filter(x => /^(FRAME|SECTION|COMPONENT|COMPONENT_SET|INSTANCE|GROUP)$/.test(x.type) && (x.absoluteBoundingBox?.width ?? 0) >= 100).slice(0, OF_A_PAGE).map(x => ({ ...x, page: p.name }))).slice(0, PICTURES)
  const at: Record<string, string> = {}, wide = Math.max(0, ...drawn.map(x => x.absoluteBoundingBox!.width))
  for (const l of some(drawn, PICTURES)) {
    const a = await w.web.json<{ images: Record<string, string | null> } | null>(`${API}/v1/images/${f.key}?${new URLSearchParams({ ids: l.map(x => x.id).join(','), format: 'jpg', scale: `${Math.max(0.1, Math.min(1, 1600 / wide)).toFixed(2)}` })}`, { allow: [400, 404] })
    for (const [id, url] of Object.entries(a?.images ?? {})) if (url) at[nameOf(f, id)] = url
  }
  const parts: Piece[] = []
  for (const p of pages) {
    const text = p.frames.map(x => { const all = unique(texts(x)); return all.length ? (x.characters === undefined ? [x.name, ...all].join('\n') : all.join('\n')) : '' }).filter(Boolean).join('\n\n')
    if (text) parts.push({ text: text.slice(0, 100_000), place: p.name })
    for (const x of drawn) if (x.page === p.name && at[nameOf(f, x.id)]) parts.push({ picture: nameOf(f, x.id), text: x.name, place: p.name })
  }
  await hand(w, { ...bones(f), parts: parts.length ? parts : [{ text: f.name }], at, extra: { pages: pages.length } })
}
const nameOf = (f: File, id: string) => `${f.key}/${id.replace(/[^\w-]/g, '-')}.jpg`
/** Everything written in a frame and what is in it: texts, notes and shapes with words. */
const texts = (n: Node): string[] => (n.visible === false ? [] : [...(n.characters?.trim() ? [n.characters.trim()] : []), ...(n.children ?? []).flatMap(texts)])
