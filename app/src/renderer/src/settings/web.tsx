import { useState } from 'react'
import type { Config, Searcher, WebSearch, WebSeen } from '@shared/types'
import { arrived, config, post, set, webOf, wrong } from '../lib/app'
import { keyOf, keys, many } from '../lib/say'
import { SEARCHERS } from '../lib/searchers'
import { Glyph } from '../parts/glyphs'
import { Count, Field, Group, Pick, Row, Toggle } from './fields'
import { Account, useAccount } from './naget'
import { Topics } from './topics'

const FIRST: WebSearch[] = [
  { key: 'w', name: 'Wikipedia', url: 'https://en.wikipedia.org/w/index.php?search={q}' },
  { key: 'm', name: 'Maps', url: 'https://www.openstreetmap.org/search?query={q}' },
  { key: 'g', name: 'Google', url: 'https://www.google.com/search?q={q}' },
  { key: 'b', name: 'Brave', url: 'https://search.brave.com/search?q={q}' },
  { key: 'd', name: 'DuckDuckGo', url: 'https://duckduckgo.com/?q={q}' },
]
const ALL = Object.entries(SEARCHERS) as [Searcher, (typeof SEARCHERS)[Searcher]][]

/** Searching the web: from Crowler itself, with the service that knows it, in pages kept here, and in the browser. */
export function Web() {
  const c = config.use()
  const [tried, setTried] = useState<{ said?: string; bad?: string; busy?: boolean }>({}), [account, look] = useAccount()
  if (!c) return null
  const w = c.web, where = webOf(c), { who } = where, naget = w.with === 'naget', webs = c.web_searches, answers = c.llm.on && !!c.llm.model
  const put = (p: Partial<Config['web']>) => { setTried({}); void set({ web: p }) }
  const own = (i: number, p: Partial<WebSearch>) => void set({ web_searches: webs.map((x, k) => (k === i ? { ...x, ...p } : x)) })
  const test = async () => {
    setTried({ busy: true })
    await arrived()
    try {
      const { pages, took, note } = await post<WebSeen>('/v1/web', { text: 'why the sky is blue', person: true })
      setTried(note ? { bad: note } : { said: `${many(pages.length, 'page')} found${took ? ` after ${(took / 1000).toFixed(1)} seconds` : ''}, the first on ${pages[0]?.site ?? 'no site'}.` })
    } catch (e) { setTried({ bad: wrong(e) }) }
  }
  return (
    <>
      <p className="hint">Crowler can search the web as well as your own things. It asks a service for that, and only when you say so.</p>
      <Group title="Services">
        <div className="tiles services" role="radiogroup" aria-label="Who searches the web">
          {ALL.map(([id, s]) => <button type="button" role="radio" key={id} aria-checked={w.with === id} className={w.with === id ? 'on' : ''} onClick={() => { if (w.with !== id) put({ with: id }) }}><span><b>{s.name}</b><small>Up to {s.most} pages</small></span></button>)}
        </div>
        {naget ? <Account a={account} look={look} /> : <Row name={`Read from the page ${who.name} shows to a browser`} hint={`Crowler opens it out of sight, one page for each search, and without an account of yours. ${who.name} asks programs to stay away from it, and may ask whether you are a person: you are then shown the page to answer that. When it looks different one day, it may take a new version of Crowler to read it`} />}
      </Group>
      <Group title="On the web">
        <Row name="Search the web" hint={<>With {keys(keyOf('web'))} in the search window{naget && account && !account.key && '. Without an account there are a few free searches a day, which everyone in your network shares'}</>}><Toggle on={w.on} set={on => put({ on })} label="Search the web" /></Row>
        {w.on && (
          <>
            {naget && <Row name="How thoroughly" hint={w.depth === 'fast' ? 'It only looks into Naget’s own index' : 'It also reads the best pages, which takes a few seconds'}><Pick label="How thoroughly" now={w.depth === 'fast' ? 'fast' : 'balanced'} set={depth => put({ depth })} of={[['balanced', 'Balanced'], ['fast', 'Fast']]} /></Row>}
            <Row name="Pages to find"><Count label="Pages to find" now={Math.min(w.pages, who.most)} set={pages => put({ pages })} min={1} max={who.most} /></Row>
            <Row name="Try it" hint={tried.bad ? <span className="bad">{tried.bad}</span> : tried.said ?? 'Looks for one thing that has nothing to do with you'}><button type="button" className="btn" disabled={!!tried.busy} onClick={() => void test()}>{tried.busy ? 'Looking…' : 'Try'}</button></Row>
          </>
        )}
        {where.any && (
          <>
            <Row name="Look on the web for answers, too" hint={!answers ? 'This needs a language model: choose one under Answers' : w.on ? `${who.name} gets your question as it stands, typed or picked from the suggested ones. Nothing that was found here goes along` : 'Only in the pages kept here, while web search is off. Nobody hears of your question'} dim={!answers}><Toggle on={c.ask.web} set={web => void set({ ask: { web } })} label="Look on the web for answers, too" disabled={!answers} /></Row>
            <Row name="Let AI assistants search the web" hint={!c.assistants.on ? 'This needs an assistant: let one in under AI assistants' : w.on ? `What they look for goes to ${who.name}. Most have a web search of their own` : 'Only in the pages kept here, while web search is off'} dim={!c.assistants.on}><Toggle on={c.assistants.web} set={web => void set({ assistants: { web } })} label="Let AI assistants search the web" disabled={!c.assistants.on} /></Row>
          </>
        )}
        <p className="tellwhere away"><Glyph of="open" size={15} />{w.on ? `What you look for goes to ${who.host} when you ask for the web, never while you type. Nothing from your files and accounts goes along.` : 'While this is off, nobody hears what you look for.'}</p>
      </Group>
      <Topics a={account} signed={look} />
      <Group title="Searches that open in your browser" end={<button type="button" className="btn" onClick={() => void set({ web_searches: [...webs, { key: '', name: '', url: '' }] })}><Glyph of="plus" size={14} />Add</button>} hint={<>Type the short word first: <code>w lisbon</code> looks up Lisbon where you say. <code>{'{q}'}</code> stands for your words.</>}>
        {webs.map((x, i) => (
          <div className="cat" key={i}>
            <Field label="Short word" now={x.key} set={key => own(i, { key: key.replace(/\s/g, '') })} hint="w" />
            <Field label="Name" now={x.name} set={name => own(i, { name })} hint="Wikipedia" />
            <Field label="Address" now={x.url} set={url => own(i, { url })} hint="https://en.wikipedia.org/w/index.php?search={q}" wide mono />
            <button type="button" className="icbtn" aria-label={`Take out ${x.name}`} onClick={() => void set({ web_searches: webs.filter((_, k) => k !== i) })}><Glyph of="close" size={14} /></button>
          </div>
        ))}
        {!webs.length && <div className="does pad"><button type="button" className="btn quiet" onClick={() => void set({ web_searches: FIRST })}>Start with Wikipedia, maps, Google, Brave and DuckDuckGo</button></div>}
      </Group>
    </>
  )
}
