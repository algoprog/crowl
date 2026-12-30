import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'
import type { Bit, Chunk, Cited, Hit, Item, Whole } from '@shared/types'
import { config, get } from '../lib/app'
import { above, pathOf } from '../lib/collections'
import { pieces } from '../lib/md'
import { KINDS, about, bytes, day, long, many, moment, pageOf, tidy, used, where, why } from '../lib/say'
import { Face, Guard, Icon, Marked, dragged, markWords } from '../parts/bits'
import { Glyph } from '../parts/glyphs'
import { Known } from './Known'
import { useWhole } from './find'

type Shown = (Hit | Cited) & { ord?: number }

/** What an item looks like, turned to the place where something was found. */
export function Preview({ hit, words, small, bits, children }: { hit: Shown; words: string[]; small?: boolean; /** The sentences in it that answer what was typed, once they are known. */ bits?: Bit[] | undefined; children?: ReactNode }) {
  // the sentence that was clicked: a new one each time, so that a second click goes there again
  const [turned, setTurned] = useState<{ item: number; bit: Bit; to: Bit } | null>(null)
  const at = turned && turned.item === hit.item.id && bits?.includes(turned.bit) ? turned : null
  const now = at ? { ...hit, ord: at.bit.ord, place: at.bit.place } as Shown : hit
  const w = useWhole(now, now.ord ?? 0)
  const i = w?.item ?? hit.item
  return (
    <div className={`prev ${small ? 'small' : ''}`}>
      {bits && bits.length > 0 && w && <Guard of={i.id} none={null}><Answers w={w} bits={bits} at={at?.bit ?? null} go={bit => setTurned({ item: hit.item.id, bit, to: { ...bit } })} /></Guard>}
      <Guard of={i.id} none={<div className="view empty"><Glyph of="warn" size={30} /><span>This cannot be shown here.</span></div>}><Body key={i.id} hit={now} w={w} words={words} small={small} said={{ bits: bits ?? NO_BITS, at: at?.bit ?? null, to: at?.to ?? null }} /></Guard>
      {!small && <Facts hit={hit} i={i} />}
      {children}
    </div>
  )
}

/** The sentences that answer what was typed. A click shows where one stands. */
function Answers({ w, bits, at, go }: { w: Whole; bits: Bit[]; at: Bit | null; go: (b: Bit) => void }) {
  // what is short is read at once: there they are marked, and need no list
  if (w.chunks.filter(c => c.text).length < 2 && !(Number(w.item.extra.pages) > 1)) return null
  return (
    <section className="answers" aria-label="What answers this">
      <h4><Glyph of="quote" size={14} />What answers this<small>picked by Naget</small></h4>
      {bits.map((b, k) => <button type="button" key={k} aria-pressed={b === at} title="Show where it stands" onClick={() => go(b)}><span>{tidy(b.text)}</span>{b.place && <small>{b.place}</small>}</button>)}
    </section>
  )
}

/** The sentences that answer, the one that was clicked, and what changes with each click. */
interface Said { bits: Bit[]; at: Bit | null; to: Bit | null }
const NO_BITS: Bit[] = []
/** One of them, as it is looked for in the text. */
interface Run { text: string; now: boolean }
const runsOf = (said: Said, ord: number): Run[] => said.bits.filter(b => b.ord === ord).flatMap(b => tidy(b.text).split(/\n| … /).map(s => ({ text: s.trim(), now: b === said.at })).filter(r => r.text.length > 2))
/** Parts a text where these begin and end, however its lines are broken. */
export function parted(text: string, runs: Run[]): [string, Run | null][] {
  const found: [number, number, Run][] = []
  for (const r of runs) {
    const m = new RegExp(r.text.split(/\s+/).map(w => w.replace(/[\\^$.*+?()[\]{}|]/g, '\\$&')).join('\\s+')).exec(text)
    if (m) found.push([m.index, m.index + m[0].length, r])
  }
  const out: [string, Run | null][] = []
  let done = 0
  for (const [from, to, r] of found.sort((a, b) => a[0] - b[0])) {
    if (from < done) continue
    if (from > done) out.push([text.slice(done, from), null])
    out.push([text.slice(from, to), r])
    done = to
  }
  if (done < text.length || !out.length) out.push([text.slice(done), null])
  return out
}
/** A text with the words that were found, and the sentences that answer. */
function Told({ text, words, runs = [] }: { text: string; words: string[]; runs?: Run[] | undefined }) {
  if (!runs.length) return <Marked p={markWords(text, words)} />
  return <>{parted(text, runs).map(([s, r], k) => (r ? <span key={k} className={`told ${r.now ? 'now' : ''}`}><Marked p={markWords(s, words)} /></span> : <Marked key={k} p={markWords(s, words)} />))}</>
}

function Facts({ hit, i }: { hit: Shown; i: Item }) {
  const reasons = 'why' in hit ? hit.why.map(why) : []
  const has = (k: string) => i.extra[k]
  const more = [
    has('width') && has('height') ? `${String(has('width'))} × ${String(has('height'))}` : '',
    typeof has('length') === 'string' ? String(has('length')) : typeof has('duration') === 'number' ? long(has('duration') as number) : '',
    typeof has('camera') === 'string' ? String(has('camera')) : '',
    i.size > 0 && i.kind !== 'message' ? bytes(i.size) : '',
  ].filter(Boolean).join(' · ')
  const at = i.created ?? i.modified
  // those it is in, by the names on the way there; the ones above say no more
  const all = config.use()?.collections ?? [], some = ('collections' in hit && hit.collections) || []
  const its = some.filter(id => !some.some(x => above(all, x).some(c => c.id === id))).map(id => pathOf(all, id)).filter(Boolean)
  const changed = i.modified && (!i.created || i.modified - i.created > 86_400_000)
  return (
    <dl className="meta">
      <dt>Where</dt><dd title={i.open}>{where(i, hit.source_name)}{'also' in hit && hit.also.length > 0 && <span className="also"> and {many(hit.also.length, 'other place')}</span>}</dd>
      <dt>{i.kind === 'event' ? 'When' : i.kind === 'message' || i.kind === 'mail' ? 'Sent' : changed ? 'Changed' : 'Added'}</dt>
      <dd>{i.kind === 'event' || i.kind === 'message' || i.kind === 'mail' ? (at ? moment(at) : '') : day((changed ? i.modified : at) ?? i.added)}{more && <span className="more"> · {more}</span>}</dd>
      {its.length > 0 && <><dt>In</dt><dd>{its.join(', ')}</dd></>}
      <dt>Used</dt><dd title={reasons.length ? `Found because ${reasons.join(', ')}` : undefined}>{used(i)}</dd>
      <dt>About</dt><dd title={i.summary || undefined}>{about(i)}</dd>
    </dl>
  )
}

function Body({ hit, w, words, small, said }: { hit: Shown; w: Whole | null; words: string[]; small?: boolean | undefined; said: Said }) {
  const i = w?.item ?? hit.item
  const [noPage, setNoPage] = useState(false)
  if (i.kind === 'image') return <Picture i={i} most={1400} />
  if (i.kind === 'video') return w ? <Film w={w} hit={hit} strip={!small} /> : <div className="view" />
  if (i.kind === 'app' || i.kind === 'folder' || i.kind === 'file' && w && !w.chunks.some(c => c.text)) return <Plain i={i} hit={hit} />
  if (/\.(pdf|djvu?|tiff?)$/i.test(i.open) && !noPage) return <Page i={i} start={pageOf(hit.place as string) ?? 1} words={words} none={() => setNoPage(true)} />
  if (!w) return <div className="view" />
  if (i.kind === 'message') return <Chat w={w} ord={hit.ord ?? 0} words={words} said={said} />
  if (i.kind === 'session') return <Chat w={w} ord={hit.ord ?? 0} words={words} said={said} wide />
  if (i.kind === 'contact' || i.kind === 'event' || i.kind === 'task') return <Card w={w} words={words} />
  if (i.kind === 'sheet') return <Sheet w={w} ord={hit.ord ?? 0} words={words} said={said} />
  return <Text w={w} ord={hit.ord ?? 0} words={words} said={said} />
}

function Picture({ i, most, none }: { i: Item; most: number; none?: ReactNode }) {
  const [bad, setBad] = useState(false)
  if (bad) return <>{none ?? <div className="view empty"><Glyph of="image" size={30} /><span>This picture cannot be shown.</span></div>}</>
  return <div className="view flat"><img src={`/v1/item/${i.id}/picture?most=${most}`} alt={i.title} onError={() => setBad(true)} {...dragged(i)} /></div>
}

/** What a film shows at its key moments, from the one that was found on. */
function Film({ w, hit, strip }: { w: Whole; hit: Shown; strip: boolean }) {
  const { item: i } = w
  const all = useMemo(() => w.chunks.filter(c => c.picture), [w])
  // the words on a slide come after its picture
  const found = all.findIndex(c => c.id === hit.chunk), start = found >= 0 ? found : Math.max(0, all.findLastIndex(c => c.ord <= (hit.ord ?? 0)))
  const [n, setN] = useState(start)
  const [bad, setBad] = useState(false)
  const row = useRef<HTMLDivElement>(null)
  useEffect(() => { setN(start) }, [start])
  useEffect(() => { row.current?.children[n]?.scrollIntoView({ inline: 'center', block: 'nearest' }) }, [n])
  const now = all[n]
  if (!now || bad) return <Plain i={i} hit={hit} />
  const time = (c: Chunk) => c.place.replace(/^at /, ''), shape = Number(i.extra.width) / Number(i.extra.height) || 16 / 9
  return (
    <div className="view film">
      <img src={`/v1/picture/${now.id}?most=1000`} alt={[i.title, now.place].filter(Boolean).join(', ')} onError={() => setBad(true)} {...dragged(i)} />
      {all.length > 1 && strip && (
        <div className="strip" ref={row} role="listbox" aria-label="Moments of the video">
          {all.map((c, k) => <button type="button" role="option" key={c.id} aria-selected={k === n} title={time(c)} style={{ aspectRatio: Math.min(2.4, Math.max(0.5, shape)) }} onClick={() => setN(k)}><img src={`/v1/picture/${c.id}?most=160`} alt={time(c)} loading="lazy" draggable={false} /></button>)}
        </div>
      )}
      {all.length > 1 && (
        <div className="pager">
          <button type="button" aria-label="Moment before" disabled={n <= 0} onClick={() => setN(n - 1)}><Glyph of="left" size={15} /></button>
          <span>{time(now)}{typeof i.extra.length === 'string' && ` of ${i.extra.length}`}</span>
          <button type="button" aria-label="Next moment" disabled={n >= all.length - 1} onClick={() => setN(n + 1)}><Glyph of="right" size={15} /></button>
        </div>
      )}
    </div>
  )
}

/** A page of a document as it looks, with the words that were found marked on it. */
function Page({ i, start, words, none }: { i: Item; start: number; words: string[]; none: () => void }) {
  const [n, setN] = useState(start)
  const [marks, setMarks] = useState<[number, number, number, number][]>([])
  const box = useRef<HTMLDivElement>(null)
  const pages = Number(i.extra.pages) || 0
  const v = i.modified ?? 0
  const key = words.join(' ')
  useEffect(() => { setN(start) }, [start])
  useEffect(() => {
    setMarks([])
    if (!key) return
    const stop = new AbortController()
    // finding them on a scan takes a moment: not while the words are still being typed
    const t = setTimeout(() => get<[number, number, number, number][]>(`/v1/item/${i.id}/page/${n}/marks?words=${encodeURIComponent(key)}`, stop.signal).then(setMarks, () => {}), 200)
    return () => { clearTimeout(t); stop.abort() }
  }, [i.id, n, key])
  // the first mark comes into view
  useEffect(() => {
    const b = box.current, m = marks[0]
    if (b && m) b.scrollTop = Math.max(0, m[1] * b.scrollHeight - b.clientHeight * 0.35)
  }, [marks])
  return (
    <div className="view paper">
      <div className="scroll" ref={box}>
        <div className="sheet">
          <img src={`/v1/item/${i.id}/page/${n}?most=1400&v=${v}`} alt={`Page ${n} of ${i.title}`} onError={none} />
          {marks.map((m, k) => <i key={k} style={{ left: `${m[0] * 100}%`, top: `${m[1] * 100}%`, width: `${m[2] * 100}%`, height: `${m[3] * 100}%` }} />)}
        </div>
      </div>
      {pages > 1 && (
        <div className="pager">
          <button type="button" aria-label="Page before" disabled={n <= 1} onClick={() => setN(n - 1)}><Glyph of="left" size={15} /></button>
          <span>Page {n} of {pages}</span>
          <button type="button" aria-label="Next page" disabled={n >= pages} onClick={() => setN(n + 1)}><Glyph of="right" size={15} /></button>
        </div>
      )}
    </div>
  )
}

/** Brings the place where something was found into view, and that of a sentence that was clicked. */
function useToPlace(w: Whole, to: Bit | null) {
  const box = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const b = box.current, at = b?.querySelector('.told.now') ?? b?.querySelector('.here mark') ?? b?.querySelector('.here')
    if (b && at) b.scrollTop = Math.max(0, at.getBoundingClientRect().top - b.getBoundingClientRect().top + b.scrollTop - b.clientHeight * 0.3)
  }, [w, to])
  return box
}

/** Passages repeat a little of the one before, for searching: shown once. */
export function joined(chunks: Chunk[]): { ord: number; place: string; text: string; picture: number | null }[] {
  const out: { ord: number; place: string; text: string; picture: number | null }[] = []
  for (const c of chunks) {
    if (c.picture) { if (!c.page) out.push({ ord: c.ord, place: c.place, text: c.text, picture: c.id }); continue }
    let text = c.text
    const before = out[out.length - 1]?.text ?? ''
    for (let n = Math.min(400, before.length, text.length); n > 20; n--) {
      if (before.endsWith(text.slice(0, n))) { text = text.slice(n); break }
    }
    if (text.trim()) out.push({ ord: c.ord, place: c.place, text, picture: null })
  }
  return out
}

/** What the part of a page is called that nobody sees on it. */
const DETAILS = 'Structured details'

function Text({ w, ord, words, said }: { w: Whole; ord: number; words: string[]; said: Said }) {
  const { item: i } = w
  const box = useToPlace(w, said.to)
  const code = i.kind === 'code' || /\.(csv|tsv|json|ya?ml|toml|log|xml|ini)$/i.test(i.open)
  // many a text begins with its own title, which stands above it already
  const titled = (s = '') => [i.title, i.title.replace(/\.\w+$/, '')].some(t => t.toLowerCase() === s.trim().toLowerCase())
  const parts = useMemo(() => {
    const all = joined(w.chunks), first = all[0], name = first && !code && /^(?:#+ )?(.+)\n/.exec(first.text)
    if (name && titled(name[1])) all[0] = { ...first, text: first.text.slice(name[0].length) }
    return all
  }, [w, code, i.title])
  const mail = i.kind === 'mail'
  // what a page says for programs to read is told as such, and not once more as text
  const told = w.details.length > 0, read = told ? parts.filter(p => p.place !== DETAILS) : parts
  // what begins a page is seen with what the page is about above it
  const at = told && !said.at && ord === read[0]?.ord ? -1 : ord
  return (
    <div className={`view text ${code ? 'code' : ''}`} ref={box}>
      {(mail || !code) && <h3>{i.title}</h3>}
      {mail && <p className="from">{i.author}{i.people.length > 1 && `, to ${i.people.filter(p => p !== i.author).slice(0, 4).join(', ')}`}{Array.isArray(i.extra.attachments) && `. ${many((i.extra.attachments as string[]).length, 'attachment')}`}</p>}
      {i.summary && !mail && <p className="short">{i.summary}</p>}
      {told && <Known key={i.id} all={w.details} title={i.title} words={words} found={parts.some(p => p.ord === ord && p.place === DETAILS)} />}
      {read.map((p, n) => (
        <div key={p.ord} className={p.ord === at ? 'here' : undefined}>
          {p.place && p.place !== read[n - 1]?.place && !code && !titled(p.place) && !p.text.slice(0, 300).includes(p.place.split(' › ').pop()!) && <h5>{p.place}</h5>}
          {p.picture !== null ? <img src={`/v1/picture/${p.picture}?most=900`} alt={p.text} loading="lazy" /> : <Paragraphs text={p.text} words={words} code={code} runs={runsOf(said, p.ord)} />}
        </div>
      ))}
      {!parts.length && !told && <p className="none">Only its name is known.</p>}
    </div>
  )
}
export function Paragraphs({ text, words, code, runs }: { text: string; words: string[]; code?: boolean; runs?: Run[] }) {
  const mark = (s: string) => <Told text={s} words={words} runs={runs} />
  if (code) return <pre>{mark(text)}</pre>
  const parts = pieces(text)
  return (
    <>
      {parts.map((p, n) => {
        if (p.is === 'code') return <pre key={n}>{mark(p.text)}</pre>
        if (p.is === 'table') return <Table key={n} head={p.head} rows={p.rows} cell={mark} />
        const all = tidy(p.text).split(/\n{2,}/)
        // a short line without a full stop, with more under it, is a heading
        const head = (s: string, i: number) => (i < all.length - 1 || n < parts.length - 1) && s.length < 70 && !s.includes('\n') && /[\p{L}\p{N})]$/u.test(s)
        return all.map((s, i) => <p key={`${n} ${i}`} className={head(s, i) ? 'head' : undefined}>{mark(s)}</p>)
      })}
    </>
  )
}

const number = (s: string) => /^[-+]?[\d.,\s]*\d%?$/.test(s)
function Table({ head, rows, cell, here }: { head: string[]; rows: string[][]; cell: (s: string) => ReactNode; here?: (row: number) => boolean }) {
  return (
    <div className="wide">
      <table>
        {head.length > 0 && <thead><tr>{head.map((h, k) => <th key={k} className={rows.every(r => !r[k] || number(r[k])) ? 'n' : ''}>{cell(h)}</th>)}</tr></thead>}
        <tbody>{rows.map((r, k) => <tr key={k} className={here?.(k) ? 'here' : undefined}>{r.map((c, j) => <td key={j} className={number(c) ? 'n' : ''}>{cell(c)}</td>)}</tr>)}</tbody>
      </table>
    </div>
  )
}

/** A talk, as bubbles: "Name: text", line by line. */
function Chat({ w, ord, words, said: picked, wide }: { w: Whole; ord: number; words: string[]; said: Said; wide?: boolean }) {
  const box = useToPlace(w, picked.to)
  const names = useMemo(() => new Set([...w.item.people, w.item.author, 'Me'].filter(Boolean)), [w])
  let last = ''
  return (
    <div className={`view chat ${wide ? 'wide' : ''}`} ref={box}>
      {wide && <h3>{w.item.title}</h3>}
      {joined(w.chunks).map((c, n, all) => {
        const said: { who: string; text: string }[] = []
        // (who says it stands beside it)
        const runs = runsOf(picked, c.ord).map(r => ({ ...r, text: r.text.replace(/^[^:\n]{1,60}: /, '') }))
        for (const line of c.text.split('\n')) {
          const m = /^([^:\n]{1,60}): (.*)$/.exec(line)
          if (m && names.has(m[1]!)) said.push({ who: m[1]!, text: m[2]! })
          else if (said.length) said[said.length - 1]!.text += `\n${line}`
          else said.push({ who: '', text: line })
        }
        return (
          <div key={c.ord} className={c.ord === ord ? 'here' : undefined}>
            {c.place && c.place !== all[n - 1]?.place && <h5>{c.place}</h5>}
            {c.picture !== null ? <img src={`/v1/picture/${c.picture}?most=700`} alt={c.text} loading="lazy" /> : said.map((s, k) => {
              const name = s.who && s.who !== last && s.who !== 'Me' ? s.who : ''
              if (s.who) last = s.who
              return <div key={k} className={`said ${s.who === 'Me' ? 'me' : ''}`}>{name && <small>{name}</small>}<div className="bub"><Told text={tidy(s.text)} words={words} runs={runs} /></div></div>
            })}
          </div>
        )
      })}
    </div>
  )
}

/** A sheet as a table again. Its rows are kept as "Column: value; Column: value", so that a search finds them. */
export function tables(chunks: Chunk[]): { place: string; head: string[]; rows: { ord: number; cells: string[] }[]; loose: string[] }[] {
  const out: ReturnType<typeof tables> = []
  for (const c of joined(chunks)) {
    if (c.picture !== null) continue
    let t = out[out.length - 1]
    if (!t || t.place !== c.place) { t = { place: c.place, head: [], rows: [], loose: [] }; out.push(t) }
    for (const line of c.text.split('\n')) {
      if (!line.trim()) continue
      if (/ \| /.test(line) && !t.rows.length) { t.head = line.split(' | ').map(h => h.trim()); continue }
      const cells = t.head.map(() => '')
      let rest = line, some = false
      t.head.forEach((h, k) => {
        if (!rest.startsWith(`${h}: `)) return
        rest = rest.slice(h.length + 2)
        // a cell ends where the name of a later column begins
        const ends = t.head.slice(k + 1).map(n => rest.indexOf(`; ${n}: `)).filter(x => x >= 0)
        const end = ends.length ? Math.min(...ends) : rest.length
        cells[k] = rest.slice(0, end)
        rest = rest.slice(end + 2)
        some = true
      })
      if (some) t.rows.push({ ord: c.ord, cells })
      else if (line !== t.head.join(' | ')) t.loose.push(line)
    }
  }
  return out
}

function Sheet({ w, ord, words, said }: { w: Whole; ord: number; words: string[]; said: Said }) {
  const all = useMemo(() => tables(w.chunks), [w])
  const box = useToPlace(w, said.to)
  const mark = (s: string) => <Marked p={markWords(s, words)} />
  return (
    <div className="view grid" ref={box}>
      {all.map((t, n) => (
        <div key={n}>
          {t.place && all.length > 1 && <h5>{t.place}</h5>}
          {t.loose.map((l, k) => <p key={k}>{mark(l)}</p>)}
          {t.rows.length > 0 && <Table head={t.head} rows={t.rows.map(r => r.cells)} cell={mark} here={k => t.rows[k]!.ord === ord && t.rows[k]!.cells.some(c => markWords(c, words).length > 1)} />}
        </div>
      ))}
    </div>
  )
}

function Card({ w, words }: { w: Whole; words: string[] }) {
  const { item: i } = w
  return (
    <div className="view card">
      <Icon source={i.source} kind={i.kind} size={52} />
      <h3>{i.title}</h3>
      {i.kind === 'event' && i.created && <p className="from">{moment(i.created)}{typeof i.extra.location === 'string' && `, ${i.extra.location}`}</p>}
      {w.chunks.filter(c => c.text && c.text !== i.title).map(c => <p key={c.id} className="pre"><Marked p={markWords(c.text, words)} /></p>)}
      {i.people.length > 0 && i.kind !== 'contact' && <p className="from">With {i.people.join(', ')}</p>}
    </div>
  )
}

function Plain({ i, hit }: { i: Item; hit: Shown }) {
  return (
    <div className="view card">
      <Face hit={hit} size={96} />
      <h3>{i.title}</h3>
      <p className="from">{KINDS[i.kind][0]}{typeof i.extra.version === 'string' && ` ${i.extra.version}`}</p>
    </div>
  )
}
