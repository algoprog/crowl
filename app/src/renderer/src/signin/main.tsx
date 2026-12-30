import { createRoot } from 'react-dom/client'
import type { SigningIn } from '@shared/types'
import { Kept, app, load, useLook } from '../lib/app'
import { Glyph } from '../parts/glyphs'
import '../style/base.css'
import './signin.css'

const state = new Kept<SigningIn | null>(null)
// heard from the first moment on: the app tells it as soon as this page is there
window.crowler.told(t => { if (t.what === 'signing-in') state.set(t.value) })

/** What to do, by who ends it. */
const DO: Record<SigningIn['by'], (name: string) => string> = {
  itself: name => `Sign in to ${name}. This window then closes by itself.`,
  answer: name => `${name} has a question before it shows what it found. Answer it here, and Crowler goes on by itself.`,
  user: () => 'Sign in, then press Done.',
}

/** The bar over a page of a service: where that page really is from, and what to do. */
function Bar() {
  useLook()
  const s = state.use()
  if (!s) return null
  const u = URL.canParse(s.address) ? new URL(s.address) : null, safe = u?.protocol === 'https:' || u?.hostname === 'localhost' || u?.hostname === '127.0.0.1'
  const what = s.state === 'done' ? `Signed in${s.said && s.said !== s.name ? `: ${s.said}` : ''}` : s.said || DO[s.by](s.name)
  return (
    <header className={s.state}>
      <div className={safe ? 'at' : 'at bad'} title={s.address}><Glyph of={safe ? 'lock' : 'warn'} size={14} /><b>{u?.host || 'Opening…'}</b></div>
      <p role="status">{s.state === 'done' && <Glyph of="check" size={15} />}{what}</p>
      {s.state === 'open' && s.by !== 'answer' && <button type="button" className={s.by === 'user' ? 'btn p' : 'btn quiet'} onClick={() => void app.signingIn('done')}>{s.by === 'user' ? 'Done' : 'I am signed in'}</button>}
    </header>
  )
}

void load()
createRoot(document.getElementById('root')!).render(<Bar />)
