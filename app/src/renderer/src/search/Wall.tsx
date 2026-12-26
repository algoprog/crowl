import { useEffect, useMemo, useRef, useState } from 'react'
import type { Hit, Kind } from '@shared/types'
import { GROUPS, KINDS, many, timeOf, when } from '../lib/say'
import { Icon, dragged } from '../parts/bits'
import { Glyph } from '../parts/glyphs'

export interface Sieve { source: string | null; person: string | null; kind: Kind | null; month: string | null }
export const OPEN: Sieve = { source: null, person: null, kind: null, month: null }

const monthOf = (t: number) => { const d = new Date(t); return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}` }
const fits = (h: Hit, s: Sieve, but?: keyof Sieve) =>
  (but === 'source' || !s.source || h.item.source === s.source) && (but === 'person' || !s.person || h.item.people.includes(s.person)) &&
  (but === 'kind' || !s.kind || h.item.kind === s.kind) && (but === 'month' || !s.month || monthOf(h.date) === s.month)

/** Pictures side by side, over the whole screen: photos, and everything else that has a look. */
export function Wall({ hits, on, pick, open, sieve, setSieve, columns }: { hits: Hit[]; on: number | null; pick: (id: number) => void; open: (id: number) => void; sieve: Sieve; setSieve: (s: Sieve) => void; columns: (c: number[][]) => void }) {
  const box = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(1000)
  const [most, setMost] = useState(80)
  const shown = useMemo(() => hits.filter(h => fits(h, sieve)), [hits, sieve])
  useEffect(() => {
    const o = new ResizeObserver(e => setWidth(e[0]!.contentRect.width))
    if (box.current) o.observe(box.current)
    return () => o.disconnect()
  }, [])
  useEffect(() => { setMost(80); box.current?.scrollTo({ top: 0 }) }, [hits, sieve])
  const rows = useMemo(() => laid(shown.slice(0, most), width), [shown, most, width])
  useEffect(() => { columns(rows.map(r => r.tiles.map(t => t.h.item.id))) }, [rows, columns])
  useEffect(() => { box.current?.querySelector('.tile.on')?.scrollIntoView({ block: 'nearest' }) }, [on])
  return (
    <>
      <Side hits={hits} sieve={sieve} set={setSieve} />
      <div className="wall" ref={box} onScroll={e => { const b = e.currentTarget; if (b.scrollHeight - b.scrollTop - b.clientHeight < 900 && most < shown.length) setMost(most + 80) }} role="listbox" aria-label="Pictures">
        {rows.map(r => (
          <div className="line" key={r.tiles[0]!.h.item.id} style={{ height: r.height + 36 }}>
            {r.tiles.map(({ h, w }) => (
              <button type="button" role="option" aria-selected={h.item.id === on} key={h.item.id} className={`tile ${h.item.id === on ? 'on' : ''}`} style={{ width: w }} onClick={() => pick(h.item.id)} onDoubleClick={() => open(h.item.id)} {...dragged(h.item)}>
                <span className={`fig ${h.item.kind === 'image' || h.item.kind === 'video' ? '' : 'p'}`}><img src={h.picture && h.chunk && h.item.kind !== 'image' ? `/v1/picture/${h.chunk}?most=700` : `/v1/item/${h.item.id}/picture?most=700`} alt={h.item.title} loading="lazy" draggable={false} /></span>
                <span className="cap"><Icon source={h.item.source} kind={h.item.kind} size={18} /><b>{h.item.title}{h.item.kind === 'video' ? timeOf(h) && `, ${timeOf(h)}` : h.place && h.item.kind !== 'image' ? `, ${h.place}` : ''}</b><time>{when(h.date)}</time></span>
              </button>
            ))}
          </div>
        ))}
        {!shown.length && <p className="none"><Glyph of="image" size={30} />No pictures here.</p>}
      </div>
      <Months hits={hits} sieve={sieve} set={setSieve} />
    </>
  )
}

const ratio = (h: Hit) => {
  const w = Number(h.item.extra.width), t = Number(h.item.extra.height)
  // pages stand upright; what is not known is taken for a photo
  return w > 0 && t > 0 ? Math.min(2.4, Math.max(0.5, w / t)) : { image: 1.33, video: 1.78, page: 0.9 }[h.item.kind as string] ?? 0.75
}
/** Rows as wide as the wall, each with pictures of one height and none cut. */
function laid(hits: Hit[], width: number, gap = 12, want = 250): { height: number; tiles: { h: Hit; w: number }[] }[] {
  const rows: { height: number; tiles: { h: Hit; w: number }[] }[] = []
  let row: Hit[] = [], sum = 0
  const done = (whole: boolean) => {
    if (!row.length) return
    const height = whole ? (width - gap * (row.length - 1)) / sum : Math.min(want, (width - gap * (row.length - 1)) / sum)
    rows.push({ height, tiles: row.map(h => ({ h, w: Math.floor(ratio(h) * height) })) })
    row = []
    sum = 0
  }
  for (const h of hits) {
    row.push(h)
    sum += ratio(h)
    if (sum * want + gap * (row.length - 1) >= width) done(true)
  }
  done(false)
  return rows
}

function Side({ hits, sieve, set }: { hits: Hit[]; sieve: Sieve; set: (s: Sieve) => void }) {
  const tally = <T extends string>(but: keyof Sieve, of: (h: Hit) => T[]) => {
    const n = new Map<T, number>()
    for (const h of hits) if (fits(h, sieve, but)) for (const k of of(h)) n.set(k, (n.get(k) ?? 0) + 1)
    return [...n].sort((a, b) => b[1] - a[1]).slice(0, 7)
  }
  const names = new Map(hits.map(h => [h.item.source, h.source_name]))
  const line = <K extends keyof Sieve>(k: K, v: NonNullable<Sieve[K]>, name: string, n: number, face?: React.ReactNode) => (
    <li key={String(v)}><button type="button" className={sieve[k] === v ? 'on' : ''} aria-pressed={sieve[k] === v} onClick={() => set({ ...sieve, [k]: sieve[k] === v ? null : v })}>{face}<span>{name}</span><em>{n.toLocaleString()}</em></button></li>
  )
  const part = (name: string, lines: React.ReactNode[]) => lines.length > 0 && <><h4>{name}</h4><ul>{lines}</ul></>
  return (
    <div className="side">
      {part('Where', tally('source', h => [h.item.source]).map(([s, n]) => line('source', s, names.get(s) ?? s, n, <Icon source={s} kind="folder" size={20} />)))}
      {part('People', tally('person', h => h.item.people).map(([p, n]) => line('person', p, p, n)))}
      {part('Kind', tally('kind', h => [h.item.kind]).map(([k, n]) => line('kind', k, k === 'image' ? GROUPS.pictures : KINDS[k][1], n)))}
    </div>
  )
}

function Months({ hits, sieve, set }: { hits: Hit[]; sieve: Sieve; set: (s: Sieve) => void }) {
  const bars = useMemo(() => {
    const n = new Map<string, number>()
    for (const h of hits) if (fits(h, sieve, 'month')) { const m = monthOf(h.date); n.set(m, (n.get(m) ?? 0) + 1) }
    const all = [...n.keys()].sort()
    if (!all.length) return []
    // the last two years, or as far as the pictures go
    const out: { m: string; n: number }[] = [], [ly, lm] = all[all.length - 1]!.split('-').map(Number) as [number, number]
    for (let k = 23; k >= 0; k--) { const d = new Date(ly, lm - 1 - k, 1), m = monthOf(d.getTime()); out.push({ m, n: n.get(m) ?? 0 }) }
    return out
  }, [hits, sieve])
  const top = Math.max(1, ...bars.map(b => b.n))
  const name = (m: string, long = false) => new Intl.DateTimeFormat(undefined, long ? { month: 'long', year: 'numeric' } : { month: 'short' }).format(new Date(`${m}-15`))
  return (
    <div className="time">
      <div className="bars">
        {bars.map(b => (
          <button type="button" key={b.m} title={`${name(b.m, true)}: ${many(b.n, 'picture')}`} aria-label={`${name(b.m, true)}: ${many(b.n, 'picture')}`} className={sieve.month === b.m ? 'on' : sieve.month ? 'off' : ''} disabled={!b.n} onClick={() => set({ ...sieve, month: sieve.month === b.m ? null : b.m })}>
            <i style={{ height: b.n ? `${10 + 90 * (b.n / top)}%` : 2 }} /><span>{b.m.endsWith('-01') ? b.m.slice(0, 4) : name(b.m)}</span>
          </button>
        ))}
      </div>
    </div>
  )
}
