import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { WebPage, WebSeen } from '@shared/types'
import { app, arrived, config, post, set, webOf, wrong } from '../lib/app'
import { day, keyOf, keys, many, tidy, when } from '../lib/say'
import { SEARCHERS, searcher } from '../lib/searchers'
import { Eyes, Glyph } from '../parts/glyphs'
import type { Time } from './find'
import { Paragraphs } from './Preview'

/** The words that were looked for, and what came back. */
interface Seen { of: string; /** Who was asked. */ by: ReturnType<typeof searcher>; pages: WebPage[]; took: number; /** Why these are only pages that are kept here, or none. */ note: string; /** Where a browser shows it, when Crowler could not read it there. */ open: string; busy: boolean; error: string }
const NONE: Seen = { of: '', by: SEARCHERS.naget, pages: [], took: 0, note: '', open: '', busy: false, error: '' }

/** Searches the web when it is told to: nothing is sent while the user types. */
export function useWeb() {
  const [seen, setSeen] = useState(NONE), [at, setAt] = useState(0)
  const stop = useRef<AbortController | null>(null)
  const clear = useCallback(() => { stop.current?.abort(); setSeen(NONE); setAt(0) }, [])
  const look = useCallback(async (text: string, time: Time | null) => {
    const of = text.trim()
    clear()
    if (!of || !webOf(config.now).any) return
    const mine = stop.current = new AbortController(), by = searcher(config.now)
    setSeen({ ...NONE, of, by, busy: true })
    try {
      const { pages, took, note, open = '' } = await post<WebSeen>('/v1/web', { text: of, after: time?.after ?? null, before: time?.before ?? null, person: true }, mine.signal)
      setSeen({ ...NONE, of, by, pages, took, note, open, error: open && !pages.length ? note : '' })
    } catch (e) { if (!mine.signal.aborted) setSeen({ ...NONE, of, by, error: wrong(e) }) }
  }, [clear])
  const move = (by: number) => setAt(n => Math.max(0, Math.min(seen.pages.length - 1, n + by)))
  return { ...seen, at, page: seen.pages[at] ?? null, look, move, pick: setAt, clear }
}

const time = (date: string) => new Date(`${date}T12:00`).getTime()

/** The pages, and what the chosen one says. */
export function WebView({ web, text, look, children }: { web: ReturnType<typeof useWeb>; /** What is typed now. */ text: string; look: () => void; /** What can be done with the page. */ children: ReactNode }) {
  const c = config.use(), { out, any } = webOf(c), list = useRef<HTMLDivElement>(null)
  const words = useMemo(() => web.of.split(/[^\p{L}\p{N}]+/u).filter(w => w.length > 3), [web.of])
  useEffect(() => { list.current?.querySelector('.row.on')?.scrollIntoView({ block: 'nearest' }) }, [web.at, web.pages])
  if (!c || !any) return <Off go={look} />
  if (web.busy) return <div className="blank"><p className="wait"><Eyes size={26} />{out ? 'Looking on the web' : 'Looking'}<span className="dots" /></p></div>
  const browser = (how: string) => web.open && <button type="button" className={how} onClick={() => void app.openAddress(web.open)}>Open {web.by.name} in your browser</button>
  if (web.error) {
    return (
      <div className="blank">
        <Eyes size={64} />
        <h3>The web could not be searched</h3>
        <p>{web.error}</p>
        <div className="row2"><button type="button" className="btn p" onClick={look}>Try again</button>{browser('btn')}<button type="button" className="btn" onClick={() => void app.settings('web')}>Settings</button></div>
      </div>
    )
  }
  if (!web.page) {
    return (
      <div className="blank">
        <Eyes size={64} />
        <h3>{web.of ? `Nothing found ${out ? 'on the web' : 'in the pages kept here'} for “${web.of}”` : text.trim() ? `Press ${keys('Enter')} to search ${out ? 'the web' : 'the pages kept here'}` : 'What are you looking for?'}</h3>
        <p>{web.of ? (out ? 'Say it another way, or without a site or a day.' : 'Say it another way, or fetch pages about it: in Settings, under Web search.') : <>A question works as well as a few words. <code>site:example.com</code> keeps to one site, <code>after:2026-03</code> to what is newer.</>}</p>
      </div>
    )
  }
  return (
    <div className={`cols ${c.look.preview ? '' : 'alone'}`}>
      <div className="left">
        {web.note && <p className="only"><Glyph of="warn" size={15} /><span>Only pages kept on this computer. {web.note} {browser('link')}</span></p>}
        <div className="list" role="listbox" id="results" aria-label="Pages of the web" ref={list}>
          {web.pages.map((p, n) => (
            <div key={p.url} id={`r${n}`} role="option" aria-selected={n === web.at} className={`row ${n === web.at ? 'on' : ''}`} onClick={() => web.pick(n)} onDoubleClick={() => void app.openAddress(p.url)}>
              <Site of={p.site} />
              <div className="lines">
                <div className="l1"><b title={p.title}>{p.title}</b>{p.date && <time dateTime={p.date}>{when(time(p.date))}</time>}</div>
                <div className="l2">{p.item !== undefined && <span title="Kept on this computer"><Glyph of="bookmark" size={13} /></span>}{[p.site, tidy(p.text).replace(/\s+/g, ' ').trim().slice(0, 200)].filter(Boolean).join(' · ')}</div>
              </div>
            </div>
          ))}
        </div>
      </div>
      {c.look.preview && <Page p={web.page} words={words}>{children}</Page>}
    </div>
  )
}

/** A site by its first letter: to fetch its icon would tell it who looks. */
export const Site = ({ of }: { of: string }) => <span className="face drawn site" aria-hidden>{of[0]}</span>

/** What a page says about what was looked for. Nothing in it is fetched, and no address in it can be clicked. */
export function Page({ p, words, small, children }: { p: WebPage; words: string[]; small?: boolean; children?: ReactNode }) {
  const box = useRef<HTMLDivElement>(null)
  useEffect(() => { box.current?.scrollTo(0, 0) }, [p])
  return (
    <div className={`prev ${small ? 'small' : ''}`}>
      <div className="view text" ref={box}>
        <h3>{p.title}</h3>
        {p.text ? <Paragraphs text={p.text} words={words} /> : <p className="none">What it says is not known here.</p>}
      </div>
      {!small && (
        <dl className="meta">
          <dt>Where</dt><dd title={p.shown ?? p.url}>{p.shown ?? p.url.replace(/^https?:\/\/(www\.)?|\/$/g, '')}</dd>
          {p.date && <><dt>Published</dt><dd>{day(time(p.date))}</dd></>}
          {p.item !== undefined && <><dt>Kept</dt><dd>On this computer</dd></>}
        </dl>
      )}
      {children}
    </div>
  )
}

/** Before the first search: what it means, and the user's word. */
function Off({ go }: { go: () => void }) {
  const { who } = webOf(config.use()), naget = who === SEARCHERS.naget
  const on = async () => { await set({ web: { on: true } }); await arrived(); go() }
  return (
    <div className="blank">
      <Eyes size={64} />
      <h3>Crowler can search the web, too</h3>
      <p>It asks {who.name}{naget && ', a search engine for the web'}. What you look for then goes to {who.host}, but only when you press {keys(keyOf('web'))} or {keys('Enter')} here, never while you type. Nothing from your files and accounts goes along.</p>
      <p>{naget ? 'With an account there, you can also keep pages about your subjects on this computer, and search those without the internet. If you would rather ask Google, Brave or DuckDuckGo, choose that in the settings.' : `Crowler reads the page that ${who.name} shows to a browser. It may ask there whether you are a person, and you then answer that.`}</p>
      <div className="row2"><button type="button" className="btn p" onClick={() => void on()}><Glyph of="web" size={16} />Switch on web search</button><button type="button" className="btn" onClick={() => void app.settings('web')}>Settings</button></div>
    </div>
  )
}

/** For the line at the bottom. */
export function pagesIn(web: Pick<Seen, 'pages' | 'took' | 'by'>): string {
  const here = web.pages.filter(p => p.item !== undefined).length, out = web.pages.length - here
  return [here && `${many(here, 'page')} kept here`, out && `${many(out, 'page')} from ${web.by.host}${web.took >= 100 ? ` in ${(web.took / 1000).toFixed(1)} s` : ''}`].filter(Boolean).join(', ')
}
