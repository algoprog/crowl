import { memo, useEffect, useRef } from 'react'
import type { Bit, Hit } from '@shared/types'
import { factsOf, glance, tidy, timeOf, when, where } from '../lib/say'
import { Face, Marked, dragged, markWords } from '../parts/bits'
import { Glyph } from '../parts/glyphs'
import { Stars } from './Known'

/** What of it answers what was typed, on one line, with the words that were found marked. */
const answers = (h: Hit, bits: Bit[]) => markWords(bits.map(b => tidy(b.text)).join(' … ').replace(/\s+/g, ' '), h.text.filter((_, k) => k % 2))

const Row = memo(function Row({ h, n, on, bits, pick, open, menu }: { h: Hit; n: number; on: boolean; /** The sentences in it that answer, once they are known. */ bits: Bit[] | undefined; pick: (id: number) => void; open: (id: number) => void; menu: (id: number, x: number, y: number) => void }) {
  const i = h.item, time = timeOf(h), facts = factsOf(i), known = facts && glance(facts)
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
        {bits?.length ? <div className="l2 told" title="The sentences that answer this, picked by Naget"><Glyph of="quote" size={13} /><Marked p={answers(h, bits)} /></div> : <div className="l2">{facts?.rating !== undefined && <><Stars of={facts} /> · </>}{known && <><span className="fact">{known}</span> · </>}{time && `${time} · `}{h.text.join('') ? <Marked p={h.text} /> : where(i, h.source_name)}</div>}
      </div>
    </div>
  )
})

export function Results({ hits, on, bits, pick, open, menu }: { hits: Hit[]; on: number | null; bits: Map<number, Bit[]>; pick: (id: number) => void; open: (id: number) => void; menu: (id: number, x: number, y: number) => void }) {
  const list = useRef<HTMLDivElement>(null)
  const at = hits.findIndex(h => h.item.id === on)
  useEffect(() => { list.current?.querySelector('.row.on')?.scrollIntoView({ block: 'nearest' }) }, [at])
  useEffect(() => { if (at <= 0) list.current?.scrollTo({ top: 0 }) }, [hits, at])
  return (
    <div className="list" role="listbox" id="results" aria-label="Results" ref={list}>
      {hits.map((h, n) => <Row key={h.item.id} h={h} n={n} on={h.item.id === on} bits={bits.get(h.item.id)} pick={pick} open={open} menu={menu} />)}
    </div>
  )
}
