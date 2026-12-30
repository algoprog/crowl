import { type ReactNode, useCallback, useEffect, useState } from 'react'
import type { Assistant, Assistants as All, Group as Tab, Told } from '@shared/types'
import { app, config, get, post, set, trouble, useTold, webOf } from '../lib/app'
import { GROUPS, ago } from '../lib/say'
import { Icon } from '../parts/bits'
import { Glyph } from '../parts/glyphs'
import { Each, Group, Row, Toggle } from './fields'

/** What an assistant did, after its name. */
const DID: Record<string, (what: string, found: number | null) => string> = {
  search: (what, found) => `searched for ${what.startsWith('like “') ? `things ${what}` : `“${what}”`}: ${found ? `${found.toLocaleString()} given` : 'nothing found'}`,
  read: what => `read “${what}”`,
  view: what => `looked at “${what}”`,
  grep: (what, found) => `looked for lines with “${what}”: ${found ? `${found.toLocaleString()} given` : 'none found'}`,
  sources: () => 'asked what there is',
  collections: () => 'asked which collections there are',
  set_collection: what => `set up the collection “${what}”`,
  remove_collection: what => `removed the collection “${what}”`,
  search_web: (what, found) => `searched the web for “${what}”: ${found ? `${found.toLocaleString()} given` : 'nothing found'}`,
}
const TABS = Object.entries(GROUPS) as [Tab, string][]
const tabOf = (name: string) => TABS.find(t => t[1] === name)![0]

export function Assistants() {
  const c = config.use()
  const [all, setAll] = useState<All | null>(null), [busy, setBusy] = useState(''), [fresh, setFresh] = useState<string[]>([])
  const look = useCallback(() => { get<All>('/v1/assistants').then(setAll, trouble) }, [])
  // one may be installed, or changed by hand, while this window is in the back
  useEffect(() => { look(); addEventListener('focus', look); return () => removeEventListener('focus', look) }, [look])
  useTold(useCallback((t: Told) => { if (t.what === 'assistants') look() }, [look]))
  if (!c || !all) return null
  const { on, find, collections, web } = c.assistants, pages = webOf(c)
  const hook = (a: Assistant, to: 'connect' | 'disconnect') => {
    setBusy(a.id)
    void post<All>(`/v1/assistants/${a.id}`, { do: to }).then(s => { setAll(s); setFresh(to === 'connect' ? [...fresh, a.id] : fresh.filter(id => id !== a.id)) }, trouble).finally(() => setBusy(''))
  }
  const { command, args } = all.start
  const line = [command, ...args].map(w => (/\s/.test(w) ? `"${w}"` : w)).join(' ')
  const file = `{\n  "mcpServers": {\n    "crowler": { "command": ${JSON.stringify(command)}, "args": [${args.map(a => JSON.stringify(a)).join(', ')}] }\n  }\n}`
  return (
    <>
      <Group hint="Assistants such as Claude and Codex can use Crowler to find things on this computer and in your accounts. They can search, read what they find, look at its pictures, and find lines in your files. They change none of your things.">
        <Row name="Let AI assistants search with Crowler" hint="What an assistant reads here goes to whoever runs its model, as with everything you show it"><Toggle on={on} set={on => void set({ assistants: { on } })} label="Let AI assistants search with Crowler" /></Row>
        <Row name="Let them set up collections" hint="Ask one to put a folder or a website into a collection, and it does. It may also change and remove collections, but none of your files" dim={!on}><Toggle on={collections} set={collections => void set({ assistants: { collections } })} label="Let them set up collections" disabled={!on} /></Row>
        <Row name="Let them search the web" hint={pages.out ? `With ${pages.who.name}, which then gets what they look for. Most assistants have a web search of their own` : pages.here ? 'Only in the pages kept on this computer, while web search is off' : 'This needs web search: switch it on under Web search'} dim={!on || !pages.any}><Toggle on={web} set={web => void set({ assistants: { web } })} label="Let them search the web" disabled={!on || !pages.any} /></Row>
      </Group>
      <Group title="On this computer" hint={all.here.length > 0 && 'Connecting adds Crowler to the tools in an assistant’s settings, and changes nothing else there.'}>
        {all.here.map(a => (
          <Row key={a.id} name={a.name} dim={a.state !== 'connected'} face={<Icon source={a.id} kind="session" size={30} />} hint={<Stands a={a} fresh={fresh.includes(a.id)} open={on} />}>
            {a.state === 'connected'
              ? <button type="button" className="btn quiet" disabled={busy !== ''} aria-label={`Disconnect ${a.name}`} onClick={() => hook(a, 'disconnect')}>Disconnect</button>
              : a.state !== 'unreadable' && <button type="button" className="btn" disabled={busy !== ''} aria-label={`Connect ${a.name}`} onClick={() => hook(a, 'connect')}>{busy === a.id ? 'Connecting…' : 'Connect'}</button>}
          </Row>
        ))}
        {!all.here.length && <p className="none">None was found that Crowler can connect by itself. Any other can be connected by hand, as it says below.</p>}
      </Group>
      <Group title="What they may find" hint="Mail and messages are closed to them at first. Other people write those, and what they write could try to give your assistant orders. An assistant that may run programs on this computer can open your files without Crowler, too.">
        <div className="pad"><Each label="What they may find" of={TABS.map(t => t[1])} on={n => find[tabOf(n)] !== false} turn={(n, on) => void set({ assistants: { find: { [tabOf(n)]: on } } })} /></div>
      </Group>
      <Group title="What they asked for lately" hint="Only you see this. It is gone when Crowler ends.">
        {all.asked.length > 0 ? <ul className="asked">{all.asked.map((a, i) => <li key={`${a.at} ${i}`}><span><b>{a.who}</b> {(DID[a.tool] ?? (() => a.tool))(a.what, a.found)}</span><small>{ago(a.at)}</small></li>)}</ul> : <p className="none">Nothing yet.</p>}
      </Group>
      <Group title="Any other assistant" hint="Most can use tools that speak MCP. Add one with this command, or put the text below into its file.">
        <Taken text={line} name="the command" />
        <Taken text={file} name="the text" />
      </Group>
    </>
  )
}

/** How one stands, and what is next. */
function Stands({ a, fresh, open }: { a: Assistant; fresh: boolean; open: boolean }): ReactNode {
  if (a.state === 'unreadable') return <span className="bad"><Glyph of="warn" size={13} /> Its settings in {a.file} cannot be read: {a.error}</span>
  if (a.state === 'other') return <>It starts a Crowler from somewhere else. Connect it again to use this one.</>
  if (a.state === 'ready') return <>Not connected</>
  if (!open) return <span className="wait">Connected, but assistants are switched off above</span>
  return fresh ? <>Connected. Start it anew, then ask it for something of yours, such as “find my lease with Crowler”.</> : <>Connected</>
}

/** Words to take along to another program. */
function Taken({ text, name }: { text: string; name: string }) {
  const [done, setDone] = useState(false)
  useEffect(() => { if (!done) return; const t = setTimeout(() => setDone(false), 1800); return () => clearTimeout(t) }, [done])
  return (
    <div className="taken">
      <pre>{text}</pre>
      <button type="button" className="icbtn" aria-label={done ? 'Copied' : `Copy ${name}`} title={done ? 'Copied' : `Copy ${name}`} onClick={() => void app.copy(text).then(() => setDone(true), trouble)}><Glyph of={done ? 'check' : 'copy'} size={15} /></button>
    </div>
  )
}
