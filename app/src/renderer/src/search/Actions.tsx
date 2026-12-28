import { useEffect, useMemo, useRef, useState } from 'react'
import type { Hit } from '@shared/types'
import { app, config, mac, post, set, trouble } from '../lib/app'
import { folderOf } from '../lib/collections'
import { type Does, isFile, keyOf, keys } from '../lib/say'
import { Over } from '../parts/bits'
import { Glyph } from '../parts/glyphs'

export interface Act { id: string; name: string; glyph: Glyph; key?: string; run: () => void }

/** Everything that can be done with a result. */
export function actsFor(h: Hit, words: string, go: { ask: (only: number) => void; similar: (h: Hit) => void; inside: (folder: string) => void; changed: () => void; say: (t: string) => void }): Act[] {
  const i = h.item, file = isFile(i), c = config.now
  const key = (d: Does) => keyOf(d)
  const does = async (p: Promise<string>, done?: string) => { try { const bad = await p; if (bad) go.say(bad); else if (done) go.say(done) } catch (e) { trouble(e) } }
  const acts: (Act | false)[] = [
    !!i.open && { id: 'open', name: i.kind === 'app' ? 'Open the app' : 'Open', glyph: 'open', key: key('open'), run: () => void does(app.open(i.id, 'open', words)) },
    file && { id: 'folder', name: mac ? 'Show in Finder' : 'Show in folder', glyph: 'folder', key: key('folder'), run: () => void does(app.open(i.id, 'folder', words)) },
    file && mac && { id: 'look', name: 'Quick look', glyph: 'look', key: key('look'), run: () => void does(app.open(i.id, 'look', words)) },
    { id: 'ask', name: 'Ask about this', glyph: 'ask', run: () => go.ask(i.id) },
    { id: 'similar', name: 'Find similar', glyph: 'search', key: key('similar'), run: () => go.similar(h) },
    file && i.kind !== 'app' && { id: 'inside', name: i.kind === 'folder' ? 'Look in this folder' : 'Look in its folder', glyph: 'stack', key: key('inside'), run: () => go.inside(i.kind === 'folder' ? i.open : folderOf(i.open)) },
    typeof i.extra.resume === 'string' && { id: 'resume', name: 'Copy the command that goes on with it', glyph: 'session', run: () => void does(app.copy(String(i.extra.resume)).then(() => ''), 'Copied. Paste it in a terminal.') },
    !!i.open && { id: 'copy', name: file ? 'Copy path' : 'Copy link', glyph: 'copy', key: key('copy'), run: () => void does(app.copy(i.open).then(() => ''), 'Copied') },
    (i.kind === 'image' || h.picture) && { id: 'copypic', name: 'Copy picture', glyph: 'image', run: () => void does(app.copyPicture(i.id, h.picture ? h.chunk : 0), 'Copied') },
    { id: 'pin', name: i.pinned ? 'Unpin' : 'Pin', glyph: 'pin', key: key('pin'), run: () => void post(`/v1/item/${i.id}/pin`, { on: !i.pinned }).then(go.changed, trouble) },
    ...(c?.actions ?? []).map((a, n): Act | false => (!a.kinds.length || a.kinds.includes(i.kind)) && { id: `own${n}`, name: a.name, glyph: 'play', ...(a.key ? { key: a.key } : {}), run: () => void does(app.act(i.id, n, words)) }),
    i.source === 'files' && i.kind !== 'app' && { id: 'leave', name: i.kind === 'folder' ? 'Leave out this folder' : 'Leave out this file', glyph: 'close', run: () => void set({ files: { skip: [...(c?.files.skip ?? []), i.open] } }).then(() => go.say('Left out from now on. Undo it in Settings, under Files.')) },
    (i.kind === 'page' || i.kind === 'bookmark') && !!site(i.open) && { id: 'leavesite', name: `Leave out ${site(i.open)}`, glyph: 'close', run: () => void set({ browsers: { skip: [...(c?.browsers.skip ?? []), site(i.open)] } }).then(() => go.say('Left out from now on. Undo it in Settings, under Browsers.')) },
  ]
  return acts.filter(a => a !== false)
}
const site = (url: string) => { try { return new URL(url).hostname.replace(/^www\./, '') } catch { return '' } }

export function ActMenu({ acts, at, close }: { acts: Act[]; at: { x: number; y: number } | null; close: () => void }) {
  const [text, setText] = useState('')
  const [on, setOn] = useState(0)
  const field = useRef<HTMLInputElement>(null)
  const shown = useMemo(() => acts.filter(a => a.name.toLowerCase().includes(text.toLowerCase())), [acts, text])
  useEffect(() => { field.current?.focus() }, [])
  const run = (a: Act | undefined) => { if (a) { close(); a.run() } }
  // stays inside the window
  const style = at ? { left: Math.min(at.x, innerWidth - 300), top: Math.min(at.y, innerHeight - 60 - Math.min(9, acts.length) * 34) } : undefined
  return (
    <Over onClose={close} className={`acts-menu ${at ? 'free' : ''}`}>
      <div style={style} className="in">
        <input
          ref={field} value={text} placeholder="What to do" aria-label="What to do"
          onChange={e => { setText(e.target.value); setOn(0) }}
          onKeyDown={e => {
            e.stopPropagation()
            if (e.key === 'ArrowDown') { e.preventDefault(); setOn(Math.min(shown.length - 1, on + 1)) }
            if (e.key === 'ArrowUp') { e.preventDefault(); setOn(Math.max(0, on - 1)) }
            if (e.key === 'Enter') { e.preventDefault(); run(shown[on]) }
            if (e.key === 'Escape') { e.preventDefault(); close() }
          }}
        />
        <div role="menu">
          {shown.map((a, n) => (
            <button type="button" role="menuitem" key={a.id} className={n === on ? 'on' : ''} onMouseMove={() => setOn(n)} onClick={() => run(a)}>
              <Glyph of={a.glyph} size={16} /><span>{a.name}</span>{a.key && <kbd>{keys(a.key)}</kbd>}
            </button>
          ))}
          {!shown.length && <p>Nothing fits.</p>}
        </div>
      </div>
    </Over>
  )
}
