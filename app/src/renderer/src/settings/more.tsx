import { useEffect, useMemo, useState } from 'react'
import type { Action, Config, Kind, Status, WebSearch } from '@shared/types'
import { app, config, get, post, set, status, trouble } from '../lib/app'
import { GROUPS, KINDS, bytes, many } from '../lib/say'
import { Glyph } from '../parts/glyphs'
import { Choose, Count, Each, Field, Group, Keys, Pick, Row, Some, Sure, Toggle, Words } from './fields'

// ---- own actions and searches

export function Own() {
  const c = config.use()
  if (!c) return null
  const acts = c.actions, webs = c.web_searches
  const act = (i: number, p: Partial<Action>) => void set({ actions: acts.map((x, k) => (k === i ? { ...x, ...p } : x)) })
  const web = (i: number, p: Partial<WebSearch>) => void set({ web_searches: webs.map((x, k) => (k === i ? { ...x, ...p } : x)) })
  return (
    <>
      <Group title="Search the web from Crowler" end={<button type="button" className="btn" onClick={() => void set({ web_searches: [...webs, { key: '', name: '', url: '' }] })}><Glyph of="plus" size={14} />Add</button>} hint={<>Type the short word first: <code>w lisbon</code> looks up Lisbon where you say. <code>{'{q}'}</code> stands for your words.</>}>
        {webs.map((x, i) => (
          <div className="cat" key={i}>
            <Field label="Short word" now={x.key} set={key => web(i, { key: key.replace(/\s/g, '') })} hint="w" />
            <Field label="Name" now={x.name} set={name => web(i, { name })} hint="Wikipedia" />
            <Field label="Address" now={x.url} set={url => web(i, { url })} hint="https://en.wikipedia.org/w/index.php?search={q}" wide mono />
            <button type="button" className="icbtn" aria-label={`Take out ${x.name}`} onClick={() => void set({ web_searches: webs.filter((_, k) => k !== i) })}><Glyph of="close" size={14} /></button>
          </div>
        ))}
        {!webs.length && <div className="does pad"><button type="button" className="btn quiet" onClick={() => void set({ web_searches: [{ key: 'w', name: 'Wikipedia', url: 'https://en.wikipedia.org/w/index.php?search={q}' }, { key: 'm', name: 'Maps', url: 'https://www.openstreetmap.org/search?query={q}' }, { key: 'd', name: 'DuckDuckGo', url: 'https://duckduckgo.com/?q={q}' }] })}>Start with Wikipedia, maps and DuckDuckGo</button></div>}
      </Group>
      <Group title="Your own actions" end={<button type="button" className="btn" onClick={() => void set({ actions: [...acts, { name: 'New action', kinds: [], run: [], open: '', key: '' }] })}><Glyph of="plus" size={14} />Add</button>} hint={<>They show in the menu of each result. Say what to run or open, with <code>{'{path}'}</code>, <code>{'{url}'}</code>, <code>{'{title}'}</code> or <code>{'{text}'}</code> in it.</>}>
        {acts.map((x, i) => (
          <div className="act" key={i}>
            <Row name={<Field label="Name" now={x.name} set={name => act(i, { name })} hint="Name" />}><Keys label={x.name} now={x.key} plain="" set={key => act(i, { key })} /><button type="button" className="icbtn" aria-label={`Take out ${x.name}`} onClick={() => void set({ actions: acts.filter((_, k) => k !== i) })}><Glyph of="close" size={14} /></button></Row>
            <Row name="Runs" hint="A program and what it is given, one on each line"><Field label="Runs" now={x.run.join('\n')} set={v => act(i, { run: v.split('\n').filter(s => s.trim()) })} hint={'/usr/local/bin/code\n{path}'} lines={3} wide mono /></Row>
            <Row name="Or opens"><Field label="Opens" now={x.open} set={open => act(i, { open })} hint="things:///add?title={title}" wide mono /></Row>
            <Row name="For" under={<Some label="Kinds" now={x.kinds} set={kinds => act(i, { kinds })} of={(Object.keys(KINDS) as Kind[]).map(k => [k, KINDS[k][1]] as const)} />} />
          </div>
        ))}
        {!acts.length && <p className="none">None yet. An example: open a folder in your editor.</p>}
      </Group>
    </>
  )
}

// ---- the index itself

/** What can also be found by what it is about, with the kinds each stands for. */
const LEARN: Record<string, string[]> = {
  Documents: ['document'], Presentations: ['slides'], Spreadsheets: ['sheet'], Pictures: ['image'], Emails: ['mail'], Messages: ['message'], Notes: ['note'],
  'Web pages': ['page', 'bookmark'], Posts: ['post'], 'AI sessions': ['session'], 'Calendar, tasks and people': ['event', 'task', 'contact'], 'Recordings and videos': ['audio', 'video'],
  Code: ['code'], 'Logs and data': ['data'],
}

/** Learning takes the longest of all, so the user can say what is worth it. */
function Learned({ c, s }: { c: Config; s: Status }) {
  const learn = c.indexing.learn, left = s.passages - s.learned - s.waiting.vectors
  return (
    <Group title="Found by what it is about" hint="Everything is found by its words. What is lit here is also found by what it is about, and pictures by what they show. Crowler has to learn that from each of them, which takes far longer than reading. So code, logs and tables of data are left to their words at first.">
      <Row
        name="Learn these" hint={s.learned > 0 && <>{s.learned.toLocaleString()} of {many(s.passages, 'passage')} learned{s.waiting.vectors > 0 && <>, {s.waiting.vectors.toLocaleString()} to come</>}{left > 0 && <>, {left.toLocaleString()} left to their words</>}</>}
        under={<Each label="Learn these" of={Object.keys(LEARN)} on={n => LEARN[n]!.every(k => learn[k] !== false)} turn={(n, on) => void set({ indexing: { learn: Object.fromEntries(LEARN[n]!.map(k => [k, on])) } })} />}
      />
    </Group>
  )
}

export function Storage() {
  const c = config.use(), s = status.use()
  const [busy, setBusy] = useState(false)
  if (!c || !s) return null
  const parts = [['Texts', s.size.texts, 'var(--p1)'], ['Words', s.size.words, 'var(--p2)'], ['Meaning', s.size.vectors, 'var(--p3)'], ['Pictures', s.size.pictures, 'var(--p4)']] as const
  const all = parts.reduce((n, p) => n + p[1], 0) || 1
  const kinds = (Object.entries(s.kinds) as [Kind, number][]).sort((a, b) => b[1] - a[1])
  const ix = c.indexing
  return (
    <>
      <Group title="Room on the disk" hint={`${many(s.items, 'item')} in ${many(s.passages, 'passage')}: ${bytes(all)}. Your files themselves stay where they are.`}>
        <div className="room">
          <div className="stack">{parts.filter(p => p[1] > 0).map(([n, v, col]) => <i key={n} style={{ flexGrow: v, background: col }} title={`${n}: ${bytes(v)}`} />)}</div>
          <ul>{parts.map(([n, v, col]) => <li key={n}><i style={{ background: col }} />{n} <b>{bytes(v)}</b></li>)}</ul>
        </div>
        <Row name="Tidy up now" hint="Crowler does this by itself every few hours, while you are away"><button type="button" className="btn quiet" disabled={busy} onClick={() => { setBusy(true); void post('/v1/tidy').catch(trouble).finally(() => setBusy(false)) }}>{busy ? 'Tidying…' : 'Tidy up'}</button></Row>
        <Row name="Where it is"><button type="button" className="btn quiet" onClick={() => void app.showData()}>Show the folder</button></Row>
      </Group>
      {kinds.length > 0 && <Group title="What is in it"><ul className="kinds">{kinds.map(([k, n]) => <li key={k}><Glyph of={k} size={16} />{KINDS[k][1]} <b>{n.toLocaleString()}</b></li>)}</ul></Group>}
      <Learned c={c} s={s} />
      <Group title="While it works">
        <Row name="Speed" hint="How much of the computer it may take for reading and learning"><Pick label="Speed" now={ix.speed} set={speed => void set({ indexing: { speed } })} of={[['gentle', 'Gentle'], ['normal', 'Normal'], ['fast', 'Fast']]} /></Row>
        <Row name="Wait while on battery" hint="Searching works as always"><Toggle on={ix.pause_on_battery} set={pause_on_battery => void set({ indexing: { pause_on_battery } })} label="Wait while on battery" /></Row>
      </Group>
      <Group title="Privacy" hint="Everything Crowler knows is in one folder on this computer. It sends nothing about you or your things anywhere. The only exceptions are the ones you set up yourself: a language model on a server, and the websites and accounts it reads for you. What its search needs is downloaded once, and new versions of Crowler are fetched from github.com. Neither says anything about you.">
        <Row name="Forget what I opened and picked" hint="Results are then ordered as on the first day"><Sure ask="Forget all of it?" run={() => void post('/v1/forget-use').catch(trouble)}>Forget</Sure></Row>
      </Group>
    </>
  )
}

// ---- every setting there is

type Told = [name: string, type: string, about: string]
interface Explained { groups: [string, string, Told[]][]; plain: Config }
const PART: Record<string, string> = { look: 'Look and keys', ranking: 'Order of results', indexing: 'Reading', files: 'Files', browsers: 'Browsers', llm: 'Language model', labels: 'Categories and keywords', ask: 'Answers', assistants: 'AI assistants', grep: 'Finding lines in files', updates: 'New versions' }
const spoken = (s: string) => s.replace(/_/g, ' ').replace(/^./, c => c.toUpperCase())
const at = (o: unknown, path: string): unknown => path.split('.').reduce<unknown>((v, k) => (v as Record<string, unknown> | undefined)?.[k], o)
const patch = (path: string, v: unknown) => path.split('.').reduceRight<unknown>((inner, k) => ({ [k]: inner }), v)

export function Everything() {
  const c = config.use()
  const [e, setE] = useState<Explained | null>(null), [find, setFind] = useState(''), [mine, setMine] = useState(false)
  useEffect(() => { get<Explained>('/v1/settings/explained').then(setE, trouble) }, [])
  const all = useMemo(() => {
    if (!e) return []
    const by = new Map(e.groups.map(g => [g[0], g]))
    const out: { part: string; path: string; type: string; about: string }[] = []
    const walk = (of: string, before: string) => { for (const [name, type, about] of by.get(of)?.[2] ?? []) { const path = before ? `${before}.${name}` : name; if (by.has(type)) walk(type, path); else out.push({ part: before, path, type, about: about.replace(/\s+/g, ' ').trim() }) } }
    walk('Config', '')
    // how it searches by meaning is Crowler's own matter
    return out.filter(s => !s.path.startsWith('meaning.'))
  }, [e])
  if (!c || !e) return null
  const words = find.toLowerCase().split(/\s+/).filter(Boolean)
  const changed = (p: string) => JSON.stringify(at(c, p)) !== JSON.stringify(at(e.plain, p))
  const shown = all.filter(s => words.every(w => `${PART[s.part] ?? s.part} ${s.path} ${spoken(s.path)} ${s.about}`.toLowerCase().includes(w)) && (!mine || changed(s.path)))
  const parts = [...new Set(shown.map(s => s.part))]
  return (
    <>
      <div className="allhead">
        <div className="find"><Glyph of="search" size={16} /><input autoFocus aria-label="Find a setting" placeholder={`Find one of ${all.length} settings`} value={find} spellCheck={false} onChange={x => setFind(x.target.value)} /></div>
        <button type="button" className={`btn quiet ${mine ? 'on' : ''}`} aria-pressed={mine} onClick={() => setMine(!mine)}>Changed by me</button>
        <button type="button" className="btn quiet" onClick={() => void app.openSettingsFile()}><Glyph of="open" size={14} />Open settings.json</button>
      </div>
      {parts.map(p => (
        <Group key={p} title={PART[p] ?? (p ? spoken(p) : 'Lists')}>
          {shown.filter(s => s.part === p).map(s => (
            <Row key={s.path} name={spoken(s.path.split('.').at(-1)!)} hint={<><code>{s.path}</code>{s.about && <> {s.about}</>}</>}>
              {changed(s.path) && <button type="button" className="undo" title="Put the usual value back" aria-label="Put the usual value back" onClick={() => void set(patch(s.path, null) as never)}><Glyph of="again" size={14} /></button>}
              <Any label={s.path} type={s.type} about={s.about} now={at(c, s.path)} set={v => void set(patch(s.path, v) as never)} />
            </Row>
          ))}
        </Group>
      ))}
      {!shown.length && <p className="none">No setting fits.</p>}
    </>
  )
}

/** A control for any setting, by its type. */
function Any({ type, about, now, set: put, label }: { type: string; about: string; now: unknown; set: (v: unknown) => void; label: string }) {
  if (type === 'bool') return <Toggle on={now === true} set={put} label={label} />
  if (/^[fiu](8|16|32|64|size)$|^usize$/.test(type)) return <Count now={Number(now)} set={v => put(type.startsWith('f') ? v : Math.round(v))} label={label} />
  if (type === 'String') {
    // what may stand there is named in quotes in its explanation
    const of = [...about.matchAll(/"([\w-]+)"/g)].map(m => m[1]!)
    return of.length > 1 && of.includes(String(now)) ? <Choose label={label} now={String(now)} set={put} of={of.map(v => [v, v] as const)} /> : <Field label={label} now={String(now)} set={put} wide />
  }
  if (type === 'Vec<String>') return <Words now={now as string[]} set={put} label={label} hint={label === 'look.tabs' ? Object.keys(GROUPS).join(', ') : 'None'} />
  return <Json now={now} set={put} label={label} />
}
function Json({ now, set: put, label }: { now: unknown; set: (v: unknown) => void; label: string }) {
  const [bad, setBad] = useState('')
  return <span className="json">{bad && <small className="bad">{bad}</small>}<Field label={label} now={JSON.stringify(now, null, 1).replace(/\n\s*/g, ' ')} set={s => { try { put(JSON.parse(s)); setBad('') } catch { setBad('This is not valid JSON') } }} lines={2} wide mono /></span>
}
