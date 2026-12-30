import { type ReactNode, useEffect, useId, useRef, useState } from 'react'
import { api, app, get, trouble } from '../lib/app'
import { forSystem, keys, pressed } from '../lib/say'
import { Glyph } from '../parts/glyphs'

/** Settings that belong together, under one heading. */
export function Group({ title, hint, end, children }: { title?: string; hint?: ReactNode; end?: ReactNode; children?: ReactNode }) {
  return (
    <section className="grp">
      {(title || end) && <header><h3>{title}</h3>{end}</header>}
      {hint && <p className="hint">{hint}</p>}
      {children && <div className="box">{children}</div>}
    </section>
  )
}

/** One setting: its name, what it does, and what changes it. */
export function Row({ name, hint, face, under, children, dim }: { name: ReactNode; hint?: ReactNode; face?: ReactNode; under?: ReactNode; children?: ReactNode; dim?: boolean }) {
  return (
    <div className={`set ${dim ? 'dim' : ''}`}>
      {face}
      <div className="what"><b>{name}</b>{hint && <small>{hint}</small>}</div>
      {children && <div className="ctl">{children}</div>}
      {under && <div className="under">{under}</div>}
    </div>
  )
}

export function Toggle({ on, set, label, disabled }: { on: boolean; set: (on: boolean) => void; label: string; disabled?: boolean }) {
  return <button type="button" role="switch" aria-checked={on} aria-label={label} disabled={disabled} className="sw" onClick={() => set(!on)}><i /></button>
}

/** One of a few, side by side. */
export function Pick<T extends string | number>({ of, now, set, label }: { of: readonly (readonly [T, ReactNode])[]; now: T; set: (v: T) => void; label: string }) {
  const box = useRef<HTMLDivElement>(null)
  const go = (by: number) => {
    const i = of.findIndex(o => o[0] === now), n = (i + by + of.length) % of.length
    set(of[n]![0]);
    (box.current?.children[n] as HTMLElement | undefined)?.focus()
  }
  return (
    <div ref={box} className="pick" role="radiogroup" aria-label={label} onKeyDown={e => { const by = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key]; if (by) { e.preventDefault(); go(by) } }}>
      {of.map(([v, name]) => <button type="button" role="radio" key={v} aria-checked={v === now} tabIndex={v === now || !of.some(o => o[0] === now) ? 0 : -1} onClick={() => set(v)}>{name}</button>)}
    </div>
  )
}

type Choices = readonly (readonly [string, string])[]
/** One of many. What was set by hand and is not among them is shown too. */
export function Choose({ of, now, set, label, wide, more = [], off }: { of: Choices; now: string; set: (v: string) => void; label: string; wide?: boolean; /** Others, under a heading each. */ more?: readonly (readonly [string, Choices])[]; off?: boolean }) {
  const all = (of: Choices) => of.map(([v, name]) => <option key={v} value={v}>{name}</option>)
  return (
    <span className={`sel ${wide ? 'wide' : ''}`}>
      <select aria-label={label} value={now} disabled={off} onChange={e => set(e.target.value)}>
        {![of, ...more.map(m => m[1])].flat().some(o => o[0] === now) && <option value={now}>{now || 'Choose…'}</option>}
        {all(of)}
        {more.map(([n, of]) => of.length > 0 && <optgroup key={n} label={n}>{all(of)}</optgroup>)}
      </select>
      <Glyph of="down" size={14} />
    </span>
  )
}

/** A value that is kept a moment after the user stops moving it. */
export function Slide({ now, set, min, max, step, say, label, middle }: { now: number; set: (v: number) => void; min: number; max: number; step: number; say: (v: number) => string; label: string; middle?: number }) {
  const [v, setV] = useState(now), busy = useRef<ReturnType<typeof setTimeout>>(undefined)
  useEffect(() => { if (!busy.current) setV(now) }, [now])
  const move = (n: number) => {
    setV(n)
    clearTimeout(busy.current)
    busy.current = setTimeout(() => { busy.current = undefined; set(n) }, 220)
  }
  return (
    <span className="slide">
      <input type="range" aria-label={label} aria-valuetext={say(v)} min={min} max={max} step={step} value={v} style={{ '--at': `${100 * (v - min) / (max - min)}%` } as React.CSSProperties} onChange={e => move(Number(e.target.value))} onDoubleClick={() => { if (middle !== undefined) move(middle) }} />
      <output>{say(v)}</output>
    </span>
  )
}

/** Words typed in; kept with Enter or on leaving the field, put back with Escape. */
export function Field({ now, set, label, hint, wide, mono, off, kind = 'text', lines }: { now: string; set: (v: string) => void; label: string; hint?: string; wide?: boolean; mono?: boolean; off?: boolean; kind?: 'text' | 'url' | 'password'; lines?: number }) {
  const [v, setV] = useState(now), had = useRef(now)
  useEffect(() => { if (had.current !== now) { had.current = now; setV(now) } }, [now])
  const keep = () => { if (v !== had.current) { had.current = v; set(v) } }
  const all = { 'aria-label': label, placeholder: hint, value: v, disabled: off, spellCheck: false, className: `txt ${wide ? 'wide' : ''} ${mono ? 'mono' : ''}`, onBlur: keep }
  if (lines) return <textarea {...all} rows={lines} onChange={e => setV(e.target.value)} />
  return <input {...all} type={kind} autoComplete="off" onChange={e => setV(e.target.value)} onKeyDown={e => { if (e.key === 'Enter') keep(); if (e.key === 'Escape' && v !== had.current) { e.stopPropagation(); setV(had.current) } }} />
}

export function Count({ now, set, label, min = 0, max = 1e9, unit }: { now: number; set: (v: number) => void; label: string; min?: number; max?: number; unit?: string }) {
  const [v, setV] = useState(String(now))
  useEffect(() => setV(String(now)), [now])
  const keep = () => { const n = Number(v.replace(',', '.')); if (v.trim() && Number.isFinite(n)) { const m = Math.min(max, Math.max(min, n)); setV(String(m)); if (m !== now) set(m) } else setV(String(now)) }
  return <span className="count"><input className="txt" inputMode="decimal" aria-label={label} value={v} onChange={e => setV(e.target.value)} onBlur={keep} onKeyDown={e => { if (e.key === 'Enter') keep() }} />{unit}</span>
}

/** A list of words, each in a chip of its own. */
export function Words({ now, set, label, hint }: { now: string[]; set: (v: string[]) => void; label: string; hint: string }) {
  const [v, setV] = useState('')
  const add = () => { const all = v.split(/[,\n]/).map(x => x.trim()).filter(x => x && !now.includes(x)); setV(''); if (all.length) set([...now, ...all]) }
  return (
    <div className="words" onClick={e => { if (e.target === e.currentTarget) e.currentTarget.querySelector('input')?.focus() }}>
      {now.map(w => <span key={w} className="wd">{w}<button type="button" aria-label={`Take out ${w}`} onClick={() => set(now.filter(x => x !== w))}><Glyph of="close" size={11} bold /></button></span>)}
      <input aria-label={label} placeholder={now.length ? 'Add…' : hint} value={v} spellCheck={false} onChange={e => setV(e.target.value)} onBlur={add} onKeyDown={e => { if (e.key === 'Enter' || e.key === ',') { e.preventDefault(); add() } if (e.key === 'Backspace' && !v && now.length) set(now.slice(0, -1)) }} />
    </div>
  )
}

/** Some of a few kinds: none chosen means all. */
export function Some<T extends string>({ of, now, set, label }: { of: readonly (readonly [T, string])[]; now: T[]; set: (v: T[]) => void; label: string }) {
  return (
    <div className="some" role="group" aria-label={label}>
      <button type="button" aria-pressed={!now.length} onClick={() => set([])}>All</button>
      {of.map(([v, name]) => <button type="button" key={v} aria-pressed={now.includes(v)} onClick={() => set(now.includes(v) ? now.filter(x => x !== v) : [...now, v])}>{name}</button>)}
    </div>
  )
}

/** Several things, each switched on or off by itself. */
export function Each({ of, on, turn, label }: { of: readonly string[]; on: (name: string) => boolean; turn: (name: string, on: boolean) => void; label: string }) {
  return (
    <div className="some" role="group" aria-label={label}>
      {of.map(name => { const is = on(name); return <button type="button" role="switch" key={name} aria-checked={is} onClick={() => turn(name, !is)}>{is && <Glyph of="check" size={12} bold />}{name}</button> })}
    </div>
  )
}

const HOLD = ['Meta', 'Control', 'Alt', 'Shift', 'CapsLock', 'Fn', 'Dead', 'Process']
/** Hears the keys pressed next and takes them. `everywhere`: they work in every app, so one key to hold is needed. */
export function Keys({ now, set, plain, label, everywhere }: { now: string; set: (k: string) => void; plain: string; label: string; everywhere?: boolean }) {
  const [on, setOn] = useState(false), [said, setSaid] = useState('')
  const id = useId()
  // its own keys must reach this window, not open the other one
  const hear = (h: boolean) => { setOn(h); setSaid(''); if (everywhere) void app.record(h) }
  useEffect(() => () => { if (everywhere) void app.record(false) }, [everywhere])
  const press = async (e: React.KeyboardEvent) => {
    if (!on) return
    e.preventDefault()
    e.stopPropagation()
    if (HOLD.includes(e.key)) return
    const k = pressed(e.nativeEvent)
    if (k === 'Escape') { hear(false); return }
    if (k === 'Backspace' && everywhere) { hear(false); set(''); return }
    if (everywhere) {
      if (!/^(.*\+.+|F\d+)$/.test(k) || /^Shift\+.$/.test(k)) { setSaid('Hold another key with it, such as ⌥ or Ctrl.'.replace('⌥', keys('Alt'))); return }
      const sys = forSystem(k)
      if (!await app.shortcutWorks(sys)) { setSaid(`${keys(sys)} is taken by another app.`); return }
      hear(false)
      set(sys)
      return
    }
    hear(false)
    set(k)
  }
  return (
    <span className="keyf">
      {said && <small id={id} role="alert">{said}</small>}
      {now !== plain && !on && <button type="button" className="undo" title={`Back to ${plain ? keys(plain) : 'none'}`} aria-label="Put back" onClick={() => set(plain)}><Glyph of="again" size={14} /></button>}
      <button type="button" className={`keyb ${on ? 'on' : ''}`} aria-label={`${label}: ${now ? keys(now) : 'none'}. Press to change.`} aria-describedby={said ? id : undefined} onClick={() => hear(!on)} onKeyDown={e => void press(e)} onBlur={() => { if (on) hear(false) }}>{on ? 'Press keys…' : now ? keys(now) : 'None'}</button>
    </span>
  )
}

export function Bar({ part }: { part: number }) {
  return <span className="bar" role="progressbar" aria-valuenow={Math.round(part * 100)} aria-valuemin={0} aria-valuemax={100}><i style={{ width: `${Math.min(100, Math.max(1, part * 100))}%` }} /></span>
}

/** Asks once more before something that cannot be taken back. */
export function Sure({ children, ask, run, className = 'btn quiet' }: { children: ReactNode; ask: string; run: () => void; className?: string }) {
  const [on, setOn] = useState(false)
  useEffect(() => { if (!on) return; const t = setTimeout(() => setOn(false), 5000); return () => clearTimeout(t) }, [on])
  return <button type="button" className={`${className} ${on ? 'sure' : ''}`} onClick={() => { if (on) run(); setOn(!on) }}>{on ? ask : children}</button>
}

/** A key, kept in the system's own keychain: the settings only hold its name. What is typed here is never shown again. */
export function Secret({ name, label, onSet }: { name: string; label: string; onSet?: (has: boolean) => void }) {
  const [has, setHas] = useState<boolean | null>(null), [v, setV] = useState(''), [edit, setEdit] = useState(false)
  useEffect(() => { setHas(null); setEdit(false); get<{ set: boolean }>(`/v1/key/${encodeURIComponent(name)}`).then(x => setHas(x.set), trouble) }, [name])
  const keep = async (key: string) => { try { await api('PUT', `/v1/key/${encodeURIComponent(name)}`, { key }); setHas(key !== ''); setV(''); setEdit(false); onSet?.(key !== '') } catch (e) { trouble(e) } }
  if (has === null) return null
  if (has && !edit) return <><span className="ok"><Glyph of="key" size={14} />In your keychain</span><button type="button" className="btn quiet" onClick={() => setEdit(true)}>Replace</button><Sure ask="Remove it?" run={() => void keep('')}>Remove</Sure></>
  return <><input className="txt" type="password" autoComplete="off" aria-label={label} placeholder="Paste the key" value={v} onChange={e => setV(e.target.value)} onKeyDown={e => { if (e.key === 'Enter' && v.trim()) void keep(v) }} /><button type="button" className="btn" disabled={!v.trim()} onClick={() => void keep(v)}>Keep</button></>
}
