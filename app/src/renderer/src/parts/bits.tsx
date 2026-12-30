import { Component, type DragEvent, type ReactNode, useEffect, useRef, useState } from 'react'
import type { Hit, Item, Kind } from '@shared/types'
import { app, trouble, wrong } from '../lib/app'
import { isFile } from '../lib/say'
import { Glyph, ofKind } from './glyphs'

/** For what stands for a file: it can be dragged into a mail, a folder or a chat. */
export const dragged = (i: Item) => ({ draggable: isFile(i), onDragStart: (e: DragEvent) => { e.preventDefault(); if (isFile(i)) void app.drag(i.id).catch(trouble) } })

/** Text with what matched in it marked: every second piece is a match. */
export function Marked({ p }: { p: string[] }) {
  return <>{p.map((s, i) => (i % 2 ? <mark key={i}>{s}</mark> : s))}</>
}

/** Marks words in a text: those that begin with one of `words`, compared without case and accents. */
export function markWords(text: string, words: string[]): string[] {
  const want = words.map(fold).filter(w => w.length > 1)
  if (!want.length) return [text]
  const out = ['']
  for (const m of text.matchAll(/[\p{L}\p{N}\p{M}]+|[^\p{L}\p{N}\p{M}]+/gu)) {
    const s = m[0], f = fold(s), hit = want.some(w => f.startsWith(w))
    // what stands between two matches that follow each other belongs to them
    if (hit === (out.length % 2 === 0)) out[out.length - 1] += s
    else out.push(s)
  }
  return out
}
export const fold = (s: string) => s.normalize('NFKD').replace(/\p{M}/gu, '').toLowerCase()

/** Whether a website's icon is dark lines on nothing, as GitHub's is: on the dark window it needs something light behind it. */
function dim(img: HTMLImageElement): boolean {
  const c = document.createElement('canvas'), side = c.width = c.height = 24
  const x = c.getContext('2d', { willReadFrequently: true })
  if (!x) return false
  x.drawImage(img, 0, 0, side, side)
  const d = x.getImageData(0, 0, side, side).data
  let there = 0, light = 0
  for (let i = 0; i < d.length; i += 4) {
    const a = d[i + 3]! / 255
    there += a
    light += a * (0.21 * d[i]! + 0.72 * d[i + 1]! + 0.07 * d[i + 2]!) / 255
  }
  return there > 0 && there < side * side * 0.9 && light / there < 0.3
}

/** The icon of the app or file an item is of; a drawn one where there is none. */
export function Icon({ item, source, kind, size = 34, letter }: { item?: number; source?: string; kind: Kind; size?: number; /** Stands in before a service's own icon is known: a letter and a colour. */ letter?: [string, string] | undefined }) {
  const src = item !== undefined ? `/icon/item/${item}` : `/icon/source/${encodeURIComponent(source ?? '')}`
  const [none, setNone] = useState(''), [here, setHere] = useState(''), [dark, setDark] = useState(false)
  const drawn = letter
    ? <span className="face drawn letter" aria-hidden style={{ width: size, height: size, background: letter[1], fontSize: size * 0.52 }}>{letter[0]}</span>
    : <span className={`face drawn ${none === src ? '' : 'late'}`} style={{ width: size, height: size }}><Glyph of={ofKind(kind)} size={size * 0.6} /></span>
  if (none === src) return drawn
  return (
    <span className={`face hold ${item === undefined ? 'svc' : ''} ${dark ? 'dim' : ''}`} style={{ width: size, height: size }}>
      {here !== src && drawn}
      <img src={src} width={size} height={size} alt="" draggable={false} onLoad={e => { setHere(src); setDark(!!source?.includes(':') && dim(e.currentTarget)) }} onError={() => setNone(src)} />
    </span>
  )
}

const OWN: Kind[] = ['file', 'document', 'sheet', 'slides', 'code', 'audio', 'app', 'folder', 'video']
/** What stands before a result: a picture shows itself, a film the moment that was found, a file its icon, anything else its app. */
export function Face({ hit, size = 34 }: { hit: Pick<Hit, 'item'> & { chunk?: number }; size?: number }) {
  const { item } = hit
  const src = item.kind === 'video' && hit.chunk ? `/v1/picture/${hit.chunk}` : `/v1/item/${item.id}/picture`
  const [none, setNone] = useState('')
  if ((item.kind === 'image' || item.kind === 'video') && none !== src) return <img className="face shot" src={`${src}?most=${size > 60 ? 360 : 120}`} width={size} height={size} alt="" draggable={false} onError={() => setNone(src)} />
  return OWN.includes(item.kind) ? <Icon item={item.id} kind={item.kind} size={size} /> : <Icon source={item.source} kind={item.kind} size={size} />
}

/** A small panel over the window that closes when something else is clicked. */
export function Over({ onClose, className = '', children }: { onClose: () => void; className?: string; children: ReactNode }) {
  const box = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const away = (e: PointerEvent) => { if (!box.current?.contains(e.target as Node) && !(e.target as Element).closest('[data-over]')) onClose() }
    addEventListener('pointerdown', away, true)
    return () => removeEventListener('pointerdown', away, true)
  }, [onClose])
  return <div ref={box} className={`over ${className}`}>{children}</div>
}

/** Words the model wrote: paragraphs, lists, headings, code, bold, and the numbers of its sources. */
export function Written({ text, cite }: { text: string; cite?: (n: number) => ReactNode }) {
  const blocks: ReactNode[] = []
  let list: string[] = [], ordered = false
  const flush = () => {
    if (!list.length) return
    const items = list.map((l, i) => <li key={i}><Line text={l} cite={cite} /></li>)
    blocks.push(ordered ? <ol key={blocks.length}>{items}</ol> : <ul key={blocks.length}>{items}</ul>)
    list = []
  }
  const parts = text.split(/```[^\n]*\n([\s\S]*?)(?:```|$)/)
  parts.forEach((part, n) => {
    if (n % 2) { flush(); blocks.push(<pre key={blocks.length}>{part}</pre>); return }
    for (const line of part.split('\n')) {
      const item = /^\s*(?:[-*•]|(\d+)[.)])\s+(.*)$/.exec(line)
      if (item) { if (list.length && ordered !== !!item[1]) flush(); ordered = !!item[1]; list.push(item[2] ?? ''); continue }
      if (!line.trim()) { flush(); continue }
      flush()
      const head = /^#{1,6}\s+(.*)$/.exec(line)
      blocks.push(head ? <h4 key={blocks.length}><Line text={head[1] ?? ''} cite={cite} /></h4> : <p key={blocks.length}><Line text={line} cite={cite} /></p>)
    }
  })
  flush()
  return <>{blocks}</>
}
/** "… on 8 January [1], [2]." → "… on 8 January. [1][2]": a full stop does not hang behind the numbers. */
export const closed = (s: string) => s.replace(/(?<=\d)\](?:\s*,)?\s*(?=\[\d)/g, ']').replace(/\s*((?:\[\d+(?:\s*[,;]\s*\d+)*\])+)([.,;:!?。，、！？]+)/g, '$2 $1')
function Line({ text, cite }: { text: string; cite?: ((n: number) => ReactNode) | undefined }) {
  return (
    <>
      {(cite ? closed(text) : text).split(/(\*\*[^*]+\*\*|`[^`]+`|\[\d+(?:\s*[,;]\s*\d+)*\])/).map((s, i) => {
        if (i % 2 === 0) return s
        if (s.startsWith('**')) return <b key={i}>{s.slice(2, -2)}</b>
        if (s.startsWith('`')) return <code key={i}>{s.slice(1, -1)}</code>
        return cite ? <span key={i}>{s.slice(1, -1).split(/[,;]/).map(n => <span key={n}>{cite(Number(n))}</span>)}</span> : s
      })}
    </>
  )
}

interface Guarded { /** What is shown in it: with another one it starts afresh. */ of?: unknown; /** Shown instead, when it fails. */ none?: ReactNode; children: ReactNode }
/** When a part of the window fails, it says so and can be tried again, instead of leaving nothing. */
export class Guard extends Component<Guarded, { failed: string; of: unknown }> {
  override state = { failed: '', of: this.props.of }
  static getDerivedStateFromError(e: unknown) { return { failed: wrong(e) || 'It did not say why.' } }
  static getDerivedStateFromProps(p: Guarded, s: { of: unknown }) { return p.of === s.of ? null : { failed: '', of: p.of } }
  override render() {
    if (!this.state.failed) return this.props.children
    return this.props.none ?? <div className={`blank ${this.props.of === undefined ? 'app' : ''}`}><h3>Something here broke</h3><p>{this.state.failed}</p><button type="button" className="btn p" onClick={() => this.setState({ failed: '' })}>Try again</button></div>
  }
}
