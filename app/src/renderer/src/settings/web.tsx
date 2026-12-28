import { useState } from 'react'
import type { Config, WebSearch, WebSeen } from '@shared/types'
import { app, arrived, config, post, set, wrong } from '../lib/app'
import { keyOf, keys, many } from '../lib/say'
import { Glyph } from '../parts/glyphs'
import { Count, Field, Group, Pick, Row, Secret, Toggle } from './fields'

/** Where Naget hands out its keys. */
const KEYS_PAGE = 'https://naget.com/developer/keys'
const FIRST: WebSearch[] = [
  { key: 'w', name: 'Wikipedia', url: 'https://en.wikipedia.org/w/index.php?search={q}' },
  { key: 'm', name: 'Maps', url: 'https://www.openstreetmap.org/search?query={q}' },
  { key: 'd', name: 'DuckDuckGo', url: 'https://duckduckgo.com/?q={q}' },
]

/** Searching the web: from Crowler itself, and in the browser. */
export function Web() {
  const c = config.use()
  const [tried, setTried] = useState<{ said?: string; bad?: string; busy?: boolean }>({})
  if (!c) return null
  const w = c.web, webs = c.web_searches, answers = c.llm.on && !!c.llm.model
  const put = (p: Partial<Config['web']>) => { setTried({}); void set({ web: p }) }
  const own = (i: number, p: Partial<WebSearch>) => void set({ web_searches: webs.map((x, k) => (k === i ? { ...x, ...p } : x)) })
  const test = async () => {
    setTried({ busy: true })
    await arrived()
    try {
      const { pages, took } = await post<WebSeen>('/v1/web', { text: 'why the sky is blue' })
      setTried({ said: `${many(pages.length, 'page')} found${took ? ` after ${(took / 1000).toFixed(1)} seconds` : ''}, the first on ${pages[0]?.site ?? 'no site'}.` })
    } catch (e) { setTried({ bad: wrong(e) }) }
  }
  return (
    <>
      <p className="hint">Crowler can search the web as well as your own things. It asks <button type="button" className="link" onClick={() => void app.openAddress('https://naget.com')}>Naget</button> for that, a search engine for the web, which reads the best pages and picks what answers you.</p>
      <Group>
        <Row name="Search the web with Naget" hint={<>With {keys(keyOf('web'))} in the search window</>}><Toggle on={w.on} set={on => put({ on })} label="Search the web with Naget" /></Row>
        {w.on && (
          <>
            <Row name="How thoroughly" hint={w.depth === 'fast' ? 'It only looks into Naget’s own index' : 'It also reads the best pages, which takes a few seconds'}><Pick label="How thoroughly" now={w.depth === 'fast' ? 'fast' : 'balanced'} set={depth => put({ depth })} of={[['balanced', 'Balanced'], ['fast', 'Fast']]} /></Row>
            <Row name="Pages to find"><Count label="Pages to find" now={w.pages} set={pages => put({ pages })} min={1} max={50} /></Row>
            <Row name="Your key" hint={<>Without one there are a few free searches a day, which everyone in your network shares. <button type="button" className="link" onClick={() => void app.openAddress(KEYS_PAGE)}>Get a key</button></>}><Secret name={w.key || 'naget'} label="Key for Naget" onSet={() => put({ key: w.key || 'naget' })} /></Row>
            <Row name="Look on the web for answers, too" hint={answers ? 'Naget gets your question as it stands, typed or picked from the suggested ones. Nothing that was found here goes along' : 'This needs a language model: choose one under Answers'} dim={!answers}><Toggle on={c.ask.web} set={web => void set({ ask: { web } })} label="Look on the web for answers, too" disabled={!answers} /></Row>
            <Row name="Let AI assistants search the web" hint={c.assistants.on ? 'What they look for goes to Naget. Most have a web search of their own' : 'This needs an assistant: let one in under AI assistants'} dim={!c.assistants.on}><Toggle on={c.assistants.web} set={web => void set({ assistants: { web } })} label="Let AI assistants search the web" disabled={!c.assistants.on} /></Row>
            <Row name="Try it" hint={tried.bad ? <span className="bad">{tried.bad}</span> : tried.said ?? 'Looks for one thing that has nothing to do with you'}><button type="button" className="btn" disabled={!!tried.busy} onClick={() => void test()}>{tried.busy ? 'Looking…' : 'Try'}</button></Row>
          </>
        )}
        <p className="tellwhere away"><Glyph of="open" size={15} />{w.on ? 'What you look for goes to naget.com when you ask for the web, never while you type. Nothing from your files and accounts goes along.' : 'While this is off, nothing goes to naget.com.'}</p>
      </Group>
      <Group title="Searches that open in your browser" end={<button type="button" className="btn" onClick={() => void set({ web_searches: [...webs, { key: '', name: '', url: '' }] })}><Glyph of="plus" size={14} />Add</button>} hint={<>Type the short word first: <code>w lisbon</code> looks up Lisbon where you say. <code>{'{q}'}</code> stands for your words.</>}>
        {webs.map((x, i) => (
          <div className="cat" key={i}>
            <Field label="Short word" now={x.key} set={key => own(i, { key: key.replace(/\s/g, '') })} hint="w" />
            <Field label="Name" now={x.name} set={name => own(i, { name })} hint="Wikipedia" />
            <Field label="Address" now={x.url} set={url => own(i, { url })} hint="https://en.wikipedia.org/w/index.php?search={q}" wide mono />
            <button type="button" className="icbtn" aria-label={`Take out ${x.name}`} onClick={() => void set({ web_searches: webs.filter((_, k) => k !== i) })}><Glyph of="close" size={14} /></button>
          </div>
        ))}
        {!webs.length && <div className="does pad"><button type="button" className="btn quiet" onClick={() => void set({ web_searches: FIRST })}>Start with Wikipedia, maps and DuckDuckGo</button></div>}
      </Group>
    </>
  )
}
