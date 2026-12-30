import { type ReactNode, useCallback, useEffect, useRef, useState } from 'react'
import type { AtNaget, Patch, Sift } from '@shared/types'
import { api, app, config, get, set, trouble } from '../lib/app'
import { Icon } from '../parts/bits'
import { Glyph } from '../parts/glyphs'
import { Group, Row, Secret, Sure, Toggle } from './fields'

/** Where Naget is, where it hands out its keys and one can take them back, and what it does with what it gets. */
const HOME = 'https://naget.com', KEYS_PAGE = `${HOME}/developer/keys`, PRIVACY = `${HOME}/privacy`
/** What Naget calls itself, and how it looks among other services. */
const NAGET = { name: 'Naget', face: <Icon source="service:naget" kind="page" size={30} letter={['N', '#98782e']} /> }
const Link = ({ to, children }: { to: string; children: string }) => <button type="button" className="link" onClick={() => void app.openAddress(to)}>{children}</button>
const n = (x = 0) => x.toLocaleString(undefined, { maximumFractionDigits: 1 })
/** What the account has left. */
const left = (a: AtNaget) => (a.unlimited ? 'It has all the credits it wants' : a.credits === a.free ? `${n(a.free)} free credits left today` : `${n(a.credits)} credits left, with the ${n(a.free)} free ones of today`)

/** What the last question was answered with. An answer that comes after a later question no longer holds. */
function useLast<T>(ask: () => Promise<T>): [T | null, () => Promise<void>] {
  const [now, setNow] = useState<T | null>(null), last = useRef(0)
  const look = useCallback(async () => { const mine = ++last.current; try { const v = await ask(); if (mine === last.current) setNow(v) } catch (e) { trouble(e) } }, [ask])
  return [now, look]
}
const account = () => get<AtNaget>('/v1/naget')
// (by the name that holds when it is asked: signing in may have set it a moment ago)
const key = async () => { const name = config.now?.web.key; return !!name && (await get<{ set: boolean }>(`/v1/key/${encodeURIComponent(name)}`)).set }

/** What Naget says of the account, asked again whenever there is another one. */
export function useAccount(): [AtNaget | null, () => Promise<void>] {
  const c = config.use(), [a, look] = useLast(account)
  useEffect(() => { void look() }, [look, c?.web.key, c?.naget.account])
  return [a, look]
}

/** Whether there is a key for Naget. Naget itself is not asked. */
export function useKey(): [boolean | null, () => Promise<void>] {
  const c = config.use(), [has, look] = useLast(key)
  useEffect(() => { void look() }, [look, c?.web.key])
  return [has, look]
}

/** Opens Naget's own page to sign in, and says whether it is open. */
function useSignIn(done: () => Promise<void>): [boolean, () => void] {
  const [busy, setBusy] = useState(false)
  const go = async () => { setBusy(true); try { if (await app.signInNaget()) await done() } catch (e) { trouble(e) } finally { setBusy(false) } }
  return [busy, () => void go()]
}

/** The service before there is an account: one signs in there, or enters a key that was made there. `does`: what it is for here. */
export function SignIn({ does, done }: { does: ReactNode; done: () => Promise<void> }) {
  const c = config.use(), [typing, setTyping] = useState(false), [busy, signIn] = useSignIn(done)
  if (!c) return null
  const name = c.web.key || 'naget'
  const typed = async () => { await set({ web: { key: name }, naget: { account: null } }); await done() }
  return (
    <Row
      face={NAGET.face} name={NAGET.name} hint={does}
      under={typing && <div className="ctl"><Secret name={name} label="Key for Naget" onSet={has => { if (has) void typed() }} /><small>Make one at <Link to={KEYS_PAGE}>naget.com/developer/keys</Link></small></div>}
    >
      <button type="button" className="btn p" disabled={busy} onClick={signIn}>{busy ? 'Signing in…' : 'Sign in'}</button>
      {!typing && <button type="button" className="btn" onClick={() => setTyping(true)}>Enter a key</button>}
    </Row>
  )
}

/** The service with its account: whose it is, and what it has left. */
export function Account({ a, look }: { a: AtNaget | null; look: () => Promise<void> }) {
  const c = config.use(), [busy, signIn] = useSignIn(look)
  if (!a || !c) return <Row face={NAGET.face} name={NAGET.name} hint="One moment" />
  if (!a.key) return <SignIn does={<><Link to={HOME}>A search engine for the web</Link>. You sign in on its own page. Crowler then makes a key for itself there, and keeps nothing else of it</>} done={look} />
  const leave = async () => {
    try { await api('PUT', `/v1/key/${encodeURIComponent(c.web.key || 'naget')}`, { key: '' }); await set({ web: { key: null }, naget: { account: null } }); await look() } catch (e) { trouble(e) }
  }
  return (
    <>
      <Row face={NAGET.face} name={NAGET.name} hint={<>{a.name ? `Signed in as ${a.name}` : 'Signed in with your key'}. {a.error ? <span className="bad">{a.error}</span> : left(a)}</>}>
        {a.error && <button type="button" className="btn p" disabled={busy} onClick={signIn}>Sign in again</button>}
        <Sure ask="Take the key away?" run={() => void leave()}>Sign out</Sure>
      </Row>
      <p className="tellwhere"><Glyph of="key" size={15} /><span>The key is in your keychain, and goes to naget.com only. All keys of your account are at <Link to={KEYS_PAGE}>naget.com/developer/keys</Link>.</span></p>
    </>
  )
}

/** Naget's context filter: where it is used, and on what. */
export function Filter() {
  const c = config.use(), [has, look] = useKey(), ready = has === true
  if (!c) return null
  const f = c.naget.filter, any = ready && (f.results || f.answers || f.assistants), model = c.llm.on && !!c.llm.model, all = f.of.mail !== false && f.of.messages !== false
  const put = (filter: Patch<Sift>) => void set({ naget: { filter } })
  const none = has === null ? 'One moment' : 'This needs an account: sign in above'
  return (
    <Group title="Only what answers you" hint="Naget’s context filter picks out of what was found the sentences that answer you. For that it gets what you asked, and the passages that may answer it.">
      {has === false && <SignIn does="Its context filter takes no credits" done={look} />}
      <Row name="In the results" hint={ready ? 'Once you stop typing, the first 10 show the sentences that answer' : none} dim={!ready}><Toggle on={ready && f.results} set={results => put({ results })} label="Pick what answers in the results" disabled={!ready} /></Row>
      <Row name="For answers" hint={!ready ? none : model ? 'The language model reads only what answers, out of twice as many passages' : 'This needs a language model: choose one above'} dim={!ready || !model}><Toggle on={ready && f.answers} set={answers => put({ answers })} label="Pick what answers for the language model" disabled={!ready || !model} /></Row>
      <Row name="For AI assistants" hint={!ready ? none : c.assistants.on ? 'They get these sentences instead of whole passages, and have less to read' : 'This needs an assistant: let one in under AI assistants'} dim={!ready || !c.assistants.on}><Toggle on={ready && f.assistants} set={assistants => put({ assistants })} label="Pick what answers for AI assistants" disabled={!ready || !c.assistants.on} /></Row>
      {any && <Row name="In mail and messages, too" hint={all ? 'Passages of them go to Naget as well' : 'Nothing of them goes to Naget'}><Toggle on={all} set={on => put({ of: { mail: on, messages: on } })} label="Mail and messages, too" /></Row>}
      <p className="tellwhere away"><Glyph of="open" size={15} /><span>{any ? <>Passages of your {all ? 'things' : 'files, notes and pages'} go to naget.com this way, never while you type. <Link to={PRIVACY}>What Naget does with them</Link></> : 'While this is off, nothing that was found goes to naget.com.'}</span></p>
    </Group>
  )
}
