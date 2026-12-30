import { useCallback, useEffect, useRef, useState } from 'react'
import type { Cited, CitedPage, Filter } from '@shared/types'
import { type WebOf, app, config, wrong } from '../lib/app'
import { many, when, where } from '../lib/say'
import { Face, Written } from '../parts/bits'
import { Eyes, Glyph } from '../parts/glyphs'
import { Preview } from './Preview'
import { Page, Site } from './Web'

/** What an answer may rest on: something kept here, or a page of the web. */
type Source = Cited | CitedPage
export interface Turn { q: string; meant: string; /** The web is asked, too. */ web: boolean; /** Where the question went for that: "naget.com". */ heard: string | null; /** What was found here went through Naget's filter. */ sifted: boolean; sources: Source[]; /** Why the web could not be, or the filter. */ note: string; text: string; thinking: boolean; done: boolean; used: number[]; next: string[]; error: string }

/** A talk about what the user has: each question sees the ones before it. */
export function useTalk() {
  const [turns, setTurns] = useState<Turn[]>([])
  const stop = useRef<AbortController | null>(null)
  const change = (f: (t: Turn) => Partial<Turn>) => setTurns(all => all.map((t, n) => (n === all.length - 1 ? { ...t, ...f(t) } : t)))

  const ask = useCallback(async (question: string, about: { filter?: Filter; only?: number[]; web: boolean }) => {
    stop.current?.abort()
    const mine = new AbortController()
    stop.current = mine
    let before: [string, string][] = [], typed: string[] = []
    setTurns(all => { const ended = all.filter(t => t.done); before = ended.map(t => [t.meant || t.q, t.text]); typed = ended.map(t => t.q); return [...all, { q: question, meant: '', web: about.web, heard: null, sifted: false, sources: [], note: '', text: '', thinking: false, done: false, used: [], next: [], error: '' }] })
    try {
      // the state above is only sure after a turn of the page
      await new Promise(go => setTimeout(go))
      const r = await fetch('/v1/ask', { method: 'POST', signal: mine.signal, headers: { 'content-type': 'application/json' }, body: JSON.stringify({ question, before, typed, person: true, ...about }) })
      if (!r.body) throw new Error('The engine did not answer.')
      const reader = r.body.pipeThrough(new TextDecoderStream()).getReader()
      for (let rest = ''; ;) {
        const { value, done } = await reader.read()
        if (done) break
        const lines = (rest + value).split('\n')
        rest = lines.pop()!
        for (const l of lines) {
          if (!l.startsWith('data:') || mine.signal.aborted) continue
          const v = JSON.parse(l.slice(5)) as Partial<{ question: string; sources: Source[]; heard: string | null; sifted: boolean; note: string; text: string; thinking: boolean; done: boolean; used: number[]; next: string[]; error: string }>
          change(t => ({
            ...(v.question ? { meant: v.question, sources: v.sources ?? [], heard: v.heard ?? null, sifted: v.sifted === true, note: v.note ?? '' } : {}),
            ...(v.text ? { text: t.text + v.text, thinking: false } : {}),
            ...(v.thinking ? { thinking: true } : {}),
            ...(v.done ? { done: true, used: v.used ?? [] } : {}),
            ...(v.next ? { next: v.next } : {}),
            ...(v.error ? { error: v.error, done: true } : {}),
          }))
        }
      }
      change(t => ({ done: true, error: t.error || (t.text ? '' : 'There was no answer.') }))
    } catch (e) {
      if (!mine.signal.aborted) change(() => ({ done: true, error: wrong(e) }))
    }
  }, [])
  const clear = useCallback(() => { stop.current?.abort(); setTurns([]) }, [])
  const halt = useCallback(() => { stop.current?.abort(); change(() => ({ done: true })) }, [])
  return { turns, ask, clear, halt }
}

export function AskView({ turns, ask, halt, wide }: { turns: Turn[]; ask: (q: string) => void; halt: () => void; /** Where the web is asked, too. */ wide: WebOf | null }) {
  const [seen, setSeen] = useState<Source | null>(null)
  const [over, setOver] = useState(0)
  const now = turns[turns.length - 1]
  const box = useRef<HTMLDivElement>(null)
  const c = config.use()
  useEffect(() => { setSeen(null) }, [turns.length])
  // follows the words as they come, unless the user scrolled up
  useEffect(() => {
    const b = box.current
    if (b && b.scrollHeight - b.scrollTop - b.clientHeight < 160) b.scrollTop = b.scrollHeight
  }, [now?.text, now?.next.length])
  useEffect(() => { const b = box.current; if (b) b.scrollTop = b.scrollHeight }, [turns.length])

  if (!c?.llm.on || !c.llm.model) return <NoModel />
  if (!now) return <Start ask={ask} wide={wide} />
  const named = now.done && now.used.length ? now.sources.filter(s => now.used.includes(s.n)) : now.sources
  const mine = named.filter(s => 'item' in s).length, theirs = named.length - mine
  const open = (s: Source) => void ('web' in s ? app.openAddress(s.web.url) : app.open(s.item.id, 'open', now.q))
  const cite = (t: Turn) => (n: number) => {
    const s = t.sources.find(x => x.n === n)
    return <button type="button" className="cite" title={s && ('web' in s ? s.web.title : s.item.title)} onMouseEnter={() => setOver(n)} onMouseLeave={() => setOver(0)} onClick={() => { if (s) setSeen(s) }}>{n}</button>
  }
  return (
    <div className="cols talk">
      <div className="ans" ref={box}>
        {turns.map((t, n) => (
          <section key={n} className={t === now ? 'now' : 'before'}>
            {(turns.length > 1 || t !== now) && <h3>{t.q}</h3>}
            {t.note && <p className="aside"><Glyph of="warn" size={15} />{t.note}</p>}
            <div aria-live={t === now ? 'polite' : undefined}><Written text={t.text} cite={cite(t)} /></div>
            {!t.done && !t.text && <p className="wait"><Eyes size={26} />{t.sources.length ? `${t.thinking ? 'Thinking about' : 'Reading'} ${many(t.sources.length, t.web ? 'source' : 'item')}` : t.web ? 'Looking here and on the web' : 'Looking'}<span className="dots" /></p>}
            {t.error && <p className="error"><Glyph of="warn" size={17} />{t.error}</p>}
          </section>
        ))}
        {!now.done && now.text && <button type="button" className="btn quiet" onClick={halt}><Glyph of="stop" size={14} />Stop</button>}
        {now.done && now.next.length > 0 && <div className="next">{now.next.map(q => <button type="button" key={q} onClick={() => ask(q)}>{q}</button>)}</div>}
      </div>
      <div className="srcs">
        {seen ? (
          <>
            <button type="button" className="backto" onClick={() => setSeen(null)}><Glyph of="left" size={14} />All sources</button>
            {'web' in seen
              ? <Page p={seen.web} words={[]} small><div className="acts"><button type="button" className="btn p" onClick={() => open(seen)}>Open</button></div></Page>
              : <Preview hit={seen} words={[]} small>{seen.item.open && <div className="acts"><button type="button" className="btn p" onClick={() => open(seen)}>Open</button></div>}</Preview>}
          </>
        ) : (
          <>
            <h4>{now.done ? (named.length ? `From ${[mine && many(mine, 'of your items', 'of your items'), theirs && many(theirs, 'page of the web', 'pages of the web')].filter(Boolean).join(' and ')}` : 'No sources') : now.sources.length ? `Reading ${many(now.sources.length, now.web ? 'source' : 'item')}` : ''}</h4>
            {named.map(s => (
              <button type="button" key={s.n} className={`row ${over === s.n ? 'on' : ''}`} onClick={() => setSeen(s)} onDoubleClick={() => open(s)}>
                {'web' in s ? <Site of={s.web.site} /> : <Face hit={s} />}
                <span className="lines">
                  <span className="l1"><b>{'web' in s ? s.web.title : s.item.title}</b><span className="cite">{s.n}</span></span>
                  <span className="l2">{'web' in s ? [s.web.site, s.web.date && when(new Date(`${s.web.date}T12:00`).getTime()), s.web.item !== undefined && 'kept here'].filter(Boolean).join(' · ') : [s.place.slice(0, 2).join(', '), when(s.item.created ?? s.item.modified ?? s.item.added), where(s.item, s.source_name)].filter(Boolean).join(' · ')}</span>
                </span>
              </button>
            ))}
          </>
        )}
      </div>
    </div>
  )
}

function NoModel() {
  return (
    <div className="blank">
      <Eyes size={64} />
      <h3>Crowler can answer questions from your own things</h3>
      <p>It needs a language model for that: one that runs on this computer with Ollama, or one of a service such as OpenAI or OpenRouter.</p>
      <button type="button" className="btn p" onClick={() => void app.settings('answers')}>Choose a model</button>
    </div>
  )
}

const IDEAS = ['What did I agree to this week?', 'When does my lease end?', 'Which documents mention a deadline?']
function Start({ ask, wide }: { ask: (q: string) => void; wide: WebOf | null }) {
  return (
    <div className="blank">
      <Eyes size={64} />
      <h3>Ask about anything in your files, mail and messages</h3>
      <p>The answer names the items it comes from, so that you can check it.{wide && (wide.out ? ` It looks on the web as well: your question goes to ${wide.who.host}, and what is found here does not.` : ' It looks into the web pages kept here as well.')}</p>
      <div className="next">{IDEAS.map(q => <button type="button" key={q} onClick={() => ask(q)}>{q}</button>)}</div>
    </div>
  )
}

/** Where answers are written, for the line at the bottom. */
export function answeredBy(): { here: boolean; name: string } {
  const l = config.now?.llm
  if (!l) return { here: true, name: '' }
  const here = /^https?:\/\/(localhost|127\.|\[::1\])/.test(l.base_url)
  const name = ({ ollama: 'Ollama', vllm: 'vLLM', openai: 'OpenAI', openrouter: 'OpenRouter' } as Record<string, string>)[l.service] ?? l.model
  return { here, name }
}
