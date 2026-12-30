import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { Collected, Folder, Offer, Told } from '@shared/types'
import { get, trouble, useTold } from '../lib/app'
import { EVERYTHING, isAutomatic, isFolder, laidOut, partsCalled, partsOf, pathOf, signOf } from '../lib/collections'
import { keyOf, keys, named } from '../lib/say'
import { Icon, Over, fold } from '../parts/bits'
import { Glyph, ofKind } from '../parts/glyphs'

/** Where one can look beside the user's own collections: sorts of things, and folders. */
export interface Offered { sorts: Offer[]; folders: Folder[] }
const NOTHING: Offered = { sorts: [], folders: [] }

const foldersIn = (path = '') => get<Folder[]>(`/v1/folders${path && `?in=${encodeURIComponent(path)}`}`)
const outermost = () => Promise.all([partsOf(), foldersIn()]).then(([sorts, folders]) => ({ sorts, folders }))
/** What is offered, as it was when the window came up. */
export function useOffered(): Offered {
  const [some, setSome] = useState(NOTHING)
  const look = useCallback(() => void outermost().then(setSome, () => {}), [])
  useEffect(look, [look])
  // (while the first things come in, there is nothing to choose yet)
  const none = !some.sorts.length
  useTold(useCallback((t: Told) => { if (t.what === 'shown' || t.what === 'settings' || none && t.what === 'index') look() }, [look, none]))
  return some
}

interface Menu { is: (id: string) => boolean; pick: (id: string, more: boolean) => void }
interface Shown { open: boolean; setOpen: (open: boolean) => void }

/** Which collections and folders are looked in. */
export function Within({ name, now, set, first, open, setOpen }: { name: string; now: string[]; set: (ids: string[]) => void; first: Offered } & Shown) {
  const one = now.length === 1 ? now[0]! : ''
  const pick = (id: string, more: boolean) => {
    if (id === EVERYTHING) set([])
    else set(!more ? [id] : now.includes(id) ? now.filter(x => x !== id) : [...now, id])
    if (!more) setOpen(false)
  }
  const is = (id: string) => (id === EVERYTHING ? !now.length : now.includes(id))
  const sort = isAutomatic(one) ? signOf[one.split(':')[0]!] : undefined
  return (
    <div className="narrow within">
      <button type="button" data-over className={name ? 'set' : ''} aria-expanded={open} aria-haspopup="dialog" title={isFolder(one) ? one : `Where to look (${keys(keyOf('where'))})`} onClick={() => setOpen(!open)}><Glyph of={isFolder(one) ? 'folder' : sort ? ofKind(sort) : 'stack'} size={15} /><span>{name || 'Everything'}</span><Glyph of="down" size={14} /></button>
      {open && <Places first={first} is={is} pick={pick} close={() => setOpen(false)} />}
    </div>
  )
}

/** All of them, with a field to find one by its name. */
function Places({ first, is, pick, close }: { first: Offered; close: () => void } & Menu) {
  const [all, setAll] = useState<Collected[]>(), [some, setSome] = useState(first)
  const [text, setText] = useState(''), typed = fold(text.trim()), [found, setFound] = useState<Offer[]>([])
  const box = useRef<HTMLDivElement>(null)
  useEffect(() => { get<Collected[]>('/v1/collections').then(setAll, e => { setAll([]); trouble(e) }); outermost().then(setSome, trouble) }, [])
  useEffect(() => {
    if (!typed) { setFound([]); return }
    let on = true
    const t = setTimeout(() => partsCalled(typed).then(all => { if (on) setFound(all) }, trouble), 90)
    return () => { on = false; clearTimeout(t) }
  }, [typed])
  const fits = (name: string) => fold(name).split(/[^\p{L}\p{N}]+/u).some(w => w && w.startsWith(typed)) || fold(name).startsWith(typed)
  const own = useMemo(() => all?.filter(x => x.id !== EVERYTHING) ?? [], [all]), rest = all?.find(x => x.id === EVERYTHING)
  const list = typed ? own.filter(x => fits(x.name)) : [], places = typed ? some.folders.filter(f => fits(named(f.path))) : []
  // up and down go through what can be chosen, and the first of it is the one that Enter means
  const onKey = (e: React.KeyboardEvent) => {
    const rows = [...(box.current?.querySelectorAll<HTMLButtonElement>('button.to') ?? [])], at = rows.indexOf(document.activeElement as HTMLButtonElement)
    const twist = rows[at]?.parentElement?.querySelector<HTMLButtonElement>('.twist'), unfolded = twist?.ariaExpanded === 'true'
    const field = document.activeElement?.tagName === 'INPUT'
    if (e.key === 'Escape') close()
    else if (e.key === 'ArrowDown') rows[Math.min(rows.length - 1, at + 1)]?.focus()
    else if (e.key === 'ArrowUp') { if (at > 0) rows[at - 1]?.focus(); else box.current?.querySelector('input')?.focus() }
    else if (!field && twist && (e.key === 'ArrowRight' && !unfolded || e.key === 'ArrowLeft' && unfolded)) twist.click()
    else if (field && e.key === 'Enter') { if (typed) rows[0]?.click() }
    else { e.stopPropagation(); return }
    e.preventDefault()
    e.stopPropagation()
  }
  const row = (x: Collected, depth: number, under = '') => <button type="button" key={x.id} aria-pressed={is(x.id)} className={`to ${is(x.id) ? 'on' : ''}`} style={{ paddingLeft: 9 + 16 * depth }} title={x.about || undefined} onClick={e => pick(x.id, e.metaKey || e.ctrlKey)}><Glyph of={x.id === EVERYTHING ? 'search' : 'stack'} size={16} /><span>{x.name}{under && <> <small>{under}</small></>}</span><em>{x.items.toLocaleString()}</em></button>
  return (
    <Over onClose={close} className="narrower">
      <div ref={box} onKeyDown={onKey} role="dialog" aria-label="Where to look">
        <label className="find"><Glyph of="search" size={15} /><input autoFocus value={text} onChange={e => setText(e.target.value)} placeholder="Emails, a chat, an album, a folder" aria-label="Find where to look" spellCheck={false} autoComplete="off" /></label>
        <div className="list">
          {/* the user's own stand first: were the others there before them, a click would hit another row than it was meant for */}
          {!all ? null : typed ? (
            <>
              {list.map(x => row(x, 0, pathOf(own, x.id).split(' › ').slice(0, -1).join(' › ')))}
              {found.map(o => <Part key={o.id} o={o} depth={0} is={is} pick={pick} flat />)}
              {places.map(f => <Inside key={f.path} f={f} depth={0} is={is} pick={pick} />)}
              {!list.length && !found.length && !places.length && <p>None is called so</p>}
            </>
          ) : (
            <>
              {rest && row(rest, 0)}
              {own.length > 0 && <><h4>Your collections</h4>{laidOut(own).map(([depth, x]) => row(x, depth))}</>}
              {some.sorts.length > 0 && <><h4>By kind</h4>{some.sorts.map(o => <Part key={o.id} o={o} depth={0} is={is} pick={pick} />)}</>}
              {some.folders.length > 0 && <><h4>Folders</h4>{some.folders.map(f => <Inside key={f.path} f={f} depth={0} is={is} pick={pick} />)}</>}
            </>
          )}
        </div>
        {all && all.length + some.sorts.length + some.folders.length > 2 && <p>{keys('Mod')} and a click: several at once</p>}
      </div>
    </Over>
  )
}

/** A row that can be unfolded: what is in it comes when that is asked for the first time. */
function Row<T>({ id, name, sign, items, more, depth, title, below, each, is, pick }: { id: string; name: React.ReactNode; sign: React.ReactNode; items: number; more: boolean; depth: number; title?: string | undefined; /** Asks for what is in it. */ below: () => Promise<T[]>; each: (x: T) => React.ReactNode } & Menu) {
  const [inIt, setInIt] = useState<T[] | null>(null)
  const unfold = () => { if (inIt) setInIt(null); else below().then(setInIt, trouble) }
  return (
    <>
      <div className={`fold1 ${is(id) ? 'on' : ''}`} style={{ paddingLeft: 16 * depth }}>
        {more ? <button type="button" className="twist" tabIndex={-1} aria-expanded={!!inIt} aria-label={`What is in ${typeof name === 'string' ? name : title ?? 'it'}`} onClick={unfold}><Glyph of="right" size={13} /></button> : <i />}
        <button type="button" className="to" aria-pressed={is(id)} title={title} onClick={e => pick(id, e.metaKey || e.ctrlKey)}>{sign}<span>{name}</span><em>{items.toLocaleString()}</em></button>
      </div>
      {inIt?.map(each)}
      {inIt?.length === 0 && <p style={{ paddingLeft: 16 * depth + 31 }}>All of it is in one place</p>}
    </>
  )
}
/** A sort of things or a part of it, and when it is unfolded its parts. */
function Part({ o, depth, flat, ...menu }: { o: Offer; depth: number; /** It stands alone, so it says where it is. */ flat?: boolean } & Menu) {
  const kind = signOf[o.id.split(':')[0]!] ?? 'file'
  const sign = o.what === 'source' ? <Icon source={o.source!} kind={kind} size={18} /> : <Glyph of={o.what === 'folder' ? 'folder' : ofKind(kind)} size={16} />
  const under = flat && o.under ? o.under.split('/').join(' › ') : ''
  return <Row id={o.id} name={under ? <>{o.name} <small>{under}</small></> : o.name} sign={sign} items={o.items} more={o.more} depth={depth} title={o.path ?? (under ? `${under} › ${o.name}` : undefined)} below={() => partsOf(o.id)} each={x => <Part key={x.id} o={x} depth={depth + 1} {...menu} />} {...menu} />
}
/** A folder, and when it is unfolded those in it. */
function Inside({ f, depth, ...menu }: { f: Folder; depth: number } & Menu) {
  return <Row id={f.path} name={named(f.path)} sign={<Glyph of="folder" size={16} />} items={f.items} more={f.more} depth={depth} title={f.path} below={() => foldersIn(f.path)} each={x => <Inside key={x.path} f={x} depth={depth + 1} {...menu} />} {...menu} />
}
