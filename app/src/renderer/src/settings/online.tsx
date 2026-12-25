import { Fragment, useEffect, useState } from 'react'
import type { Service, Site, Source, Typed } from '@shared/types'
import { app, config, get, post, set, status, trouble, wrong } from '../lib/app'
import { ago, bytes, many } from '../lib/say'
import { Icon } from '../parts/bits'
import { Bar, Choose, Count, Field, Group, Pick, Row, Sure, Toggle, Words } from './fields'
import { Back, SourceRow, look, useSources } from './sources'

const OFTEN: [string, string][] = [['5', 'Every 5 minutes'], ['15', 'Every 15 minutes'], ['30', 'Every half hour'], ['60', 'Every hour'], ['240', 'Every 4 hours'], ['1440', 'Once a day']]

// ---- online accounts

/** The services as people look for them. What is in none of these comes last. */
const SORTS: [string, string[]][] = [
  ['Chat', ['slack', 'teams', 'teams-personal', 'mattermost', 'zulip']],
  ['Mail and calendar', ['gmail', 'outlook', 'outlook-personal', 'icloud', 'yahoo', 'fastmail', 'mail', 'calendar']],
  ['Notes, documents and tasks', ['notion', 'notion-window', 'atlassian', 'linear', 'trello', 'asana', 'todoist', 'clickup', 'airtable', 'coda', 'figma', 'outline', 'bookstack']],
  ['Code', ['github', 'gitlab', 'gitea']],
  ['Talks with an AI', ['chatgpt', 'claude', 'perplexity']],
  ['Reading and posts', ['reddit', 'bluesky', 'mastodon', 'raindrop', 'readwise', 'miniflux', 'karakeep', 'linkding']],
  ['Files and pictures', ['nextcloud', 'paperless', 'immich']],
]

export function Accounts({ go }: { go: (part: string) => void }) {
  const c = config.use(), s = useSources()
  const [services, setServices] = useState<Service[]>([])
  /** The one whose fields, or whose warning, are shown. */
  const [typing, setTyping] = useState<Service | null>(null)
  const [busy, setBusy] = useState(''), [find, setFind] = useState('')
  useEffect(() => { app.services().then(setServices, trouble) }, [])
  if (!c || !s) return null
  const mine = s.filter(x => x.sort === 'account')
  const add = async (v: Service, sure = false) => {
    setTyping(null)
    if (v.fields.length || (v.forbids && !sure)) { setTyping(typing?.id === v.id ? null : v); return }
    setBusy(v.id)
    try { await app.signIn(v.id); look() } catch (e) { trouble(e) } finally { setBusy('') }
  }
  const shown = services.filter(v => `${v.name} ${v.about}`.toLowerCase().includes(find.trim().toLowerCase()))
  const of = (ids: string[]) => ids.flatMap(id => shown.find(v => v.id === id) ?? [])
  const sorts: [string, Service[]][] = [...SORTS.map(([name, ids]): [string, Service[]] => [name, of(ids)]), ['Others', shown.filter(v => !SORTS.some(s => s[1].includes(v.id)))]]
  const tile = (v: Service) => (
    <button type="button" key={v.id} title={v.about} className={typing?.id === v.id ? 'on' : ''} aria-expanded={v.fields.length || v.forbids ? typing?.id === v.id : undefined} disabled={busy !== ''} onClick={() => void add(v)}>
      <Icon source={`service:${v.id}`} kind="contact" size={26} letter={[v.name[0]!, v.colour]} />
      <span><b>{v.name}</b>{busy === v.id && <small>Waiting for you to sign in…</small>}</span>
    </button>
  )
  return (
    <>
      {mine.length > 0 && <Group title="Your accounts">{mine.map(x => <AccountRow key={x.id} s={x} of={services.find(v => x.id.startsWith(`${v.id}:`))} />)}</Group>}
      <Group
        title={mine.length ? 'Add another' : 'Add an account'} end={services.length > 12 ? <input className="txt" aria-label="Find a service" placeholder="Find a service" value={find} onChange={e => setFind(e.target.value)} /> : undefined}
        hint="You sign in once, on the service’s own page or with a key you make for Crowl. Crowl then reads what this account can see, at a gentle pace, and keeps it on this computer. It never sends, changes or deletes anything."
      >
        <div className="tiles">
          {sorts.map(([name, all]) => all.length > 0 && <Fragment key={name}><h4>{name}</h4>{all.map(tile)}</Fragment>)}
          {!shown.length && <p className="none">{services.length ? 'Not among them. Discord, LinkedIn, Instagram, Telegram and others come in as a download: see “Downloaded data” under Apps. Under Websites you can add any site, also one you sign in to.' : 'No services yet.'}</p>}
        </div>
        {typing && (typing.forbids ? (
          <div className="form">
            <p>The terms of {typing.name} let no program read an account, as far as we can tell not even your own. When it notices, it could end the sign-in or close the account.</p>
            <p>The safe way is to download your data there, and to add the download under Apps, “Downloaded data”.</p>
            <button type="button" className="btn p" onClick={() => go('apps/downloads')}>Use a download</button>
            <button type="button" className="btn quiet" onClick={() => void add(typing, true)}>Sign in anyway</button>
          </div>
        ) : <Connect key={typing.id} of={typing} about={typing.about} done={() => { setTyping(null); look() }} />)}
      </Group>
      <p className="hint foot">Is it an account of your work or school? Check that you may read it with other programs: some do not allow it.</p>
    </>
  )
}

function AccountRow({ s, of }: { s: Source; of: Service | undefined }) {
  const c = config.use(), id = s.id.slice(s.id.indexOf(':') + 1), a = c?.accounts.find(x => x.id === id)
  const [again, setAgain] = useState(false)
  if (!c || !a) return null
  const put = (p: Partial<typeof a>) => void set({ accounts: c.accounts.map(x => (x.id === id ? { ...x, ...p } : x)) })
  return (
    <SourceRow s={s} letter={of && [of.name[0]!, of.colour]}>
      <Row name="Name"><Field label="Name" now={a.name} set={name => put({ name })} /></Row>
      <Row name="How often"><Choose label="How often" now={String(a.every_minutes)} set={v => put({ every_minutes: Number(v) })} of={OFTEN} /></Row>
      <Row name="How far back"><Back now={a.days} set={days => put({ days })} /></Row>
      <Row name="Only these" hint="Channels, folders or projects, by name. Empty: all of them" under={<Words now={a.keep} set={keep => put({ keep })} label="Only these" hint="All" />} />
      <Row name="Left out" under={<Words now={a.skip} set={skip => put({ skip })} label="Left out" hint="random, spam*" />} />
      <Row name="Sign-in" hint={s.error.includes('sign-in') || s.error.includes('password') ? 'It has ended.' : undefined}>
        <button type="button" className="btn quiet" onClick={() => { if (of?.fields.length) setAgain(!again); else void app.signIn(a.service, a.id).then(look, trouble) }}>Sign in again</button>
      </Row>
      {again && of && <Connect of={of} id={a.id} done={() => { setAgain(false); look() }} />}
    </SourceRow>
  )
}

/** What the user types to connect a service: a key, or an address and a password, with how to get them. */
function Connect({ of, id, about, done }: { of: Service; id?: string; about?: string; done: () => void }) {
  const [typed, setTyped] = useState<Typed>({})
  const [state, setState] = useState<{ busy?: boolean; bad?: string }>({})
  const go = async () => {
    setState({ busy: true })
    try { await app.connect(of.id, typed, id); done() } catch (e) { setState({ bad: wrong(e) }) }
  }
  return (
    <form className="form" onSubmit={e => { e.preventDefault(); void go() }}>
      {about && <p><b>{of.name}</b>: {about}.</p>}
      {of.steps && <ol>{of.steps.map((x, i) => <li key={i}>{x}</li>)}</ol>}
      {of.link && <button type="button" className="btn quiet" onClick={() => void app.openAddress(of.link!)}>Open that page</button>}
      {of.fields.map((f, i) => (
        <label key={f.id}>{f.label}
          <input className="txt" type={f.hidden ? 'password' : 'text'} autoFocus={i === 0} autoComplete="off" spellCheck={false} placeholder={f.hint} value={typed[f.id] ?? ''} onChange={e => { setTyped({ ...typed, [f.id]: e.target.value }); setState({}) }} />
        </label>
      ))}
      {state.bad && <p className="bad" role="alert">{state.bad}</p>}
      <button type="submit" className="btn p" disabled={state.busy || of.fields.some(f => !f.optional && !typed[f.id]?.trim())}>{state.busy ? 'Trying…' : 'Connect'}</button>
      <small>It is kept in this computer’s own keychain, and only ever sent to {of.name === 'Other mail' ? 'your mail server' : 'the service itself'}.</small>
    </form>
  )
}

// ---- websites

/** The address of a website, from what was typed. A word alone is none, unless a port comes with it. */
const addressOf = (s: string): URL | null => {
  const whole = /^https?:\/\//i.test(s), u = URL.parse(whole ? s : `https://${s}`)
  if (!u || (!whole && !u.port && !/\.|:|^localhost$/.test(u.hostname))) return null
  // what stands at home or at work seldom has a secure line
  if (!whole && /^([^.]+|[\d.]+|.*\.(local|internal|home\.arpa))$/.test(u.hostname)) u.protocol = 'http:'
  return u
}

export function Sites() {
  const c = config.use(), s = useSources()?.filter(x => x.sort === 'site')
  const [at, setAt] = useState(''), [bad, setBad] = useState('')
  if (!c || !s) return null
  const add = () => {
    const u = addressOf(at.trim())
    if (!u) { setBad('This is not an address of a website.'); return }
    const host = u.hostname.replace(/^www\./, ''), base = host.replace(/[^a-z0-9]+/gi, '-').replace(/^-|-$/g, '').toLowerCase()
    let id = base
    for (let n = 2; c.sites.some(x => x.id === id); n++) id = `${base}-${n}`
    setAt('')
    setBad('')
    // what is left out here has its value from the engine
    void set({ sites: [...c.sites, { id, name: u.pathname.length > 1 ? `${host}${u.pathname.replace(/\/$/, '')}` : host, start: [u.href] } as Site] }).then(look)
  }
  return (
    <>
      <Group title="Read a website" hint="Crowl starts at this address, follows its links, and keeps the words and pictures of each page. It comes back to see what changed.">
        <form className="add" onSubmit={e => { e.preventDefault(); add() }}>
          <input className="txt wide" aria-label="Address of a website" placeholder="docs.example.com/guide" value={at} onChange={e => { setAt(e.target.value); setBad('') }} spellCheck={false} />
          <button type="submit" className="btn p" disabled={!at.trim()}>Add</button>
          {bad && <p className="bad">{bad}</p>}
        </form>
      </Group>
      {s.length > 0 && <Group title="Websites">{s.map(x => <SiteRow key={x.id} s={x} />)}</Group>}
      {s.length > 0 && <Obscura />}
    </>
  )
}

/** A small browser the user may fetch. Without it Crowl opens such pages in a window of its own. */
function Obscura() {
  const o = status.use()?.obscura
  if (!o) return null
  const d = o.download, to = (what: string) => void post('/v1/obscura', { do: what }).catch(trouble)
  return (
    <Group title="Pages that build themselves" hint="Some pages are empty until their own code has run. Crowl opens those out of sight, in a window of its own. With Obscura, a small browser made for this, that takes less than half the memory. It is never given a sign-in.">
      <Row
        name="Obscura"
        hint={d.running ? `Downloading, ${bytes(d.done)} of ${bytes(d.all || o.size)}` : d.error ? <span className="bad">{d.error}</span> : <>{o.here ? `Here, version ${o.version}` : `A download of ${bytes(o.size)}, free and open (Apache-2.0)`}. <button type="button" className="link" onClick={() => void app.openAddress('https://github.com/h4ckf0r0day/obscura')}>What is it?</button></>}
        under={d.running && <Bar part={d.done / Math.max(1, d.all)} />}
      >
        {d.running ? <button type="button" className="btn quiet" onClick={() => to('stop')}>Stop</button> : o.here ? <Sure ask="Remove it?" run={() => to('remove')}>Remove</Sure> : <button type="button" className="btn" onClick={() => to('fetch')}>{d.error ? 'Try again' : 'Download'}</button>}
      </Row>
    </Group>
  )
}

interface Stand { kept: number; waiting: number; signed_out: boolean; wait_until: number | null; failed: { address: string; reason: string; kept: boolean }[]; changed: { address: string; title: string; at: number; times: number }[]; left_out: [string, number][] }

function SiteRow({ s }: { s: Source }) {
  const c = config.use(), id = s.id.slice(4), w = c?.sites.find(x => x.id === id)
  if (!c || !w) return null
  const put = (p: Partial<Site>) => void set({ sites: c.sites.map(x => (x.id === id ? { ...x, ...p } : x)) })
  const sign = () => void app.signSite(w.start[0] ?? '').then(p => { if (p) put({ signed_in: p }) }, trouble)
  return (
    <SourceRow s={s}>
      <Row name="Name"><Field label="Name" now={w.name} set={name => put({ name })} /></Row>
      <Row name="Starts at" under={<Words now={w.start} set={start => put({ start })} label="Start addresses" hint="https://" />} />
      <Row name="Keeps to" hint={<>Empty: the whole site. <code>*</code> stands for anything: <code>https://docs.example.com/guide/*</code></>} under={<Words now={w.keep} set={keep => put({ keep })} label="Pages to keep to" hint="The whole site" />} />
      <Row name="Leaves out" under={<Words now={w.skip} set={skip => put({ skip })} label="Pages left out" hint="*/changelog/*" />} />
      <Row name="At most"><Count label="Most pages" now={w.pages} set={pages => put({ pages })} min={1} max={1_000_000} unit="pages" /><Count label="Links away from the start" now={w.depth} set={depth => put({ depth })} max={100} unit="links from the start" /></Row>
      <Row name="Comes back" hint="Pages that change often are looked at more often">
        <Choose label="How often" now={String(w.every_hours)} set={v => put({ every_hours: Number(v) })} of={[['1', 'Every hour'], ['6', 'Every 6 hours'], ['24', 'Every day'], ['168', 'Every week'], ['720', 'Every month']]} />
      </Row>
      <Row name="Pictures in the pages" hint="So that you find a page by what is shown in it"><Toggle on={w.pictures} set={pictures => put({ pictures })} label="Pictures in the pages" /></Row>
      <Row name="A picture of each page" hint="Finds pages by how they look. Takes more time and room"><Toggle on={w.screenshots} set={screenshots => put({ screenshots })} label="A picture of each page" /></Row>
      <Row name="Pages that build themselves" hint="Some pages are empty until their own code runs"><Pick label="Run the page’s code" now={w.javascript} set={javascript => put({ javascript })} of={[['never', 'Never'], ['auto', 'When empty'], ['always', 'Always']]} /></Row>
      <Row name="Sign-in" hint={w.signed_in ? 'Read as you see it when you are signed in' : 'Read as a visitor sees it'}>
        <button type="button" className="btn quiet" onClick={sign}>{w.signed_in ? 'Sign in again' : 'Sign in…'}</button>
        {w.signed_in && <button type="button" className="btn quiet" onClick={() => put({ signed_in: '' })}>Read as a visitor</button>}
      </Row>
      <Row name="Pace" hint="Quicker is heavier for the site"><Pick label="Pace" now={w.pause_ms >= 1000 ? 'slow' : w.pause_ms >= 200 ? 'normal' : 'quick'} set={v => put(v === 'slow' ? { pause_ms: 1500, at_once: 1 } : v === 'normal' ? { pause_ms: 250, at_once: 4 } : { pause_ms: 50, at_once: 8 })} of={[['slow', 'Slow'], ['normal', 'Normal'], ['quick', 'Quick']]} /></Row>
      <Row name="Mind the site’s rules for robots" hint="Switch it off only for a site of your own"><Toggle on={w.robots} set={robots => put({ robots })} label="Mind robots.txt" /></Row>
      <SiteStands id={id} read={s.read_at} />
    </SourceRow>
  )
}

function SiteStands({ id, read }: { id: string; read: number | null }) {
  const [s, setS] = useState<Stand | null>(null)
  useEffect(() => { get<Stand>(`/v1/site/${encodeURIComponent(id)}`).then(setS, () => {}) }, [id, read])
  if (!s || !(s.kept || s.failed.length)) return null
  const out = s.left_out.filter(x => x[1] > 0)
  return (
    <div className="stands">
      <p>{many(s.kept, 'page')} kept{s.waiting > 0 && `, ${s.waiting.toLocaleString()} still to read`}{out.length > 0 && `, ${out.reduce((n, x) => n + x[1], 0).toLocaleString()} left out`}.</p>
      {s.changed.length > 0 && <details><summary>Changed lately</summary><ul>{s.changed.slice(0, 12).map(x => <li key={x.address}><button type="button" className="link" onClick={() => void app.openAddress(x.address)}>{x.title || x.address}</button> {ago(x.at)}</li>)}</ul></details>}
      {s.failed.length > 0 && <details><summary>{many(s.failed.length, 'page')} could not be read</summary><ul>{s.failed.slice(0, 30).map(x => <li key={x.address}>{x.address}: {x.reason}{x.kept ? ' (an earlier version is kept)' : ''}</li>)}</ul></details>}
      {out.length > 0 && <details><summary>Why pages were left out</summary><ul>{out.map(([why, n]) => <li key={why}>{why}: {n.toLocaleString()}</li>)}</ul></details>}
    </div>
  )
}
