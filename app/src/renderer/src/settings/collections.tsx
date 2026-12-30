import { type FormEvent, type ReactNode, useCallback, useEffect, useState } from 'react'
import type { Collected, Collection, Config, Kind, Offer, Told } from '@shared/types'
import { Kept, api, app, config, get, set, trouble, useTold } from '../lib/app'
import { EVERYTHING, above, laidOut, pathOf } from '../lib/collections'
import { KINDS, isPrivate, many, named } from '../lib/say'
import { Glyph } from '../parts/glyphs'
import { Choose, Count, Each, Field, Group, Pick, Row, Some, Sure, Toggle, Words } from './fields'
import { Drawn, Places, both, list, useSources } from './sources'

// ---- all of them, kept fresh while the page looks at them

const all = new Kept<Collected[] | null>(null)
let asked = 0
function look(): void {
  const mine = ++asked
  get<Collected[]>('/v1/collections').then(c => { if (mine === asked) all.set(c) }, trouble)
}
let soon: ReturnType<typeof setTimeout> | undefined
const heard = (t: Told) => { if (t.what === 'status' || t.what === 'settings' || t.what === 'index') { clearTimeout(soon); soon = setTimeout(look, 150) } }
export function useCollections(): Collected[] | null {
  const c = all.use(), reading = c?.some(x => x.reading) ?? false
  useEffect(look, [])
  useTold(heard)
  useEffect(() => { if (!reading) return; const t = setInterval(look, 1000); return () => clearInterval(t) }, [reading])
  return c
}

type Own = Collection['settings']
/** What changes: a list as a whole, a setting by itself. `null` takes one back, so that it is as for all again. */
type Change = Partial<Omit<Collection, 'id' | 'settings'>> & { settings?: { [G in keyof Own]?: { [K in keyof NonNullable<Own[G]>]?: NonNullable<Own[G]>[K] | null } } }
export const change = (id: string, p: Change) => void api<Collected>('PATCH', `/v1/collections/${encodeURIComponent(id)}`, p).then(now => { all.set((all.now ?? []).map(c => (c.id === id ? now : c))) }, trouble)

export function Collections({ go }: { go: (part: string) => void }) {
  const c = config.use(), some = useCollections()
  const [name, setName] = useState(''), [fresh, setFresh] = useState('')
  if (!c || !some) return null
  const own = some.filter(x => x.id !== EVERYTHING), rest = some.find(x => x.id === EVERYTHING), apart = own.filter(x => x.apart)
  const add = (e: FormEvent) => {
    e.preventDefault()
    api<Collected>('POST', '/v1/collections', { name: name.trim() }).then(made => { all.set([...(all.now ?? []), made]); setFresh(made.id); setName(''); look() }, trouble)
  }
  return (
    <>
      <Group title="Make a collection" hint="Folders, apps and websites that belong together: the papers for your taxes, the code of a project, the handbook of a machine. You can then search in it alone. Something may be in several of them: Crowler still reads and keeps it only once. One can be a part of another: “Tax papers/2025” makes it in “Tax papers”, and who looks there looks in 2025 too.">
        <form className="add" onSubmit={add}>
          <input className="txt wide" aria-label="Name of a new collection" placeholder="Tax papers" value={name} onChange={e => setName(e.target.value)} spellCheck={false} />
          <button type="submit" className="btn p" disabled={!name.trim()}>Make it</button>
        </form>
      </Group>
      <Group title="Collections">
        {rest && (
          <button type="button" className="set go" onClick={() => go('sources')}>
            <Drawn of="search" />
            <span className="what"><b>{rest.name}</b><small>{many(rest.items, 'item')}: all that Crowler keeps{apart.length > 0 && `, but for ${list(apart.map(x => x.name))}, kept apart`}. This is what you search in when you choose nothing else</small></span>
            <Glyph of="right" size={16} />
          </button>
        )}
        {laidOut(own).map(([depth, x]) => <div key={x.id} className="part" style={{ paddingLeft: 24 * depth }}><One c={x} of={own} fresh={x.id === fresh} /></div>)}
      </Group>
      <ByKind c={c} />
      <Group title="Folders" hint="Each folder can be looked in like a collection too. You find those with much in them in the search window, beside your collections, and for any other one: choose “Look in its folder” on something you found.">
        <Row name="Offered from" hint="Folders with fewer things in them are not listed. 0: none is"><Count label="Folders are offered from so many things on" now={c.look.folders_from} set={folders_from => void set({ look: { folders_from } })} max={1_000_000} unit="things" /></Row>
      </Group>
    </>
  )
}

/** Those that are there by themselves. */
function ByKind({ c }: { c: Config }) {
  const [some, setSome] = useState<Offer[]>([]), { automatic, automatic_off: off } = c.look
  useEffect(() => { get<Offer[]>('/v1/automatic?all=true').then(setSome, trouble) }, [])
  const idOf = (name: string) => some.find(o => o.name === name)!.id.slice(1)
  return (
    <Group title="By kind" hint={<>Emails, messages, images, documents and the like are collections too, and nobody has to make them. Each has parts: accounts, chats, albums, websites and folders. In the search window they are in the menu that says where to look, and in the search field <code>in:emails</code> or <code>in:pdfs</code> does the same.</>}>
      <Row name="Offer them"><Toggle on={automatic} set={automatic => void set({ look: { automatic } })} label="Offer collections by kind" /></Row>
      {automatic && some.length > 0 && <Row name="Which" under={<Each label="Collections by kind" of={some.map(o => o.name)} on={n => !off.includes(idOf(n))} turn={(n, on) => void set({ look: { automatic_off: on ? off.filter(x => x !== idOf(n)) : [...off, idOf(n)] } })} />} />}
    </Group>
  )
}
/** What is in it, in a line. */
function Stands({ c, off }: { c: Collected; /** Files are not read at all now. */ off: boolean }): ReactNode {
  const sources = useSources(), others = c.sources.some(isPrivate) ? ['your other computers'] : []
  const from = [...c.folders.map(named), ...c.sources.filter(id => !isPrivate(id)).map(id => sources?.find(s => s.id === id)?.name ?? id), ...others]
  if (off && c.folders.length) return <span className="bad"><Glyph of="warn" size={13} /> Files are switched off, so its folders are not read</span>
  if (c.missing.length) return <span className="bad"><Glyph of="warn" size={13} /> {many(c.items, 'item')}. {list(c.missing.map(named))} cannot be opened now; what was found there is kept</span>
  if (c.reading && !c.items) return <span className="busy">Reading</span>
  if (!from.length && !c.items) return <>Nothing in it yet. Say here what belongs to it</>
  return <>{many(c.items, 'item')}{from.length > 0 && ` from ${list(from)}`}{c.reading && ', still reading'}{c.apart && '. Kept apart'}</>
}

function One({ c, of, fresh }: { c: Collected; /** All of them. */ of: Collected[]; fresh: boolean }) {
  const [open, setOpen] = useState(fresh)
  // it can be a part of any but itself and its own parts; what it does not say itself, it takes from there
  const up = above(of, c.id), others = of.filter(x => x.id !== c.id && !above(of, x.id).some(a => a.id === c.id))
  const usual = up[0] ? `As in ${up[0].name}` : 'As for all'
  const on = config.use()?.files.on ?? true, sources = useSources() ?? []
  const put = useCallback((p: Change) => change(c.id, p), [c.id])
  const files = c.settings.files ?? {}, ix = c.settings.indexing ?? {}
  const folders = (folders: string[]) => put({ folders })
  // whole sources that can belong to it: those that are read, and those that belong to it already. (What other computers put
  // into it has its place under “Private collections”.)
  const whole = sources.filter(s => s.sort !== 'files' && s.sort !== 'private' && (s.on || s.items > 0 || c.sources.includes(s.id)))
  const lost = c.sources.filter(id => !whole.some(s => s.id === id) && !sources.some(s => s.id === id && s.sort === 'private'))
  return (
    <Row
      name={c.name} face={<Drawn of="stack" />} hint={<Stands c={c} off={!on} />}
      under={open && (
        <>
          <Row name="Name"><Field label="Name" now={c.name} set={name => { if (name.trim()) put({ name }) }} /></Row>
          {(others.length > 0 || c.part_of) && <Row name="A part of" hint="Who looks in that one finds what is in this one too"><Choose label="A part of" now={c.part_of} set={part_of => put({ part_of })} of={[['', 'None'], ...others.map(x => [x.id, pathOf(of, x.id)] as const)]} /></Row>}
          <Row name="What it is about" hint="AI assistants go by this when they choose where to look" under={<Field label="What it is about" now={c.about} set={about => put({ about })} hint="Invoices, receipts and letters from the tax office" wide lines={2} />} />
          <Row name="Folders" hint="Everything in them, in all folders below too" under={<div className="box"><Places now={c.folders} set={folders} none="No folder yet. Add one, or drop it here." /></div>}>
            {!on && <button type="button" className="btn quiet" onClick={() => void set({ files: { on: true } })}>Switch files on</button>}
            <button type="button" className="btn" onClick={() => void app.folders().then(more => { if (more.length) folders(both(c.folders, more)) })}><Glyph of="plus" size={14} />Add a folder</button>
          </Row>
          {(c.folders.length > 0 || up.length > 0) && (
            <>
              <Row name="Only these files" hint={<>By name or by path: <code>*.pdf</code>, <code>/reports/</code>{!c.folders.length && up[0] && `. Without folders of its own, it takes them from those of “${up[0].name}”`}</>} under={<Words now={c.only} set={only => put({ only })} label="Only these files" hint={up.find(x => x.only.length)?.only.join(', ') ?? 'All'} />} />
              <Row name="Left out" hint={`Besides what is left out ${up[0] ? `in “${up[0].name}”` : 'everywhere'}`} under={<Words now={c.skip} set={skip => put({ skip })} label="Files and folders left out of it" hint="*.tmp, drafts" />} />
            </>
          )}
          <Row name="Apps, browsers, accounts and websites" hint={whole.length ? 'All that is in them belongs to it' : 'None is switched on yet. What you switch on under “What is searched” can be chosen here'} under={whole.length > 0 && <Each label="Apps, browsers, accounts and websites" of={whole.map(s => s.name)} on={n => whole.some(s => s.name === n && c.sources.includes(s.id))} turn={(n, on) => { const its = whole.filter(s => s.name === n).map(s => s.id); put({ sources: on ? both(c.sources, its) : c.sources.filter(id => !its.includes(id)) }) }} />} />
          {lost.length > 0 && <Row name="No longer there" under={<Words now={lost} set={left => put({ sources: c.sources.filter(id => !lost.includes(id) || left.includes(id)) })} label="No longer there" hint="" />} />}
          <Row name="Found only when you look in it" hint="Its things are not among all others"><Toggle on={c.apart} set={apart => put({ apart })} label="Found only when you look in it" /></Row>
          <Row name="Open to AI assistants" hint="When it is off, they neither find what is in it nor hear its name"><Toggle on={c.assistants} set={assistants => put({ assistants })} label="Open to AI assistants" /></Row>
          <details className="fold">
            <summary>Read otherwise than the rest</summary>
            <Row name="Words in pictures and scans"><Otherwise usual={usual} label="Words in pictures and scans" now={ix.read_pictures} set={read_pictures => put({ settings: { indexing: { read_pictures } } })} /></Row>
            <Row name="Code found by what it does" hint="Not only by its words. Takes far longer to learn"><Otherwise usual={usual} label="Code found by what it does" now={ix.learn?.code} set={code => put({ settings: { indexing: { learn: { code } as Record<string, boolean> } } })} /></Row>
            <Row name="Hidden files"><Otherwise usual={usual} label="Hidden files" now={files.hidden} set={hidden => put({ settings: { files: { hidden } } })} words={['Read', 'Left out']} /></Row>
            <Row name="What can be made again" hint={<>What <code>.gitignore</code> names in code projects, caches, and packages installed for Python</>}><Otherwise usual={usual} label="What can be made again" now={files.gitignore === undefined ? undefined : !files.gitignore} set={read => put({ settings: { files: { gitignore: read === null ? null : !read } } })} words={['Read', 'Left out']} /></Row>
            <Row name="Kinds of files" under={<Some label="Kinds of files in it" now={(files.kinds ?? []) as Kind[]} set={kinds => put({ settings: { files: { kinds: kinds.length ? kinds : null } } })} of={(['document', 'sheet', 'slides', 'code', 'image', 'video', 'audio', 'mail', 'file'] as const).map(k => [k, KINDS[k][1]] as const)} />} />
          </details>
          <div className="does">
            <Sure ask={`Remove “${c.name}”?`} run={() => void api('DELETE', `/v1/collections/${encodeURIComponent(c.id)}`).then(look, trouble)}>Remove the collection</Sure>
          </div>
          <p className="about">Removing it takes only the collection away. What is in it stays in Crowler, but for files in folders that you chose for nothing else.{of.some(x => x.part_of === c.id) && ' Its parts stay, too.'}</p>
        </>
      )}
    >
      <button type="button" className={`more ${open ? 'on' : ''}`} aria-expanded={open} aria-label={`More about ${c.name}`} onClick={() => setOpen(!open)}><Glyph of="down" size={16} /></button>
    </Row>
  )
}

/** A setting that a collection may have for itself. */
function Otherwise({ now, usual, set: put, label, words: [yes, no] = ['Yes', 'No'] }: { now: boolean | undefined; usual: string; set: (v: boolean | null) => void; label: string; words?: [string, string] }) {
  return <Pick label={label} now={now === undefined ? 'usual' : now ? 'yes' : 'no'} set={v => put(v === 'usual' ? null : v === 'yes')} of={[['usual', usual], ['yes', yes], ['no', no]]} />
}
