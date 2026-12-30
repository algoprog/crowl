import { type ReactNode, useCallback, useEffect, useRef, useState } from 'react'
import type { Guest, Kind, Source, Told } from '@shared/types'
import { Kept, api, app, config, get, post, set, status, trouble, useTold } from '../lib/app'
import { KINDS, ago, bytes, many, named, readying, toCome } from '../lib/say'
import { Icon } from '../parts/bits'
import { Eyes, Glyph } from '../parts/glyphs'
import { Bar, Choose, Count, Field, Group, Pick, Row, Some, Sure, Toggle, Words } from './fields'

// ---- every source, kept fresh while a page looks at them

const all = new Kept<Source[] | null>(null)
let asked = 0
export function look(): void {
  const mine = ++asked
  get<Source[]>('/v1/sources').then(s => { if (mine === asked) all.set(s) }, () => {})
}
let soon: ReturnType<typeof setTimeout> | undefined
const heard = (t: Told) => { if (t.what === 'status' || t.what === 'settings') { clearTimeout(soon); soon = setTimeout(look, 150) } }
export function useSources(): Source[] | null {
  const s = all.use(), reading = s?.some(x => x.reading) ?? false
  useEffect(look, [])
  useTold(heard)
  useEffect(() => { if (!reading) return; const t = setInterval(look, 1000); return () => clearInterval(t) }, [reading])
  return s
}

/** Switches a source on or off, wherever its switch is kept. */
export function turn(s: Source, on: boolean): void {
  const c = config.now
  if (!c) return
  const own = s.id.slice(s.id.indexOf(':') + 1)
  if (s.sort === 'files') void set({ files: { on } })
  else if (s.sort === 'browser') void set({ browsers: { on: on ? [...c.browsers.on, s.id] : c.browsers.on.filter(b => b !== s.id) } })
  else if (s.sort === 'site') void set({ sites: c.sites.map(x => (x.id === own ? { ...x, on } : x)) })
  else if (s.sort === 'account') void set({ accounts: c.accounts.map(x => (x.id === own ? { ...x, on } : x)) })
  else if (s.sort === 'topic') void set({ naget: { topics: c.naget.topics.map(x => (x.id === own ? { ...x, on } : x)) } })
  else if (s.sort === 'private') void set({ naget: { private: c.naget.private.map(x => (x.name === own ? { ...x, on } : x)) } })
  else void set({ apps: { [s.id]: { on } } })
}
export const again = (id: string) => void api('PATCH', `/v1/source/${encodeURIComponent(id)}`, { do: 'read' }).then(look, trouble)
export const halt = (id: string) => void api('PATCH', `/v1/source/${encodeURIComponent(id)}`, { do: 'stop' }).then(look, trouble)
export const forget = (id: string) => api('DELETE', `/v1/source/${encodeURIComponent(id)}`).then(look, trouble)

/** How a source stands, in one line. `well`: what is said while all is well with it. */
export function Stands({ s, well }: { s: Source; well?: ReactNode }) {
  if (s.on && s.access.state === 'needs') return <span className="wait"><Glyph of="lock" size={13} /> Waits for {s.access.what}</span>
  if (s.sort === 'own') return <>{many(s.items, 'item')}, handed in by another program</>
  if (s.reading) return <span className="busy">{s.sort === 'topic' ? 'Fetching' : s.sort === 'private' ? 'Syncing' : 'Reading'}{s.done > 0 && (s.all > s.done ? `, ${s.done.toLocaleString()} of ${s.all.toLocaleString()}` : `, ${s.done.toLocaleString()} so far`)}{s.all > 0 && s.all > s.done && <Bar part={s.done / s.all} />}</span>
  if (s.on && s.error) return <span className="bad"><Glyph of="warn" size={13} /> {s.error}</span>
  if (s.on && s.read_at && s.sort === 'private') return <>{well ?? <>{s.items ? many(s.items, 'item') : 'Nothing'} from your other computers</>}, synced {ago(s.read_at)}</>
  if (s.on && s.read_at && s.sort === 'topic') return <>{many(s.items, 'page')}, fetched {ago(s.read_at)}</>
  if (s.on && s.read_at) return <>{many(s.items, 'item')}, looked at {ago(s.read_at)}</>
  if (s.on) return <>{s.items ? many(s.items, 'item') : 'Waits for its turn'}</>
  if (s.items) return <>{many(s.items, 'item')} kept, but not searched</>
  return <>{s.about}</>
}

/** Takes out for good what was put here by its name. Of an account or a website the app then forgets the sign-in as well. */
async function out(s: Source): Promise<void> {
  const c = config.now, own = s.id.slice(s.id.indexOf(':') + 1)
  if (!c) return
  if (s.sort === 'topic' || s.sort === 'private') { await api('DELETE', `/v1/${s.sort}/${encodeURIComponent(own)}`).then(look, trouble); return }
  await set(s.sort === 'site' ? { sites: c.sites.filter(x => x.id !== own) } : { accounts: c.accounts.filter(x => x.id !== own) })
  await forget(s.id)
}

/** A source with its switch; what else can be set for it opens under it. */
export function SourceRow({ s, children, name, about, letter, well, fresh = false }: { s: Source; children?: ReactNode; name?: string; about?: boolean; letter?: [string, string] | undefined; well?: ReactNode; /** It was made just now, and is shown unfolded. */ fresh?: boolean }) {
  const [open, setOpen] = useState(fresh), byName = ['site', 'account', 'topic', 'private'].includes(s.sort)
  // (beside it on the page is the collection itself, which has the same name)
  const called = s.sort === 'private' ? `the private collection ${s.name}` : name ?? s.name
  const more = children !== undefined || s.on || s.items > 0
  return (
    <Row
      name={name ?? s.name} dim={!s.on}
      face={s.sort === 'private' ? <Drawn of="lock" /> : <Icon source={s.id} kind={FACE[s.sort] ?? 'app'} size={30} letter={letter} />}
      hint={<>{about && s.on ? <>{s.about}<br /></> : null}<Stands s={s} well={well} /></>}
      under={open && (
        <>
          {children}
          {s.warnings.length > 0 && <details className="warns"><summary>{many(s.skipped, 'item')} could not be read</summary><ul>{s.warnings.slice(0, 40).map((w, i) => <li key={i}>{w}</li>)}</ul></details>}
          <div className="does">
            {s.on && s.sort !== 'own' && (s.sort !== 'topic' || s.reading) && s.access.state === 'ready' && (s.reading ? <button type="button" className="btn quiet" onClick={() => halt(s.id)}>{s.sort === 'topic' || s.sort === 'private' ? 'Stop' : 'Stop reading'}</button> : <button type="button" className="btn quiet" onClick={() => again(s.id)}><Glyph of="again" size={14} />{s.sort === 'private' ? 'Sync now' : 'Look again now'}</button>)}
            {byName ? <Sure ask={`Take out ${s.items ? `it and ${many(s.items, 'item')}` : 'this one'}?`} run={() => void out(s)}>Take out of Crowler</Sure>
              : s.items > 0 && <Sure ask={`Take out ${many(s.items, 'item')}?`} run={() => { if (s.on && s.sort !== 'own') turn(s, false); void forget(s.id) }}>{s.on && s.sort !== 'own' ? 'Switch off and take out of Crowler' : 'Take out of Crowler'}</Sure>}
          </div>
        </>
      )}
    >
      {more && <button type="button" className={`more ${open ? 'on' : ''}`} aria-expanded={open} aria-label={`More about ${called}`} onClick={() => setOpen(!open)}><Glyph of="down" size={16} /></button>}
      {s.sort !== 'own' && <Toggle on={s.on} set={on => { turn(s, on); if (on) setOpen(false) }} label={`Search ${called}`} />}
    </Row>
  )
}
export const Drawn = ({ of }: { of: Glyph }) => <span className="face drawn" style={{ width: 30, height: 30 }}><Glyph of={of} size={18} /></span>
const FACE: Partial<Record<Source['sort'], Kind>> = { files: 'folder', browser: 'page', session: 'session', site: 'page', account: 'contact', topic: 'bookmark' }

// ---- what macOS keeps from other programs

/** The one permission most of the Mac's own apps need, asked for once and for all. */
export function Allow({ of }: { of: Source[] }) {
  const need = of.filter(s => s.access.state === 'needs')
  const a = need[0]?.access
  if (a?.state !== 'needs') return null
  const wanted = need.filter(s => s.on)
  return (
    <div className={`allow ${wanted.length ? 'now' : ''}`}>
      <Glyph of="lock" size={20} />
      <div>
        <b>{wanted.length ? `${list(wanted.map(s => s.name))} ${wanted.length === 1 ? 'waits' : 'wait'} for your permission` : `Some of these need your permission: ${a.what}`}</b>
        <p>{a.how}</p>
        <div className="does">
          {a.settings && <button type="button" className={`btn ${wanted.length ? 'p' : ''}`} onClick={() => void app.systemSettings(a.settings!)}>Open System Settings</button>}
          <button type="button" className="btn quiet" onClick={() => void app.relaunch()}>Start Crowler again</button>
        </div>
      </div>
    </div>
  )
}
export const list = (of: string[]) => (of.length < 2 ? of.join('') : of.length > 4 ? `${of.slice(0, 3).join(', ')} and ${of.length - 3} more` : `${of.slice(0, -1).join(', ')} and ${of.at(-1)}`)

// ---- other apps that search with Crowler

/** Nothing is shown before the first one does. The window is told when an app comes, not what each of them does. */
function Guests() {
  const [all, setAll] = useState<Guest[]>([]), some = all.length > 0
  const look = useCallback(() => void get<Guest[]>('/v1/apps').then(setAll, () => {}), [])
  useEffect(look, [look])
  useTold(useCallback((t: Told) => { if (t.what === 'status') look() }, [look]))
  useEffect(() => { if (!some) return; const t = setInterval(look, 3000); return () => clearInterval(t) }, [some, look])
  if (!some) return null
  const turn = (g: Guest, on: boolean) => void api('PATCH', `/v1/apps/${encodeURIComponent(g.id)}`, { on }).then(look, trouble)
  return (
    <Group title="Apps that search with Crowler" hint="They have Crowler search their own things. They do not see yours, and theirs are not among your results. Switching one off deletes what Crowler keeps for it.">
      {all.map(g => (
        <Row
          key={g.id} name={g.name} dim={!g.on} face={<span className="face drawn" style={{ width: 30, height: 30 }}><Glyph of="app" size={18} /></span>}
          hint={g.on ? `${many(g.items, 'item')}${g.items ? `, ${bytes(g.size)}` : ''}, ${g.learning ? 'still learning them' : `used ${ago(g.used)}`}` : 'Not let in'}
        >
          <Toggle on={g.on} set={on => turn(g, on)} label={`Let ${g.name} search with Crowler`} />
        </Row>
      ))}
    </Group>
  )
}

// ---- all of them

export function Overview({ go }: { go: (part: string) => void }) {
  const s = useSources(), st = status.use()
  const on = s?.filter(x => x.on || x.items > 0) ?? []
  const off = s?.filter(x => !x.on && !x.items && x.access.state !== 'absent' && x.sort !== 'files' && x.id !== 'downloads') ?? []
  const wait = st ? toCome(st) : '', part = st?.model
  const now = !st || !part ? ''
    : st.hold === 'paused' ? 'Paused. What is there can be searched, nothing new comes in.'
    : st.reading ? 'Reading what is new.'
    : part.state === 'missing' ? `${part.download.error ? `Crowler is not quite ready: ${part.download.error} It tries again by itself.` : `${readying(st)}.`} Search by words works already.`
    : part.state === 'failed' ? `${part.error} Search by words works.`
    : wait ? `${wait}${st.hold === 'battery' ? ', once the computer is plugged in' : ''}. Search by words works already.`
    : 'All up to date.'
  return (
    <>
      <div className="tell">
        <Eyes size={58} look={st?.reading ? 0.7 : 0} />
        <div>
          <h2>{!st ? 'One moment' : st.items ? many(st.items, 'item') : 'Nothing to search yet'}</h2>
          <p>{now}</p>
        </div>
        {st?.hold === 'paused' ? <button type="button" className="btn p" onClick={() => void post('/v1/pause', { minutes: 0 })}><Glyph of="play" size={15} />Go on</button> : <button type="button" className="btn quiet" onClick={() => void post('/v1/pause', { minutes: 60 })}><Glyph of="pause" size={15} />Pause for an hour</button>}
      </div>
      <Allow of={on.filter(x => x.on)} />
      {on.length > 0 && <Group title="Switched on">{on.map(x => <SourceRow key={x.id} s={x} />)}</Group>}
      <Group title="Add more">
        {([['files', 'folder', 'Folders', 'Documents, pictures, code: anything on this computer or a disk that is plugged in'], ['apps', 'app', 'Apps', off.filter(x => x.sort === 'app' || x.sort === 'session').length ? `Found here: ${list(off.filter(x => x.sort === 'app' || x.sort === 'session').map(x => x.name))}` : 'Messages, mail, notes, calendar, AI sessions'], ['browsers', 'page', 'Browsers', 'History, bookmarks, and the pages behind them'], ['accounts', 'contact', 'Online accounts', 'Slack, Teams, Gmail, GitHub, Notion and others'], ['sites', 'bookmark', 'Websites', 'Any site you name, read page by page and kept fresh'], ['collections', 'stack', 'Collections', 'Things that belong together, to search in them alone']] as const).map(([to, glyph, name, hint]) => (
          <button type="button" key={to} className="set go" onClick={() => go(to)}><span className="face drawn" style={{ width: 30, height: 30 }}><Glyph of={glyph} size={18} /></span><span className="what"><b>{name}</b><small>{hint}</small></span><Glyph of="right" size={16} /></button>
        ))}
      </Group>
      <Guests />
    </>
  )
}

// ---- files

/** Folders and files the user names, chosen in a window or dropped here. */
export function Places({ now, set: put, none }: { now: string[]; set: (all: string[]) => void; none: string }) {
  const [over, setOver] = useState(false)
  return (
    <div className={`drop ${over ? 'over' : ''}`} onDragOver={e => { e.preventDefault(); setOver(true) }} onDragLeave={() => setOver(false)} onDrop={e => { e.preventDefault(); setOver(false); put(both(now, [...e.dataTransfer.files].map(x => window.crowler.pathOf(x)).filter(Boolean))) }}>
      {now.map(p => <Row key={p} name={named(p)} hint={p === '~' ? 'All folders in it but what is left out below: programs’ own files, caches, hidden files' : p} face={<span className="face drawn" style={{ width: 26, height: 26 }}><Glyph of={/\.zip$/i.test(p) ? 'file' : 'folder'} size={16} /></span>}><button type="button" className="icbtn" aria-label={`Take out ${p}`} title="Take out" onClick={() => put(now.filter(x => x !== p))}><Glyph of="close" size={15} /></button></Row>)}
      {!now.length && <p className="none">{none}</p>}
    </div>
  )
}
export const both = (a: string[], b: string[]) => [...new Set([...a, ...b])]
/** What a folder is called. "~" is all of the user's own. */
/** Adds folders to those that are read, or all of the user's own at once. */
export function AddFolders({ now, set: put }: { now: string[]; set: (all: string[]) => void }) {
  return (
    <span className="ctl">
      {!now.includes('~') && <button type="button" className="btn" title="Everything of yours on this computer. Code, logs and the like are found by their words, which takes little time and room" onClick={() => put([...now.filter(f => !f.startsWith('~')), '~'])}><Glyph of="folder" size={14} />My whole home folder</button>}
      <button type="button" className="btn" onClick={() => void app.folders().then(more => { if (more.length) put(both(now, more)) })}><Glyph of="plus" size={14} />Add a folder</button>
    </span>
  )
}

export function Files() {
  const c = config.use(), s = useSources()?.find(x => x.id === 'files')
  if (!c) return null
  const f = c.files
  const folders = (folders: string[]) => void set({ files: { folders } })
  const ix = c.indexing
  return (
    <>
      {s && <Group><SourceRow s={s} /></Group>}
      <Group title="Folders" end={<AddFolders now={f.folders} set={folders} />} hint="Everything in them, in all folders below too. You can also drop folders here.">
        <Places now={f.folders} set={folders} none="No folder yet. Add one, or drop it here." />
      </Group>
      <Group title="What is read">
        <Row name="Kinds of files" under={<Some label="Kinds of files" now={f.kinds as Kind[]} set={kinds => void set({ files: { kinds } })} of={(['document', 'sheet', 'slides', 'code', 'image', 'video', 'audio', 'mail', 'file'] as const).map(k => [k, KINDS[k][1]] as const)} />} />
        <Row name="Programs" hint="So that you can open an app by typing its name"><Toggle on={f.apps} set={apps => void set({ files: { apps } })} label="Programs" /></Row>
        <Row name="Words in pictures and scans" hint="Screenshots, photos of letters, scanned documents, also those in messages and notes. Read on this computer"><Toggle on={ix.read_pictures} set={read_pictures => void set({ indexing: { read_pictures } })} label="Words in pictures and scans" /></Row>
        <Row name="Key moments of videos" hint="Finds a video by a scene in it. At most this many of each; 0 for none"><Count now={ix.video_pictures} set={video_pictures => void set({ indexing: { video_pictures: Math.round(video_pictures) } })} label="Key moments of videos" max={100} unit="pictures" /></Row>
        <Row name="Look at pages as pictures" hint="Finds drawings, charts and forms by what they look like">
          <Pick label="Look at pages as pictures" now={ix.pages_as_pictures} set={pages_as_pictures => void set({ indexing: { pages_as_pictures } })} of={[['none', 'Never'], ['auto', 'Where it helps'], ['all', 'Every page']]} />
        </Row>
      </Group>
      <Group title="Left out">
        <Row name="Files and folders" hint={<>By name. A <code>*</code> stands for anything: <code>*.tmp</code></>} under={<Words now={f.skip} set={skip => void set({ files: { skip } })} label="Files and folders left out" hint="node_modules, *.tmp" />} />
        <Row name="What can be made again" hint={<>What <code>.gitignore</code> names in code projects, caches, and packages installed for Python</>}><Toggle on={f.gitignore} set={gitignore => void set({ files: { gitignore } })} label="Leave out what can be made again" /></Row>
        <Row name="Hidden files" hint="Those whose name begins with a dot"><Toggle on={!f.hidden} set={v => void set({ files: { hidden: !v } })} label="Leave out hidden files" /></Row>
        <Row name="Large files" hint="Found by name only from this size on"><Count now={f.most_mb} set={most_mb => void set({ files: { most_mb } })} label="Large files" min={1} unit="MB" /></Row>
      </Group>
    </>
  )
}

// ---- apps

const SHELVES: [string, string[]][] = [
  ['Messages', ['messages', 'whatsapp']],
  ['Mail', ['apple-mail', 'outlook', 'thunderbird']],
  ['Notes and tasks', ['apple-notes', 'apple-reminders', 'apple-stickies', 'windows-sticky-notes', 'obsidian', 'logseq', 'joplin', 'bear', 'day-one', 'things', 'omnifocus']],
  ['Calendar and people', ['apple-calendar', 'apple-contacts']],
  ['Pictures and recordings', ['apple-photos', 'apple-voice-memos']],
  ['Reading and learning', ['apple-books', 'apple-podcasts', 'netnewswire', 'kobo', 'calibre', 'zotero', 'anki']],
  ['Code', ['vscode-projects', 'jetbrains-projects', 'shell-history']],
]
/** These know where their data is and take no other folder. */
const SETTLED = new Set(['downloads', 'messages', 'whatsapp', 'apple-notes', 'apple-mail', 'thunderbird', 'outlook', 'claude-code', 'codex', 'hydor', 'cursor', 'opencode', 'zed', 'gemini-cli', 'copilot-chat', 'continue', 'lm-studio', 'logseq', 'vscode-projects', 'jetbrains-projects', 'shell-history'])
const BACK: [string, string][] = [['0', 'Everything'], ['30', 'The last month'], ['90', 'The last 3 months'], ['365', 'The last year'], ['730', 'The last 2 years'], ['1825', 'The last 5 years']]
export const Back = ({ now, set: put, all: whole = true }: { now: number; set: (d: number) => void; all?: boolean }) => <Choose label="How far back" now={String(now)} set={v => put(Number(v))} of={[...(whole ? BACK : BACK.slice(1)), ...(BACK.some(b => b[0] === String(now)) ? [] : [[String(now), `The last ${now} days`] as [string, string]])]} />

function AppMore({ s }: { s: Source }) {
  const c = config.use()
  const a = c?.apps[s.id] ?? { on: false, days: 0, skip: [], with: {} }
  const put = (p: object) => void set({ apps: { [s.id]: p } })
  return (
    <>
      {(s.on || s.items > 0) && s.id !== 'downloads' && <p className="about">{s.about}</p>}
      {!SETTLED.has(s.id) && (
        <Row name="Another folder" hint="Only when its data is not in the usual place">
          <Field label="Folder" now={String(a.with.folder ?? '')} set={v => put({ with: { folder: v || null } })} hint="The usual one" wide />
          <button type="button" className="btn quiet" onClick={() => void app.folders().then(f => { if (f[0]) put({ with: { folder: f[0] } }) })}>Choose…</button>
        </Row>
      )}
      <Row name="How far back"><Back now={a.days} set={days => put({ days })} /></Row>
      {s.id === 'hydor' && <Row name="All sessions Hydor lists" hint="Also those of your own Claude Code and Codex accounts, which come in through these two already"><Toggle on={a.with.all === true} set={v => put({ with: { all: v } })} label="All sessions Hydor lists" /></Row>}
      <Row name="Left out" hint={s.id === 'downloads' ? 'Services, parts of one or chats, by name: “Netflix”, “Google mail”' : s.sort === 'session' ? 'Projects, by name' : 'Chats, folders or accounts, by name'} under={<Words now={a.skip} set={skip => put({ skip })} label={`Left out of ${s.name}`} hint="Work*" />} />
    </>
  )
}

/** How to ask for one's own data, in the words of each service, and the page where. */
const ASKING: [string, string, string?][] = [
  ['Apple', 'Request a copy of your data: notes, photos, mail, calendars, contacts', 'https://privacy.apple.com'],
  ['ChatGPT', 'Settings, Data controls, Export data. The link you get works for 24 hours'],
  ['Claude', 'Settings, Privacy, Export data. The link you get works for 24 hours'],
  ['Day One', 'File, Export, JSON'],
  ['Discord', 'Settings, Data & Privacy, Request all of my data. It can take 30 days'],
  ['Evernote', 'Select a notebook, then Export, as ENEX'],
  ['Facebook, Instagram', 'Accounts Center, Your information and permissions, Export your information. Choose JSON and all time'],
  ['Goodreads', 'My Books, Import and export, Export library'],
  ['Google', 'Keep, Chat, YouTube, searches, Gemini, places, photos. For My Activity choose JSON', 'https://takeout.google.com'],
  ['Letterboxd', 'Settings, Data, Export your data'],
  ['LinkedIn', 'Settings, Data privacy, Get a copy of your data. Choose the larger archive'],
  ['Netflix', 'Request what you watched, or Download all below your viewing activity', 'https://www.netflix.com/account/getmyinfo'],
  ['Notion', 'Settings, Export all workspace content, as Markdown & CSV'],
  ['Reddit', 'Posts, comments, messages and what you saved', 'https://www.reddit.com/settings/data-request'],
  ['Slack', 'Only an admin can: workspace settings, Import/Export Data, Export'],
  ['Spotify', 'Choose Extended streaming history to have everything', 'https://www.spotify.com/account/privacy'],
  ['Telegram', 'In Telegram Desktop: Settings, Advanced, Export Telegram data. Choose JSON'],
  ['WhatsApp', 'On the phone: the menu of a chat, Export chat'],
  ['X', 'Settings, Your account, Download an archive of your data'],
]

/** What services hand out when asked for one's own data. Some of them let no program in, so this is the way. */
function Downloads({ s, wanted }: { s: Source; /** Another page sent the user here. */ wanted: boolean }) {
  const c = config.use(), box = useRef<HTMLDivElement>(null)
  useEffect(() => { if (wanted) box.current?.closest('.page')?.scrollTo(0, box.current.offsetTop) }, [wanted])
  if (!c) return null
  const named = c.apps.downloads?.with.folder
  const now = Array.isArray(named) ? named.map(String) : String(named ?? '').split('\n').map(x => x.trim()).filter(Boolean)
  // the first one switches it on, and with the last one gone there is nothing to look at
  const put = (folder: string[]) => void set({ apps: { downloads: { with: { folder }, ...(folder.length && !now.length ? { on: true } : folder.length ? {} : { on: false }) } } })
  const add = (more: string[]) => { if (more.length) put(both(now, more)) }
  return (
    <div ref={box}>
      <Group
        title="Downloaded data" hint="Many services give you a copy of your own data when you ask, also those that let no program in. Add what you get, as it is: Crowler finds out by itself what it holds."
        end={<span className="ctl"><button type="button" className="btn" onClick={() => void app.folders().then(add)}><Glyph of="plus" size={14} />Add a folder</button><button type="button" className="btn" onClick={() => void app.archives().then(add)}><Glyph of="plus" size={14} />Add .zip files</button></span>}
      >
        {(now.length > 0 || s.items > 0) && <SourceRow s={s}><AppMore s={s} /></SourceRow>}
        <Places now={now} set={put} none="Nothing yet. Add a folder or .zip files, or drop them here." />
        <details className="fold ways">
          <summary>How to ask for your data</summary>
          <dl>{ASKING.map(([name, how, at]) => <div key={name}><dt>{name}</dt><dd>{how}{at && <> <button type="button" className="link" onClick={() => void app.openAddress(at)}>Open the page</button></>}</dd></div>)}</dl>
        </details>
      </Group>
    </div>
  )
}

export function Apps({ place }: { place: string | undefined }) {
  const s = useSources()?.filter(x => x.sort === 'app' || x.sort === 'session')
  if (!s) return null
  const loads = s.find(x => x.id === 'downloads'), of = s.filter(x => x !== loads)
  const here = of.filter(x => x.access.state !== 'absent' || x.items > 0), gone = of.filter(x => !here.includes(x))
  const known = new Set(SHELVES.flatMap(x => x[1]))
  const shelves: [string, Source[]][] = [
    ...SHELVES.map(([n, ids]): [string, Source[]] => [n, ids.map(i => here.find(x => x.id === i)).filter(x => x !== undefined)]),
    ['More', here.filter(x => x.sort === 'app' && !known.has(x.id))],
  ]
  shelves.splice(6, 0, ['AI sessions', here.filter(x => x.sort === 'session')])
  return (
    <>
      <Allow of={here} />
      {shelves.filter(x => x[1].length).map(([n, of]) => (
        <Group key={n} title={n} end={of.length > 2 && of.some(x => !x.on) ? <button type="button" className="link" onClick={() => void set({ apps: Object.fromEntries(of.map(x => [x.id, { on: true }])) })}>Switch all on</button> : undefined}>
          {of.map(x => <SourceRow key={x.id} s={x}><AppMore s={x} /></SourceRow>)}
        </Group>
      ))}
      {loads && <Downloads s={loads} wanted={place === 'downloads'} />}
      {gone.length > 0 && <Group title="Not on this computer" hint={`Crowler can read these too, once they are here: ${gone.map(x => x.name).join(', ')}. For any other app you can write a small recipe: see “Recipes” in the guide.`} />}
    </>
  )
}

// ---- browsers

export function Browsers() {
  const c = config.use(), s = useSources()?.filter(x => x.sort === 'browser')
  if (!c || !s) return null
  const b = c.browsers, here = s.filter(x => x.access.state !== 'absent' || x.items > 0)
  const put = (p: Partial<typeof b>) => void set({ browsers: p })
  return (
    <>
      <Allow of={here.filter(x => x.on)} />
      <Group title="Browsers on this computer" hint="All profiles are read. Pages from private windows are not: browsers do not keep them.">
        {here.map(x => <SourceRow key={x.id} s={x} />)}
        {!here.length && <p className="none">No browser that Crowler can read was found.</p>}
      </Group>
      <Group title="What is read">
        <Row name="Pages you visited"><Toggle on={b.history} set={history => put({ history })} label="Pages you visited" /></Row>
        <Row name="Bookmarks"><Toggle on={b.bookmarks} set={bookmarks => put({ bookmarks })} label="Bookmarks" /></Row>
        <Row name="How far back"><Back now={b.days} set={days => put({ days })} all={false} /></Row>
        <Row name="Read what is on the pages" hint="Crowler opens them again as a visitor who is not signed in, so that you find them by any word or picture in them">
          <Choose label="Read what is on the pages" now={b.read_pages} set={read_pages => put({ read_pages })} of={[['none', 'No, only titles'], ['bookmarks', 'Those you bookmarked'], ['often', 'Also those you visit often']]} />
        </Row>
        <Row name="Sites left out" hint={<>By name. <code>bank.example</code> also covers <code>www.bank.example</code></>} under={<Words now={b.skip} set={skip => put({ skip })} label="Sites left out" hint="bank.example" />} />
      </Group>
    </>
  )
}
