import { memo, useEffect, useRef } from 'react'
import type { Hit } from '@shared/types'
import { timeOf, when, where } from '../lib/say'
import { Face, Marked, dragged } from '../parts/bits'
import { Glyph } from '../parts/glyphs'

const Row = memo(function Row({ h, n, on, pick, open, menu }: { h: Hit; n: number; on: boolean; pick: (id: number) => void; open: (id: number) => void; menu: (id: number, x: number, y: number) => void }) {
  const i = h.item, time = timeOf(h)
  return (
    <div
      id={`r${n}`} role="option" aria-selected={on} className={`row ${on ? 'on' : ''}`} {...dragged(i)}
      onClick={() => pick(i.id)} onDoubleClick={() => open(i.id)} onContextMenu={e => { e.preventDefault(); pick(i.id); menu(i.id, e.clientX, e.clientY) }}
    >
      <Face hit={h} />
      <div className="lines">
        <div className="l1">
          <b title={i.title}><Marked p={h.title} /></b>
          {i.pinned && <Glyph of="pin" size={13} />}
          <time dateTime={new Date(h.date).toISOString()}>{when(h.date)}</time>
        </div>
        <div className="l2">{time && `${time} · `}{h.text.join('') ? <Marked p={h.text} /> : where(i, h.source_name)}</div>
      </div>
    </div>
  )
})

export function Results({ hits, on, pick, open, menu }: { hits: Hit[]; on: number | null; pick: (id: number) => void; open: (id: number) => void; menu: (id: number, x: number, y: number) => void }) {
  const list = useRef<HTMLDivElement>(null)
  const at = hits.findIndex(h => h.item.id === on)
  useEffect(() => { list.current?.querySelector('.row.on')?.scrollIntoView({ block: 'nearest' }) }, [at])
  useEffect(() => { if (at <= 0) list.current?.scrollTo({ top: 0 }) }, [hits, at])
  return (
    <div className="list" role="listbox" id="results" aria-label="Results" ref={list}>
      {hits.map((h, n) => <Row key={h.item.id} h={h} n={n} on={h.item.id === on} pick={pick} open={open} menu={menu} />)}
    </div>
  )
}
