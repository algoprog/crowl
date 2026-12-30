import { type ReactNode, useCallback, useEffect, useRef, useState } from 'react'
import { createRoot } from 'react-dom/client'
import type { Told } from '@shared/types'
import { app, config, engine, load, settled, troubles, useLook, useTold } from '../lib/app'
import { Guard } from '../parts/bits'
import { Eyes, Glyph } from '../parts/glyphs'
import '../style/base.css'
import '../style/settings.css'
import { About } from './about'
import { Assistants } from './assistants'
import { Collections } from './collections'
import { Look } from './looks'
import { Answers } from './models'
import { Everything, Own, Storage } from './more'
import { Accounts, Sites } from './online'
import { Order } from './order'
import { PrivateCollections } from './private'
import { Apps, Browsers, Files, Overview } from './sources'
import { Web } from './web'
import { Welcome } from './welcome'

type Part = 'sources' | 'files' | 'apps' | 'browsers' | 'accounts' | 'sites' | 'collections' | 'look' | 'ranking' | 'answers' | 'web' | 'assistants' | 'own' | 'index' | 'all' | 'about'
const PARTS: [Part, Glyph, string][] = [
  ['sources', 'search', 'What is searched'], ['files', 'folder', 'Files'], ['apps', 'app', 'Apps'], ['browsers', 'page', 'Browsers'], ['accounts', 'contact', 'Accounts'], ['sites', 'bookmark', 'Websites'], ['collections', 'stack', 'Collections'],
  ['look', 'look', 'Look and keys'], ['ranking', 'sliders', 'Order of results'], ['answers', 'ask', 'Answers'], ['web', 'web', 'Web search'], ['assistants', 'session', 'AI assistants'], ['own', 'star', 'Own actions'],
  ['index', 'list', 'Index and privacy'], ['all', 'gear', 'All settings'], ['about', 'again', 'About and updates'],
]
/** Where a new group of parts begins. */
const GAPS: Part[] = ['look', 'index']

function Settings() {
  useLook()
  const [part, setPart] = useState(location.hash.slice(1) || 'sources')
  const go = useCallback((p: string) => { history.replaceState(null, '', `#${p}`); setPart(p) }, [])
  useTold(useCallback((t: Told) => { if (t.what === 'go') go(t.value) }, [go]))
  const page = useRef<HTMLDivElement>(null)
  // "apps/downloads", "welcome/2": the part, and the place in it
  const [name, place] = part.split('/')
  useEffect(() => { if (!place) page.current?.scrollTo(0, 0) }, [name, place])
  const ready = config.use() !== null, bad = troubles.use().at(-1), e = engine.use()
  if (name === 'welcome') return ready ? <Welcome at={Number(place) || 0} to={n => go(`welcome/${n}`)} done={then => { if (then === 'settings') go('sources'); else void app.search() }} /> : <Wait error={e.error} />
  const now = PARTS.find(p => p[0] === name) ?? PARTS[0]!
  const PAGES: Record<Part, () => ReactNode> = { sources: () => <Overview go={go} />, files: () => <Files />, apps: () => <Apps place={place} />, browsers: () => <Browsers />, accounts: () => <Accounts go={go} />, sites: () => <Sites />, collections: () => <><Collections go={go} /><PrivateCollections /></>, look: () => <Look />, ranking: () => <Order />, answers: () => <Answers />, web: () => <Web />, assistants: () => <Assistants />, own: () => <Own />, index: () => <Storage />, all: () => <Everything />, about: () => <About /> }
  return (
    <div className="prefs">
      <nav>
        <div className="grab" />
        <div className="brand"><Eyes size={30} /><b>Crowler</b></div>
        {PARTS.map(([id, glyph, name]) => <button type="button" key={id} aria-current={now[0] === id ? 'page' : undefined} className={GAPS.includes(id) ? 'gap' : ''} onClick={() => go(id)}><Glyph of={glyph} size={17} />{name}</button>)}
      </nav>
      <main>
        <div className="grab" />
        <h1>{now[2]}</h1>
        <div className="page" ref={page}><div className={`in ${now[0]}`} key={now[0]}>{ready ? <Guard of={now[0]}>{PAGES[now[0]]()}</Guard> : <Wait error={e.error} />}</div></div>
        {bad && <div className="trouble" role="alert"><Glyph of="warn" size={16} /><span>{bad}</span><button type="button" className="icbtn" aria-label="Put away" onClick={() => settled(bad)}><Glyph of="close" size={14} /></button></div>}
      </main>
    </div>
  )
}

const Wait = ({ error }: { error: string }) => <div className="waiting"><Eyes size={64} /><p>{error || 'One moment'}</p></div>

void load()
createRoot(document.getElementById('root')!).render(<Guard><Settings /></Guard>)
