import { useCallback, useEffect, useState } from 'react'
import type { Told } from '@shared/types'
import { app, config, KEYS_HINT, set, status, useTold } from '../lib/app'
import { keys } from '../lib/say'
import { Icon } from '../parts/bits'
import { Eyes, Glyph } from '../parts/glyphs'
import { Group, Keys, Row, Toggle } from './fields'
import { ModelState } from './models'
import { Allow, turn, useSources } from './sources'

const STEPS = ['Hello', 'What to search', 'Meaning', 'Your key'] as const

/** The first steps: what to look through, the model, and the key that opens Crowl. The window's address says which one is
 *  shown, so that it goes on there when Crowl has to be started again for a permission. */
export function Welcome({ at, to, done }: { at: number; to: (n: number) => void; done: (then: 'settings' | 'search') => void }) {
  const n = Math.min(at, STEPS.length - 1), last = n === STEPS.length - 1
  const end = (then: 'settings' | 'search') => { void app.welcomed(); done(then) }
  return (
    <div className="welcome">
      <div className="grab" />
      <div className="step" key={n}>
        {n === 0 && <Hello />}
        {n === 1 && <Places />}
        {n === 2 && <Model />}
        {n === 3 && <Key />}
      </div>
      <footer>
        {n > 0 ? <button type="button" className="btn quiet" onClick={() => to(n - 1)}>Back</button> : <button type="button" className="btn quiet" onClick={() => end('settings')}>I will set it up myself</button>}
        <ol aria-label="Steps">{STEPS.map((s, i) => <li key={s} aria-current={i === n ? 'step' : undefined} className={i === n ? 'on' : i < n ? 'past' : ''} title={s} />)}</ol>
        <button type="button" className="btn p" autoFocus onClick={() => (last ? end('search') : to(n + 1))}>{last ? 'Start searching' : 'Go on'}</button>
      </footer>
    </div>
  )
}

function Hello() {
  const [look, setLook] = useState(0)
  useEffect(() => { const f = (e: PointerEvent) => setLook((e.clientX / innerWidth - 0.5) * 2.4); addEventListener('pointermove', f); return () => removeEventListener('pointermove', f) }, [])
  return (
    <div className="hello">
      <Eyes size={148} look={look} />
      <h1>Crowl finds it for you</h1>
      <p>Files, messages, mail, web pages and pictures, all in one place. Search by a word you remember, by what it was about, or by what it looks like.</p>
      <ul>
        <li><Glyph of="lock" size={18} />Everything is read and kept on this computer.</li>
        <li><Glyph of="check" size={18} />Nothing is read before you have chosen. Crowl never changes anything.</li>
        <li><Glyph of="clock" size={18} />New things come in by themselves, while your computer has nothing better to do.</li>
      </ul>
    </div>
  )
}

function Places() {
  const s = useSources(), c = config.use()
  if (!s || !c) return null
  const here = s.filter(x => x.access.state !== 'absent' && x.sort !== 'pages' && x.id !== 'downloads')
  const apps = here.filter(x => x.sort === 'app'), sessions = here.filter(x => x.sort === 'session'), browsers = here.filter(x => x.sort === 'browser')
  const tiles = (of: typeof here) => <div className="tiles small">{of.map(x => <button type="button" key={x.id} role="switch" aria-checked={x.on} className={x.on ? 'on' : ''} title={x.about} onClick={() => turn(x, !x.on)}><Icon source={x.id} kind="app" size={24} /><span><b>{x.name}</b></span>{x.on ? <Glyph of="check" size={15} bold /> : x.access.state === 'needs' ? <Glyph of="lock" size={13} /> : null}</button>)}</div>
  return (
    <>
      <h1>What should Crowl search?</h1>
      <p>Click what you want found. All of it can be changed later, and accounts such as Slack, Gmail or GitHub are added in the settings.</p>
      <Group title="Folders" end={<button type="button" className="btn" onClick={() => void app.folders().then(f => { if (f.length) void set({ files: { folders: [...new Set([...c.files.folders, ...f])] } }) })}><Glyph of="plus" size={14} />Add a folder</button>}>
        <div className="words still">{c.files.folders.map(f => <span key={f} className="wd"><Glyph of="folder" size={14} />{f}<button type="button" aria-label={`Take out ${f}`} onClick={() => void set({ files: { folders: c.files.folders.filter(x => x !== f) } })}><Glyph of="close" size={11} bold /></button></span>)}</div>
      </Group>
      {apps.length > 0 && <Group title="Apps">{tiles(apps)}</Group>}
      {browsers.length > 0 && <Group title="Browsers: history and bookmarks">{tiles(browsers)}</Group>}
      {sessions.length > 0 && <Group title="AI sessions">{tiles(sessions)}</Group>}
      <Allow of={here.filter(x => x.on)} />
    </>
  )
}

function Model() {
  const s = status.use()
  return (
    <>
      <h1>Find by meaning, and by picture</h1>
      <p>A small model on this computer lets you find things without knowing the words: “the place by the sea” finds the booking, “a cat on a red sofa” finds the photo. It is downloaded once, about 360 MB.</p>
      <Group><ModelState first /></Group>
      <p className="hint">{s?.model.missing.length ? 'You can go on in the meantime, or leave it: Crowl then finds by words, and you can switch this on later.' : 'It is here. You can go on.'}</p>
    </>
  )
}

function Key() {
  const c = config.use(), [seen, setSeen] = useState(false)
  useTold(useCallback((t: Told) => { if (t.what === 'shown') setSeen(true) }, []))
  if (!c) return null
  const k = c.look.shortcut
  return (
    <div className="hello">
      <div className="bigkeys">{k ? keys(k).split(/(?<=[⌘⌃⌥⇧])|\+/).map((x, i) => <kbd key={i}>{x}</kbd>) : <kbd>None</kbd>}</div>
      <h1>{seen ? 'That is it' : 'Press these keys, anywhere'}</h1>
      <p>{seen ? 'Whatever you are doing, these keys bring Crowl up, and Escape puts it away.' : 'They open Crowl over whatever you are doing. Try them now.'}</p>
      <Group>
        <Row name="Other keys" hint={KEYS_HINT}><Keys label="Open Crowl" now={k} plain="Alt+Space" set={shortcut => void set({ look: { shortcut } })} everywhere /></Row>
        <Row name="Start Crowl when I log in"><Toggle on={c.look.start_at_login} set={start_at_login => void set({ look: { start_at_login } })} label="Start when I log in" /></Row>
      </Group>
    </div>
  )
}
