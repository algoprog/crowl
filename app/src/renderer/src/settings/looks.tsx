import { useState } from 'react'
import type { Group as Tab, Look as Looks } from '@shared/types'
import { app, config, KEYS_HINT, mac, set } from '../lib/app'
import { DOES, type Does, GROUPS, KEYS_AT_FIRST, keyOf, keys } from '../lib/say'
import { Glyph } from '../parts/glyphs'
import { Choose, Field, Group, Keys, Pick, Row, Slide, Toggle } from './fields'

const COLOURS = [['#d4b158', 'Gold'], ['#f5b83d', 'Amber'], ['#ff8a65', 'Coral'], ['#f28bb0', 'Rose'], ['#b79cf5', 'Violet'], ['#6fb1ff', 'Blue'], ['#4fd0c4', 'Teal'], ['#8fd17a', 'Green'], ['#c3ccd0', 'Silver']] as const
const TABS = Object.keys(GROUPS) as Tab[]

export function Look() {
  const c = config.use()
  if (!c) return null
  const l = c.look, put = (p: Partial<Looks>) => void set({ look: p })
  return (
    <>
      <Group>
        <Row name="Theme" under={
          <div className="themes" role="radiogroup" aria-label="Theme">
            {([['system', 'Like the system'], ['dark', 'Dark'], ['light', 'Light']] as const).map(([v, name]) => <button type="button" role="radio" key={v} aria-checked={l.theme === v} onClick={() => put({ theme: v })}><span className={`mini ${v}`}><i /><i /><i /></span>{name}</button>)}
          </div>
        } />
        <Row name="Colour">
          <div className="colours" role="radiogroup" aria-label="Colour">
            {COLOURS.map(([v, name]) => <button type="button" role="radio" key={v} aria-label={name} title={name} aria-checked={l.accent.toLowerCase() === v} style={{ background: v }} onClick={() => put({ accent: v })} />)}
            <label className={COLOURS.some(x => x[0] === l.accent.toLowerCase()) ? '' : 'on'} title="Any other colour"><input type="color" aria-label="Any other colour" value={l.accent} onChange={e => put({ accent: e.target.value })} /></label>
          </div>
        </Row>
        <Row name="Text size"><Slide label="Text size" now={l.scale} set={scale => put({ scale })} min={0.8} max={1.5} step={0.05} middle={1} say={v => `${Math.round(v * 100)}%`} /></Row>
        <Row name="Rows"><Pick label="Rows" now={l.rows} set={rows => put({ rows })} of={[['roomy', 'Roomy'], ['tight', 'Tight']]} /></Row>
        <Row name="Preview beside the results"><Toggle on={l.preview} set={preview => put({ preview })} label="Preview beside the results" /></Row>
        <Row name="Opens"><Pick label="Opens" now={l.position} set={position => put({ position })} of={[['top', 'In the upper part'], ['center', 'In the middle']]} /></Row>
        <Row name="Before you type" hint="What the window shows when it opens"><Choose label="Before you type" now={l.start_with} set={v => put({ start_with: v as Looks['start_with'] })} of={[['used', 'What you use most'], ['recent', 'What is new'], ['nothing', 'Only the search field']]} /></Row>
      </Group>
      <Group title="Tabs" hint="Drag them into your order. Those switched off never show, the others when they have something."><Tabs now={l.tabs as Tab[]} set={tabs => put({ tabs })} /></Group>
      <Group title="Opening and closing">
        <Row name="Open Crowler" hint={KEYS_HINT ?? 'Works in every app'}><Keys label="Open Crowler" now={l.shortcut} plain="Alt+Space" set={shortcut => put({ shortcut })} everywhere /></Row>
        <Row name="Open the picture wall" hint="Works in every app"><Keys label="Open the picture wall" now={l.wall_shortcut} plain="" set={wall_shortcut => put({ wall_shortcut })} everywhere /></Row>
        <Row name="Close when you click elsewhere"><Toggle on={l.close_on_blur} set={close_on_blur => put({ close_on_blur })} label="Close when you click elsewhere" /></Row>
        <Row name="Remember what I typed" hint="When you open it again soon"><Choose label="Remember what I typed" now={String(l.remember_seconds)} set={v => put({ remember_seconds: Number(v) })} of={[['0', 'Never'], ['30', 'For half a minute'], ['90', 'For a minute and a half'], ['600', 'For ten minutes'], ['86400', 'For a day']]} /></Row>
        <Row name="Start when I log in"><Toggle on={l.start_at_login} set={start_at_login => put({ start_at_login })} label="Start when I log in" /></Row>
        <Row name={mac ? 'Show in the Dock' : 'Show in the taskbar'}><Toggle on={l.in_dock} set={in_dock => put({ in_dock })} label={mac ? 'Show in the Dock' : 'Show in the taskbar'} /></Row>
      </Group>
      <Group title="Keys in the search window">
        {(Object.keys(DOES) as Does[]).map(d => {
          const now = keyOf(d), twice = (Object.keys(DOES) as Does[]).find(o => o !== d && keyOf(o).toLowerCase() === now.toLowerCase())
          return <Row key={d} name={DOES[d]} hint={twice && <span className="bad">Also set for “{DOES[twice]}”</span>}><Keys label={DOES[d]} now={now} plain={KEYS_AT_FIRST[d]} set={k => void set({ look: { keys: { [d]: k === KEYS_AT_FIRST[d] ? null : k } } } as never)} /></Row>
        })}
        <Row name="A tab by its number"><kbd>{keys('Mod+1')}</kbd> to <kbd>{keys('Mod+9')}</kbd></Row>
      </Group>
      <Group title="Your own styles" hint="CSS, added after Crowler’s own. The window follows as soon as you leave the field.">
        <Field label="Your own styles" now={l.css} set={css => put({ css })} hint={'.row { border-radius: 4px }'} wide mono lines={5} />
      </Group>
    </>
  )
}

function Tabs({ now, set: put }: { now: Tab[]; set: (t: Tab[]) => void }) {
  // one that is switched off keeps its usual place, after the one it follows
  const order = now.filter(t => TABS.includes(t))
  TABS.forEach((t, i) => { if (!order.includes(t)) order.splice(order.indexOf(TABS.slice(0, i).findLast(x => order.includes(x))!) + 1, 0, t) })
  const on = (t: Tab) => !now.length || now.includes(t)
  const [held, setHeld] = useState<Tab | null>(null)
  // every tab on, in the usual order, is what an empty list says
  const keep = (all: Tab[], off: (t: Tab) => boolean) => { const v = all.filter(t => !off(t)); put(v.length === TABS.length && v.every((t, i) => t === TABS[i]) ? [] : v) }
  const move = (t: Tab, to: number) => { const rest = order.filter(x => x !== t); rest.splice(Math.max(0, to), 0, t); keep(rest, x => !on(x)) }
  return (
    <div className="tabset">
      {order.map((t, i) => (
        <button
          type="button" key={t} draggable aria-pressed={on(t)} title={`${on(t) ? 'Shown' : 'Not shown'}. ${keys('Alt+ArrowLeft')} and ${keys('Alt+ArrowRight')} move it.`} className={held === t ? 'held' : ''}
          onClick={() => { if (on(t) && order.filter(on).length === 1) return; keep(order, x => (x === t ? on(t) : !on(x))) }}
          onKeyDown={e => { if (e.altKey && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) { e.preventDefault(); move(t, i + (e.key === 'ArrowLeft' ? -1 : 1)) } }}
          onDragStart={e => { e.dataTransfer.effectAllowed = 'move'; e.dataTransfer.setData('text/plain', t); setHeld(t) }} onDragEnd={() => setHeld(null)}
          onDragOver={e => { if (held && held !== t) e.preventDefault() }} onDrop={e => { e.preventDefault(); if (held) move(held, i); setHeld(null) }}
        >
          {on(t) && <Glyph of="check" size={13} bold />}{GROUPS[t]}
        </button>
      ))}
    </div>
  )
}

export const showKeys = (k: string) => <button type="button" className="keyb" onClick={() => void app.settings('look')}>{keys(k)}</button>
