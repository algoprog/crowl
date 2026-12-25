import { useEffect, useState } from 'react'
import type { Answer, Kind } from '@shared/types'
import { config, post, set, status } from '../lib/app'
import { KINDS, why } from '../lib/say'
import { Face, Icon, Marked } from '../parts/bits'
import { Glyph } from '../parts/glyphs'
import { Count, Group, Row, Slide } from './fields'
import { useSources } from './sources'

const HOW: [string, string, string][] = [
  ['words', 'The same words', 'What you typed is in it'],
  ['meaning', 'The same meaning', 'It says or shows the same in another way'],
  ['used', 'How much you use it', 'How often and how lately you opened it, here or in its own app'],
  ['fresh', 'How new it is', ''],
  ['picked', 'What you picked before', 'For the same words'],
  ['people', 'People you write to most', ''],
  ['pinned', 'Pinned and starred', ''],
  ['variety', 'A mix of places', 'So that one busy chat does not fill the list'],
]
const say = (v: number) => (v === 0 ? 'Off' : v < 0.6 ? 'Little' : v < 0.95 ? 'Less' : v <= 1.05 ? 'Normal' : v < 1.6 ? 'More' : 'Most')
const first = (v: number) => (v < 0.2 ? 'Last' : v < 0.95 ? 'Lower' : v <= 1.05 ? 'Normal' : v < 1.6 ? 'Higher' : 'First')
const USUAL: Kind[] = ['document', 'image', 'mail', 'message', 'page', 'note', 'code', 'session']
const AGES: [string, string][] = [['message', 'Messages'], ['mail', 'Mail'], ['event', 'Events'], ['page', 'Web pages'], ['other', 'All else']]

export function Order() {
  const c = config.use(), s = useSources(), there = status.use()?.kinds ?? {}
  if (!c) return null
  const r = c.ranking, on = s?.filter(x => x.on || x.items > 0) ?? []
  const kinds = (Object.keys(KINDS) as Kind[]).filter(k => k in r.kinds || k in there || USUAL.includes(k))
  const by = (group: 'sources' | 'kinds', id: string, v: number) => void set({ ranking: { [group]: { [id]: v === 1 ? null : v } } } as never)
  return (
    <>
      <p className="hint">How well something fits your words always counts most. These say how much the rest counts: a favourite can win over something as good, never over something clearly better.</p>
      <div className="split">
        <div>
          <Group title="What counts">
            {HOW.map(([k, name, hint]) => <Row key={k} name={name} hint={hint}><Slide label={name} now={Number(r[k] ?? 1)} set={v => void set({ ranking: { [k]: v } })} min={0} max={2} step={0.25} middle={1} say={say} /></Row>)}
          </Group>
          {on.length > 1 && <Group title="Places">{on.map(x => <Row key={x.id} name={x.name} face={<Icon source={x.id} kind="folder" size={24} />}><Slide label={x.name} now={r.sources[x.id] ?? 1} set={v => by('sources', x.id, v)} min={0} max={2} step={0.25} middle={1} say={first} /></Row>)}</Group>}
          <Group title="Kinds">{kinds.map(k => <Row key={k} name={KINDS[k][1]}><Slide label={KINDS[k][1]} now={r.kinds[k] ?? 1} set={v => by('kinds', k, v)} min={0} max={2} step={0.25} middle={1} say={first} /></Row>)}</Group>
          <Group title="How fast things grow old" hint="After so many days, being new counts half.">{AGES.map(([k, name]) => <Row key={k} name={name}><Count label={name} now={r.half_life_days[k] ?? r.half_life_days.other ?? 180} set={v => void set({ ranking: { half_life_days: { [k]: v } } })} min={1} max={10000} unit="days" /></Row>)}</Group>
        </div>
        <TryIt />
      </div>
    </>
  )
}

/** The first results for some words, which move as the sliders do. */
function TryIt() {
  const c = config.use()
  const [text, setText] = useState(''), [a, setA] = useState<Answer | null>(null)
  useEffect(() => {
    let live = true
    const t = setTimeout(() => { post<Answer>('/v1/search', { text, limit: 7 }).then(x => { if (live) setA(x) }, () => {}) }, 160)
    return () => { live = false; clearTimeout(t) }
  }, [text, c?.ranking])
  return (
    <aside className="tryit">
      <h3>Try it</h3>
      <div className="find"><Glyph of="search" size={16} /><input aria-label="Words to try" placeholder="Search for something you know" value={text} spellCheck={false} onChange={e => setText(e.target.value)} /></div>
      <ol>
        {a?.results.map(h => (
          <li key={h.item.id}>
            <Face hit={h} size={24} />
            <span><b><Marked p={h.title} /></b><small>{h.why.map(why).filter((w, i, all) => all.indexOf(w) === i).slice(0, 2).join(', ') || h.source_name}</small></span>
          </li>
        ))}
        {a && !a.results.length && <li className="none">Nothing found</li>}
      </ol>
    </aside>
  )
}
