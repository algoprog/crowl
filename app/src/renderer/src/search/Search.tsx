import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { Collected, Folder, Group, Hit, Remark, Source, Told } from '@shared/types'
import { api, app, away, config, engine, get, set, settled, status, trouble, troubles, update, useLook, useTold, wrong } from '../lib/app'
import { EVERYTHING, calledShort, isFolder, laidOut } from '../lib/collections'
import { type Does, GROUPS, day, is, isFile, keyOf, keys, many, named, pressed, readying, toCome } from '../lib/say'
import { Icon, Over } from '../parts/bits'
import { Eyes, Glyph } from '../parts/glyphs'
import { type Act, ActMenu, actsFor } from './Actions'
import { AskView, answeredBy, useTalk } from './Ask'
import { type Given, type Time, count, forgetWholes, tabsOf, times, useFind } from './find'
import { Preview } from './Preview'
import { Results } from './Results'
import { OPEN, type Sieve, Wall } from './Wall'
import { WebView, pagesIn, useWeb } from './Web'

type Mode = 'find' | 'ask' | 'wall' | 'web'
interface Pasted { id: string; url: string; name: string }
const NONE: never[] = []
/** Folders that are one document to those who made it. */
const WHOLE = /\.(pages|numbers|key|rtfd)$/i

export function Search() {
  useLook()
  const c = config.use()
  const [mode, setMode] = useState<Mode>('find')
  const [text, setText] = useState('')
  const [tab, setTab] = useState<Group | null>(null)
  const [time, setTime] = useState<Time | null>(null)
  const [source, setSource] = useState<string | null>(null)
  const [chosen, setChosen] = useState<string[]>([])
  const [picture, setPicture] = useState<Pasted | null>(null)
  const [like, setLike] = useState<{ title: string; of: Given } | null>(null)
  const [about, setAbout] = useState<Hit | null>(null)
  const [sel, setSel] = useState<number | null>(null)
  const [acts, setActs] = useState<{ x: number; y: number } | true | null>(null)
  const [note, setNote] = useState('')
  const [sieve, setSieve] = useState<Sieve>(OPEN)
  const [held, setHeld] = useState(false)
  // one that was removed meanwhile is looked in no more
  const collections = c?.collections ?? NONE, within = useMemo(() => chosen.filter(id => isFolder(id) || collections.some(x => x.id === id)), [chosen, collections])
  const inIt = within.map(id => calledShort(collections, id)).join(', ')
  const folders = useFolders()
  const field = useRef<HTMLInputElement>(null)
  const shape = useRef<number[][]>([])
  const talk = useTalk()
  const out = useWeb()
  // who asks while he searches the web wants an answer from there, too
  const [abroad, setAbroad] = useState(false), wide = !!c?.web.on && !about && (abroad || c.ask.web)

  const found = useFind({ text: like ? '' : text, tab: mode === 'wall' ? null : tab, time, source, within, picture: picture?.id ?? null, like: like?.of ?? null, only: [], looks: mode === 'wall', limit: mode === 'wall' ? 600 : 60 }, mode === 'find' || mode === 'wall')
  // a file has to be read first, and what was found before is not like it
  const reading = !!like && !('id' in like.of) && found.late
  const hits: Hit[] = (reading ? null : found.answer?.results) ?? NONE
  const at = hits.findIndex(h => h.item.id === sel)
  const hit = hits[at] ?? null
  const bare = mode === 'find' && !text && !picture && !like && c?.look.start_with === 'nothing' && !tab && !time && !source && !within.length

  // a new question starts at its first result; the same one, asked again, stays where the user is
  const asked = JSON.stringify([text, tab, time?.id, source, within, picture?.id, like && [like.title, 'id' in like.of && like.of.id], mode === 'wall'])
  const before = useRef({ asked: '', half: false, moved: false })
  const pick = useCallback((id: number | null) => { before.current.moved = true; setSel(id) }, [])
  useEffect(() => {
    const was = before.current, same = was.asked === asked
    // while search by meaning still starts only words are compared: the whole answer may begin with another one
    if (!same || (was.half && !was.moved) || !hits.some(h => h.item.id === sel)) setSel(hits[0]?.item.id ?? null)
    before.current = { asked, half: found.half, moved: same && was.moved }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [hits])

  useLayoutEffect(() => { void app.size(mode === 'wall' ? 'wall' : bare ? 'bar' : 'full') }, [mode, bare])
  useEffect(() => { if (!note) return; const t = setTimeout(() => setNote(''), 3500); return () => clearTimeout(t) }, [note])

  const clear = useCallback(() => { setText(''); setTab(null); setTime(null); setSource(null); setChosen([]); setPicture(null); setLike(null); setAbout(null); setActs(null); setSieve(OPEN); setMode('find'); talk.clear(); out.clear(); setAbroad(false) }, [talk, out])
  useTold(useCallback((t: Told) => {
    if (t.what === 'shown') {
      if (!t.value.again) clear()
      if (t.value.wall) setMode('wall')
      setActs(null)
      forgetWholes()
      requestAnimationFrame(() => { field.current?.focus(); field.current?.select() })
    }
    if (t.what === 'index') forgetWholes()
  }, [clear]))

  // ---- a picture, a file or a folder as the question
  const compare = useCallback((title: string, of: Given) => { setLike({ title, of }); setText(''); setTab(null); setPicture(null) }, [])
  const inside = useCallback((folder: string) => { setChosen([folder]); setLike(null); field.current?.focus() }, [])
  const take = useCallback(async (d: DataTransfer) => {
    const f = d.files[0]
    if (!f) return
    const path = window.crowler.pathOf(f)
    // (it can only be asked for before anything is waited for)
    const folder = [...d.items].find(i => i.kind === 'file')?.webkitGetAsEntry()?.isDirectory && !WHOLE.test(f.name)
    field.current?.focus()
    if (folder) { if (path) inside(path); return }
    setAbout(null)
    setMode(m => (m === 'wall' && f.type.startsWith('image/') ? m : 'find'))
    if (!f.type.startsWith('image/')) { compare(f.name, path ? { path } : { file: f }); return }
    try {
      const { picture: id } = await api<{ picture: string }>('POST', '/v1/look', new Blob([f], { type: f.type }))
      setPicture({ id, url: URL.createObjectURL(f), name: f.name && f.name !== 'image.png' ? f.name : 'Pasted picture' })
      setLike(null)
      setText('')
    } catch (e) { trouble(e) }
  }, [compare, inside])
  useEffect(() => {
    // a result that is dragged out of here is not meant for here
    let own = false
    const on: { [K in keyof WindowEventMap]?: (e: WindowEventMap[K]) => void } = {
      paste: e => {
        const d = e.clipboardData, f = d?.files[0]
        // words copied from a table or a letter often bring a picture of themselves along, which nobody means
        if (!d || !f || (!window.crowler.pathOf(f) && d.getData('text/plain'))) return
        e.preventDefault()
        void take(d)
      },
      pointerdown: () => { own = false },
      dragstart: () => { own = true },
      dragover: e => { e.preventDefault(); setHeld(!own && !!e.dataTransfer?.types.includes('Files')) },
      dragleave: e => { if (!e.relatedTarget) { own = false; setHeld(false) } },
      drop: e => { e.preventDefault(); setHeld(false); if (!own && e.dataTransfer) void take(e.dataTransfer); own = false },
    }
    const all = Object.entries(on) as [string, (e: Event) => void][]
    for (const [k, f] of all) addEventListener(k, f)
    return () => { for (const [k, f] of all) removeEventListener(k, f) }
  }, [take])

  // ---- doing something with a result
  const web = useMemo(() => {
    const m = /^(\S+)\s+(.+)$/.exec(text)
    const s = m && c?.web_searches.find(w => w.key && w.key.toLowerCase() === m[1]!.toLowerCase())
    return s ? { name: s.name || s.key, url: s.url.replaceAll('{q}', encodeURIComponent(m[2]!)), q: m[2]! } : null
  }, [text, c])
  const similar = useCallback((h: Hit) => compare(h.item.title, { id: h.item.id }), [compare])
  const askAbout = useCallback((only: number) => { const h = hits.find(x => x.item.id === only) ?? null; talk.clear(); setAbout(h); setText(''); setMode('ask'); field.current?.focus() }, [hits, talk])
  const list: Act[] = useMemo(() => (hit ? actsFor(hit, text, { ask: askAbout, similar, inside, changed: () => setNote(hit.item.pinned ? 'Unpinned' : 'Pinned'), say: setNote }) : []), [hit, text, askAbout, similar, inside])
  const open = useCallback((id: number, how: 'open' | 'folder' = 'open') => { app.open(id, how, text).then(bad => { if (bad) setNote(bad) }, trouble) }, [text])

  const ask = useCallback((q: string, far = abroad) => {
    setMode('ask')
    setAbroad(far)
    if (!q.trim()) return
    setText('')
    void talk.ask(q.trim(), { ...(about ? { only: [about.item.id] } : {}), web: wide || !!c?.web.on && far, filter: { ...(source ? { sources: [source] } : {}), ...(within.length ? { collections: within } : {}), ...(time?.id ? { after: time.after, before: time.before } : {}) } })
  }, [talk, about, source, within, time, abroad, wide, c])
  // here alone the web is asked: when the user says so, for the words as they stand
  const goOut = (when = time) => { setMode('web'); setAbout(null); setPicture(null); setLike(null); void out.look(text, when) }
  const copyLink = () => { if (out.page) void app.copy(out.page.url).then(() => setNote('Copied'), trouble) }
  // what is kept here that is like the page
  const alike = () => { const p = out.page; if (p) { setMode('find'); compare(p.title, { file: new File([`${p.title}\n\n${p.text}`], `${p.title.slice(0, 80)}.md`) }) } }

  const tabs = tabsOf(found)
  const turn = (by: number) => { const all: (Group | null)[] = [null, ...tabs]; setTab(all[(all.indexOf(tab) + by + all.length) % all.length] ?? null) }
  const move = (by: number, sideways = false) => {
    if (!hits.length) return
    if (mode === 'wall') {
      // up and down go to the picture nearest in the row over or under
      const rows = shape.current, r = Math.max(0, rows.findIndex(x => x.includes(sel ?? -1))), k = rows[r]?.indexOf(sel ?? -1) ?? 0
      const flat = rows.flat()
      if (sideways) { pick(flat[Math.max(0, Math.min(flat.length - 1, flat.indexOf(sel ?? -1) + by))] ?? null); return }
      const to = rows[Math.max(0, Math.min(rows.length - 1, r + by))] ?? []
      pick(to[Math.min(to.length - 1, Math.round(k * to.length / Math.max(1, rows[r]?.length ?? 1)))] ?? null)
      return
    }
    pick(hits[Math.max(0, Math.min(hits.length - 1, at + by))]?.item.id ?? null)
  }

  const onKey = (e: React.KeyboardEvent) => {
    if (e.nativeEvent.isComposing) return
    const does = (d: Does, f: () => void) => { if (!is(e, d)) return false; e.preventDefault(); f(); return true }
    if (does('settings', () => void app.settings()) || does('wall', () => setMode(mode === 'wall' ? 'find' : 'wall')) || does('web', goOut)) return
    // everything, then one collection after the other, as they are listed
    if (collections.length && does('collection', () => { const all = ['', ...laidOut(collections).map(x => x[1].id)], next = all[(all.indexOf(within.at(-1) ?? '') + 1) % all.length]; setChosen(next ? [next] : []) })) return
    if (does('close', () => {
      if (acts) setActs(null)
      else if (mode === 'ask' && talk.turns.at(-1)?.done === false) talk.halt()
      else if (mode !== 'find') { setMode('find'); setAbout(null); out.clear() }
      else if (like) setLike(null)
      else void app.hide()
    })) return
    if (mode === 'ask') {
      if (e.key === 'Enter' || is(e, 'ask')) { e.preventDefault(); ask(text) }
      if (e.key === 'Backspace' && !text) { if (about) setAbout(null); else setMode('find') }
      if (e.key === 'Tab' && e.shiftKey) { e.preventDefault(); setMode('find') }
      return
    }
    if (mode === 'web') {
      if (does('next', () => out.move(1)) || does('back', () => out.move(-1)) || does('ask', () => ask(text, true))) return
      if (does('open', () => { if (text.trim() !== out.of || out.error) goOut(); else if (out.page) void app.openAddress(out.page.url) })) return
      if (e.key === 'Backspace' && !text) { setMode('find'); return }
      if (is(e, 'copy') && getSelection()?.toString()) return
      if (does('copy', copyLink) || does('similar', alike)) return
      return
    }
    if (e.key === 'Backspace' && !text) { if (picture) setPicture(null); else if (like) setLike(null); else if (tab) setTab(null); return }
    if (mode === 'wall' && !text && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) { e.preventDefault(); move(e.key === 'ArrowLeft' ? -1 : 1, true); return }
    if (does('next', () => move(1)) || does('back', () => move(-1)) || does('tab', () => turn(1)) || does('untab', () => turn(-1))) return
    if (e.key === 'PageDown' || e.key === 'PageUp') { e.preventDefault(); move(e.key === 'PageDown' ? 8 : -8); return }
    if (web && is(e, 'open')) { e.preventDefault(); void app.openAddress(web.url); return }
    if (does('ask', () => ask(text)) || does('actions', () => { if (hit) setActs(true) })) return
    // copying a part of what was typed stays copying
    if (is(e, 'copy') && getSelection()?.toString()) return
    const act = list.find(a => a.key && pressed(e).toLowerCase() === a.key.toLowerCase())
    if (act) { e.preventDefault(); act.run(); return }
    const n = /^Mod\+(\d)$/.exec(pressed(e))?.[1]
    if (n) { e.preventDefault(); setTab(n === '1' ? null : tabs[Number(n) - 2] ?? null) }
  }

  const words = useMemo(() => [...new Set([...(hit?.title ?? []), ...(hit?.text ?? [])].filter((_, i, a) => { const t = hit?.title.length ?? 0; return i < t ? i % 2 === 1 : (i - t) % 2 === 1 && i < a.length }))], [hit])
  const n = count(found, tab)
  const hint = mode === 'web' ? 'Search the web' : mode === 'ask' ? (about ? `Ask about ${about.item.title}` : talk.turns.length ? 'Ask a follow-up' : wide ? 'Ask about your things and the web' : 'Ask about your files, mail and messages') : mode === 'wall' ? 'Describe a picture, or paste one' : 'Search everything'

  return (
    // the keys work wherever the focus is
    <div className={`app ${mode}`} onKeyDown={onKey}>
      <div className="q">
        <Eyes size={mode === 'wall' ? 44 : 34} look={text ? Math.min(1, text.length / 18) - 0.2 : 0} />
        <div className="field">
          {picture && <span className="chip"><img src={picture.url} alt="" />{picture.name}<button type="button" aria-label="Take the picture away" onClick={() => setPicture(null)}><Glyph of="close" size={13} /></button></span>}
          {like && <span className="chip">Like {like.title}<button type="button" aria-label="Back to the search" onClick={() => setLike(null)}><Glyph of="close" size={13} /></button></span>}
          {inIt && mode !== 'find' && mode !== 'web' && <span className="chip"><Glyph of="stack" size={15} />{inIt}<button type="button" aria-label="Look in everything" onClick={() => setChosen([])}><Glyph of="close" size={13} /></button></span>}
          {mode === 'ask' && <span className="chip ask"><Glyph of="ask" size={15} />{about ? about.item.title : 'Ask'}<button type="button" aria-label="Back to the search" onClick={() => { setAbout(null); setMode('find') }}><Glyph of="close" size={13} /></button></span>}
          {mode === 'web' && <span className="chip ask"><Glyph of="web" size={15} />Web<button type="button" aria-label="Back to the search" onClick={() => { out.clear(); setMode('find') }}><Glyph of="close" size={13} /></button></span>}
          <input
            ref={field} autoFocus value={text} placeholder={hint} aria-label={hint} role="combobox" aria-expanded={(mode === 'web' ? out.pages : hits).length > 0} aria-controls="results" aria-activedescendant={mode === 'web' ? (out.page ? `r${out.at}` : undefined) : at >= 0 ? `r${at}` : undefined}
            spellCheck={false} autoComplete="off" onChange={e => { setText(e.target.value); if (like) setLike(null) }}
          />
        </div>
        {mode === 'wall' && <span className="n">{many(hits.length, 'picture')}</span>}
        {mode === 'ask' && c?.web.on && !about && <button type="button" className={`icbtn ${wide ? 'on' : ''}`} aria-pressed={wide} title={wide ? 'Answers look on the web as well: your question goes to naget.com, and nothing else does. Click to keep to your own things.' : 'Look on the web as well. Your question then goes to naget.com.'} aria-label="Look on the web as well" onClick={() => { setAbroad(false); void set({ ask: { web: !wide } }); field.current?.focus() }}><Glyph of="web" size={21} /></button>}
        <button type="button" className={`icbtn ${mode === 'wall' ? 'on' : ''}`} title={`Picture wall (${keys(keyOf('wall'))}). Paste or drop a picture to find ones like it.`} aria-label="Picture wall" onClick={() => setMode(mode === 'wall' ? 'find' : 'wall')}><Glyph of="image" size={21} /></button>
      </div>

      {mode === 'find' && !bare && (
        <>
          <div className="tabs">
            <div className="all" role="tablist">
              <button type="button" role="tab" aria-selected={!tab} className={tab ? '' : 'on'} onClick={() => setTab(null)}>All{text && n > 0 && !tab && <em>{n}</em>}{tab && count(found, null) > 0 && text && <em>{count(found, null)}</em>}</button>
              {(tabs.length ? tabs : tab ? [tab] : []).map(g => <button type="button" role="tab" key={g} aria-selected={tab === g} className={tab === g ? 'on' : ''} onClick={() => setTab(tab === g ? null : g)}>{GROUPS[g]}{!like && <em>{found.groups.find(x => x[0] === g)?.[1] ?? 0}</em>}</button>)}
            </div>
            <Remarks of={found.answer?.understood.remarks ?? []} guessed={found.answer?.understood.guessed ?? []} />
            {(collections.length > 0 || folders.length > 0 || inIt) && <Within name={inIt} now={within} set={setChosen} outermost={folders} />}
            <Narrow time={time} setTime={setTime} source={source} setSource={setSource} />
          </div>
          {hits.length || web ? (
            <div className={`cols ${c?.look.preview === false ? 'alone' : ''}`}>
              <div className="left">
                {web && <button type="button" className="row web on" onClick={() => void app.openAddress(web.url)}><span className="face drawn"><Glyph of="page" size={20} /></span><span className="lines"><span className="l1"><b>Search {web.name} for “{web.q}”</b></span><span className="l2">Opens in your browser</span></span></button>}
                <Results hits={hits} on={web ? null : sel} pick={pick} open={open} menu={(_id, x, y) => setActs({ x, y })} />
              </div>
              {c?.look.preview !== false && (hit ? (
                <Preview hit={hit} words={words}>
                  <div className="acts">
                    {hit.item.open && <button type="button" className="btn p" onClick={() => open(hit.item.id)}>Open <kbd>{keys(keyOf('open'))}</kbd></button>}
                    {isFile(hit.item) && <button type="button" className="btn" onClick={() => open(hit.item.id, 'folder')}>Show in folder <kbd>{keys(keyOf('folder'))}</kbd></button>}
                    <button type="button" className="btn" data-over onClick={() => setActs(acts ? null : true)}>More <kbd>{keys(keyOf('actions'))}</kbd></button>
                  </div>
                </Preview>
              ) : <div className="prev" />)}
            </div>
          ) : like ? (found.late ? <div className="cols" /> : <Alone title={like.title} error={found.error} back={() => setLike(null)} />) : found.answer || found.error ? <Nothing text={text} error={found.error} within={within.length === 1 ? inIt : ''} folder={isFolder(within[0] ?? '') && (!text || !!found.error)} narrowed={!!(tab || time || source || inIt)} widen={() => { setTab(null); setTime(null); setSource(null); setChosen([]) }} ask={() => ask(text)} web={() => goOut()} /> : <div className="cols" />}
        </>
      )}
      {mode === 'web' && (
        <>
          {c?.web.on && <div className="tabs"><span className="what">Pages of the web, found with Naget</span><Narrow time={time} setTime={t => { setTime(t); if (out.of) goOut(t) }} /></div>}
          <WebView web={out} text={text} look={() => goOut()}>
            <div className="acts">
              <button type="button" className="btn p" onClick={() => { if (out.page) void app.openAddress(out.page.url) }}>Open <kbd>{keys(keyOf('open'))}</kbd></button>
              <button type="button" className="btn" onClick={copyLink}>Copy link <kbd>{keys(keyOf('copy'))}</kbd></button>
              <button type="button" className="btn" title="What you have that is like this page" onClick={alike}>Find similar <kbd>{keys(keyOf('similar'))}</kbd></button>
            </div>
          </WebView>
        </>
      )}
      {mode === 'ask' && <AskView turns={talk.turns} ask={q => ask(q)} halt={talk.halt} wide={wide} />}
      {mode === 'wall' && <Wall hits={hits} on={sel} pick={id => (id === sel ? open(id) : pick(id))} open={open} sieve={sieve} setSieve={setSieve} columns={x => { shape.current = x }} />}

      {!bare && <Foot mode={mode} n={n} took={found.took} half={found.half} picks={!!text || !!picture} reads={reading ? like.title : ''} note={note} answered={talk.turns.length > 0} far={talk.turns.at(-1)?.web === true} pages={out.pages.length ? pagesIn(out) : ''} again={text.trim() !== out.of} />}
      {acts && list.length > 0 && <ActMenu acts={list} at={acts === true ? null : acts} close={() => { setActs(null); field.current?.focus() }} />}
      {held && <div className="dropping"><Glyph of="search" size={19} />Drop a file to find things like it, or a folder to look in it</div>}
    </div>
  )
}

/** What Crowler read out of the words, so that nobody wonders. */
function Remarks({ of, guessed }: { of: Remark[]; guessed: [string, string][] }) {
  return (
    <div className="remarks">
      {of.filter(r => r.from !== null && r.to !== null).map(r => <span key={r.said} title={`“${r.said}” comes first`}><Glyph of="clock" size={13} />{day(r.from!)}{r.to! - r.from! > 100_000_000 && ` to ${day(r.to! - 1)}`}</span>)}
      {guessed.slice(0, 1).map(([said, meant]) => <span key={said}>“{said}” read as “{meant}”</span>)}
    </div>
  )
}

const foldersIn = (path = '') => get<Folder[]>(`/v1/folders${path && `?in=${encodeURIComponent(path)}`}`)
/** The outermost folders that are offered like collections, as they were when the window came up. */
function useFolders(): Folder[] {
  const [some, setSome] = useState<Folder[]>(NONE)
  const look = useCallback(() => void foldersIn().then(setSome, () => {}), [])
  useEffect(look, [look])
  useTold(useCallback((t: Told) => { if (t.what === 'shown' || t.what === 'settings') look() }, [look]))
  return some
}

/** Which collections and folders are looked in. It is not there while there is none. */
function Within({ name, now, set, outermost }: { name: string; now: string[]; set: (ids: string[]) => void; outermost: Folder[] }) {
  const [open, setOpen] = useState(false)
  const [all, setAll] = useState<Collected[]>([])
  const [folders, setFolders] = useState(outermost)
  useEffect(() => { if (open) { get<Collected[]>('/v1/collections').then(setAll, trouble); foldersIn().then(setFolders, trouble) } }, [open])
  const is = (id: string) => (id === EVERYTHING ? !now.length : now.includes(id))
  const pick = (id: string, more: boolean) => {
    if (id === EVERYTHING) set([])
    else set(!more ? [id] : now.includes(id) ? now.filter(x => x !== id) : [...now, id])
    if (!more) setOpen(false)
  }
  return (
    <div className="narrow within">
      <button type="button" data-over className={name ? 'set' : ''} aria-expanded={open} title={now.length === 1 && isFolder(now[0]!) ? now[0] : `Where to look (${keys(keyOf('collection'))} for the next collection)`} onClick={() => setOpen(!open)}><Glyph of={now.length === 1 && isFolder(now[0]!) ? 'folder' : 'stack'} size={15} /><span>{name || 'Everything'}</span><Glyph of="down" size={14} /></button>
      {open && (
        <Over onClose={() => setOpen(false)} className="narrower">
          <div>
            <h4>Look in</h4>
            {laidOut(all).map(([depth, x]) => <button type="button" key={x.id} aria-pressed={is(x.id)} className={is(x.id) ? 'on' : ''} style={{ paddingLeft: 9 + 16 * depth }} title={x.about || undefined} onClick={e => pick(x.id, e.metaKey || e.ctrlKey)}><span>{x.name}</span><em>{x.items.toLocaleString()}</em></button>)}
            {folders.length > 0 && <><h4>Folders</h4>{folders.map(f => <Inside key={f.path} f={f} depth={0} is={is} pick={pick} />)}</>}
            {all.length + folders.length > 2 && <p>{keys('Mod')} and a click: several at once</p>}
          </div>
        </Over>
      )}
    </div>
  )
}
/** A folder, and when it is unfolded those in it. */
function Inside({ f, depth, is, pick }: { f: Folder; depth: number; is: (id: string) => boolean; pick: (id: string, more: boolean) => void }) {
  const [below, setBelow] = useState<Folder[] | null>(null)
  const unfold = () => { if (below) setBelow(null); else foldersIn(f.path).then(setBelow, trouble) }
  return (
    <>
      <div className={`fold1 ${is(f.path) ? 'on' : ''}`} style={{ paddingLeft: 16 * depth }}>
        {f.more ? <button type="button" className="twist" aria-expanded={!!below} aria-label={`Folders in ${named(f.path)}`} onClick={unfold}><Glyph of="right" size={13} /></button> : <i />}
        <button type="button" aria-pressed={is(f.path)} title={f.path} onClick={e => pick(f.path, e.metaKey || e.ctrlKey)}><span>{named(f.path)}</span><em>{f.items.toLocaleString()}</em></button>
      </div>
      {below?.map(x => <Inside key={x.path} f={x} depth={depth + 1} is={is} pick={pick} />)}
    </>
  )
}

/** When and where: one small menu for both. The web is asked only when. */
function Narrow({ time, setTime, source = null, setSource }: { time: Time | null; setTime: (t: Time | null) => void; source?: string | null; setSource?: (s: string | null) => void }) {
  const [open, setOpen] = useState(false)
  const [all, setAll] = useState<Source[]>([])
  useEffect(() => { if (open && setSource) get<Source[]>('/v1/sources').then(s => setAll(s.filter(x => x.items > 0)), () => {}) }, [open, setSource])
  const name = all.find(s => s.id === source)?.name ?? source
  return (
    <div className="narrow">
      <button type="button" data-over className={time?.id || source ? 'set' : ''} aria-expanded={open} onClick={() => setOpen(!open)}>{[time?.id ? time.name : source ? '' : 'Any time', source ? name : ''].filter(Boolean).join(', ')}<Glyph of="down" size={14} /></button>
      {open && (
        <Over onClose={() => setOpen(false)} className={`narrower ${setSource ? '' : 'one'}`}>
          <div><h4>When</h4>{times().map(t => <button type="button" key={t.id} className={(time?.id ?? '') === t.id ? 'on' : ''} onClick={() => { setTime(t.id ? t : null); setOpen(false) }}>{t.name}</button>)}</div>
          {setSource && <div><h4>Where</h4><button type="button" className={source ? '' : 'on'} onClick={() => { setSource(null); setOpen(false) }}>Everywhere</button>{all.map(s => <button type="button" key={s.id} className={source === s.id ? 'on' : ''} onClick={() => { setSource(s.id); setOpen(false) }}><Icon source={s.id} kind="folder" size={18} /><span>{s.name}</span><em>{s.items.toLocaleString()}</em></button>)}</div>}
        </Over>
      )}
    </div>
  )
}

/** Nothing is like the item or the file that was asked about, or it cannot be told. */
function Alone({ title, error, back }: { title: string; error: string; back: () => void }) {
  const s = status.use()
  return (
    <div className="blank">
      <Eyes size={64} />
      <h3>{error ? `“${title}” cannot be compared` : `Nothing is like “${title}”`}</h3>
      <p>{error || (s?.model.state === 'missing' ? 'Crowler is still getting ready, and looked only for the words they share. Soon it also finds what says the same in other words, and pictures that look alike.' : 'Nothing else here comes near it.')}</p>
      <div className="row2"><button type="button" className="btn p" onClick={back}>Back to the search</button></div>
    </div>
  )
}

function Nothing({ text, error, narrowed, within, folder, widen, ask, web }: { text: string; error: string; narrowed: boolean; /** The one collection or folder that is looked in. */ within: string; /** That is a folder, and nothing in it is known here. */ folder: boolean; widen: () => void; ask: () => void; web: () => void }) {
  const s = status.use(), c = config.use()
  if (folder) {
    return (
      <div className="blank">
        <Eyes size={64} />
        <h3>Nothing from “{within}” is here</h3>
        <p>{error || 'Crowler searches the folders it was given to read, and this may not be one of them.'}</p>
        <div className="row2"><button type="button" className="btn p" onClick={() => void app.settings('sources')}>Choose what to search</button><button type="button" className="btn" onClick={widen}>Look everywhere</button></div>
      </div>
    )
  }
  if (error) return <div className="blank"><Eyes size={64} /><h3>The search did not work</h3><p>{error}</p>{narrowed && <div className="row2"><button type="button" className="btn p" onClick={widen}>Look everywhere</button></div>}</div>
  if (!s?.items) {
    return s?.reading
      ? <div className="blank"><Eyes size={64} /><h3>Crowler is having its first look around</h3><p>What it finds shows up here as it goes.</p></div>
      : <div className="blank"><Eyes size={64} /><h3>There is nothing to search yet</h3><p>Choose folders, apps and accounts, and Crowler reads them.</p><button type="button" className="btn p" onClick={() => void app.settings('sources')}>Choose what to search</button></div>
  }
  return (
    <div className="blank">
      <Eyes size={64} />
      <h3>{text ? `Nothing found for “${text}”` : 'Nothing here'}</h3>
      <p>{within ? `You are only looking in “${within}”.` : narrowed ? 'You are only looking in a part of your things.' : 'Try fewer words, or say it another way: Crowler also finds what means the same.'}</p>
      <div className="row2">
        {narrowed && <button type="button" className="btn p" onClick={widen}>Look everywhere</button>}
        {text && c?.llm.on && <button type="button" className="btn" onClick={ask}>Ask it as a question <kbd>{keys(keyOf('ask'))}</kbd></button>}
        {text && <button type="button" className="btn" onClick={web}>Search the web <kbd>{keys(keyOf('web'))}</kbd></button>}
      </div>
    </div>
  )
}

function Foot({ mode, n, took, half, picks, reads, note, answered, far, pages, again }: { mode: Mode; n: number; took: number; half: boolean; picks: boolean; /** The file that is read, to compare it. */ reads: string; note: string; answered: boolean; /** The last question went to the web, too. */ far: boolean; /** What came from the web. */ pages: string; /** The words are other ones than the web was asked with. */ again: boolean }) {
  const s = status.use(), e = engine.use(), bad = troubles.use().at(-1), by = answeredBy()
  const [what, setWhat] = useState('')
  const reading = s?.reading, resting = away.use(), newer = useNewer()
  useEffect(() => {
    if (resting) return
    if (!reading) { setWhat(''); return }
    let on = true
    const look = () => get<Source[]>('/v1/sources').then(all => { const r = all.find(x => x.reading); if (on) setWhat(r ? `Reading ${r.name}${r.all > r.done && r.done ? `, ${r.done.toLocaleString()} of ${r.all.toLocaleString()}` : r.done ? `, ${r.done.toLocaleString()} so far` : ''}` : '') }, e2 => wrong(e2))
    void look()
    const t = setInterval(() => void look(), 1500)
    return () => { on = false; clearInterval(t) }
  }, [reading, resting])
  const left = note ? <span className="note">{note}</span>
    : bad ? <button type="button" className="bad" title="Click to put away" onClick={() => settled(bad)}><Glyph of="warn" size={15} />{bad}</button>
    : e.error ? <span className="bad"><Glyph of="warn" size={15} />{e.error}</span>
    : mode === 'ask' ? (answered ? <span className="local"><i className={by.here ? '' : 'away'} />{by.here ? `Answered on this computer with ${by.name}` : `Answered by ${by.name}, which gets the passages it reads`}{far && '. The question went to naget.com, too'}</span> : <span />)
    : mode === 'web' ? <span>{pages}</span>
    : reads ? <span className="busy"><i />Reading “{reads}”</span>
    : half ? <span>By words so far, the rest is loading</span>
    : what ? <span className="busy"><i />{what}</span>
    : s?.model.download.running ? <span className="busy"><i />{readying(s)}</span>
    : picks ? <span>{many(n, 'result')} in {Math.max(1, Math.round(took))} ms</span>
    : s && toCome(s) ? <span className="busy"><i />{toCome(s)}</span>
    : newer ? <button type="button" className="link" onClick={() => void app.settings('about')}>{newer}</button>
    : <span>{s ? many(s.items, 'item') : ''}</span>
  const k = (d: Does, name: string) => <span><kbd>{keys(keyOf(d))}</kbd>{name}</span>
  return (
    <div className="foot">
      {left}
      <span className="sp" />
      {mode === 'find' && <><span><kbd>↑↓</kbd>Move</span>{k('ask', 'Ask')}{k('web', 'Web')}{k('wall', 'Pictures')}{k('close', 'Close')}</>}
      {mode === 'web' && <>{pages && <span><kbd>↑↓</kbd>Move</span>}{k('open', pages && !again ? 'Open' : 'Search')}{k('ask', 'Ask')}{k('close', 'Back')}</>}
      {mode === 'ask' && <><span><kbd>{keys('Enter')}</kbd>Ask</span>{k('close', 'Back')}</>}
      {mode === 'wall' && <><span><kbd>↑↓</kbd>Move</span>{k('open', 'Open')}{k('close', 'Back')}</>}
    </div>
  )
}

/** What there is to say of Crowler itself: that it was updated, or that a new version waits for the user. */
function useNewer(): string {
  const u = update.use(), resting = away.use(), [now, setNow] = useState('')
  useEffect(() => { if (!resting) app.about().then(a => setNow(a.news ? a.version : ''), () => {}) }, [resting])
  if (now) return `Crowler was updated to ${now}. See what changed`
  return u?.new && !u.alone && (u.ready || u.stuck) ? `Version ${u.new.version} is ${u.ready ? 'ready' : 'out'}` : ''
}
