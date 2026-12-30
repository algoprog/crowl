import { join } from 'node:path'
import { BrowserWindow, type Session, type WebContents, WebContentsView, net } from 'electron'
import type { SigningIn, Told } from '@shared/types'
import { profile } from '../host'
import { giveBack, icon } from '../windows'
import type { Who } from './service'
import { type Fetch, SignedOut, TooLarge, Web, type Window } from './web'

const mac = process.platform === 'darwin'
/** Height of the bar above the page, which says where the page is from. */
const BAR = 56
/** Out of the reach of the page's own code. */
const APART = 998

export const SAFE = { sandbox: true, contextIsolation: true, nodeIntegration: false, spellcheck: false } as const
const origin = (url: string) => { try { return new URL(url).origin } catch { return '' } }
const fine = (url: string) => /^https?:/i.test(url) || url === 'about:blank'
const wait = (ms: number) => new Promise<void>(go => setTimeout(go, ms))

/** The most that is taken in at once. */
const MOST = 64 << 20

/** Asks over the connections a browser would use, with the cookies of a sign-in or as a visitor nobody knows. */
export const through = (s: Session, signed = true): Fetch => (url, { method, headers, body, signal }) => new Promise((go, no) => {
  signal?.throwIfAborted()
  // Electron would send a key on to wherever it is led, so nothing is followed here
  const r = net.request({ method, url, session: s, credentials: signed ? 'include' : 'omit', redirect: 'manual', cache: 'no-store' })
  const stop = () => { no(signal?.reason); r.abort() }
  signal?.addEventListener('abort', stop, { once: true })
  const done = (status: number, of: Record<string, string | string[]>, all: Buffer | null) => {
    signal?.removeEventListener('abort', stop)
    const h = new Headers()
    for (const [k, v] of Object.entries(of)) h.set(k, Array.isArray(v) ? v.join(', ') : v)
    go(Object.defineProperty(new Response(status === 204 || status === 205 || status === 304 ? null : all as BodyInit | null, { status, headers: h }), 'url', { value: url }))
  }
  for (const [k, v] of Object.entries(headers)) r.setHeader(k, v)
  r.on('redirect', (status, _method, to) => { done(status, { location: to }, null); r.abort() })
  r.on('response', m => {
    const all: Buffer[] = []
    let size = 0
    m.on('data', d => { size += d.length; if (size > MOST) { no(new TooLarge()); r.abort() } else all.push(d) })
    m.on('error', () => no(new Error('The answer was cut off.')))
    m.on('end', () => done(m.statusCode, m.headers, Buffer.concat(all)))
  })
  r.on('login', (_who, answer) => answer())
  r.on('error', no)
  r.end(body)
})

/** Pages lead nowhere but to other pages: not into another app, and not to a file. */
function tie(c: WebContents): void {
  const only = (e: { preventDefault(): void; url: string }) => { if (!fine(e.url)) e.preventDefault() }
  c.on('will-navigate', only)
  c.on('will-frame-navigate', only)
  c.on('will-redirect', only)
}

/**
 * Cookies meant to end with the browser are kept a while longer, as "stay signed in" does: the user signs in once.
 * They live in this account's own store, which the system encrypts.
 */
export async function settle(s: Session): Promise<void> {
  const until = Date.now() / 1000 + 60 * 86_400
  for (const c of await s.cookies.get({ session: true })) {
    const url = `${c.secure ? 'https' : 'http'}://${c.domain?.replace(/^\./, '') ?? ''}${c.path ?? '/'}`
    await s.cookies.set({ url, name: c.name, value: c.value, ...(c.hostOnly ? {} : { domain: c.domain }), path: c.path, secure: c.secure, httpOnly: c.httpOnly, sameSite: c.sameSite, expirationDate: until }).catch(() => {})
  }
  await s.cookies.flushStore()
  s.flushStorageData()
}

/** Why a page did not come, by the browser's own name for it: "ERR_INTERNET_DISCONNECTED". */
export const unopened = (why: string) => `This page could not be opened (${why.replace(/^ERR_/, '').replace(/_/g, ' ').toLowerCase()}). Check the internet connection.`

/** A page of a service in a window of ours, out of sight until it is shown: then a bar above it says where it is from, and
 * what to do. */
export function framed(title: string, s: Session, first: SigningIn) {
  const w = new BrowserWindow({
    width: 980, height: 780, minWidth: 460, minHeight: 420, show: false, title, fullscreenable: false, ...icon,
    ...(mac ? { titleBarStyle: 'hiddenInset' as const, trafficLightPosition: { x: 18, y: 20 } } : { autoHideMenuBar: true }),
    webPreferences: { ...SAFE, preload: join(import.meta.dirname, '../preload/index.cjs') },
  })
  w.webContents.on('will-navigate', e => e.preventDefault())
  w.webContents.setWindowOpenHandler(() => ({ action: 'deny' }))
  const view = new WebContentsView({ webPreferences: { ...SAFE, session: s } }), c = view.webContents
  w.contentView.addChildView(view)
  const fit = () => { const [width = 0, height = 0] = w.getContentSize(); view.setBounds({ x: 0, y: BAR, width, height: Math.max(0, height - BAR) }) }
  fit()
  w.on('resize', fit)
  tie(c)
  let now = first, hears = false
  const say = (p: Partial<SigningIn>) => { now = { ...now, ...p }; if (hears && !w.isDestroyed()) w.webContents.send('told', { what: 'signing-in', value: now } satisfies Told) }
  w.webContents.on('did-finish-load', () => { hears = true; say({}) })
  for (const e of ['did-navigate', 'did-navigate-in-page', 'did-finish-load'] as const) c.on(e as 'did-navigate', () => say({ address: c.getURL() }))
  const show = (then?: () => void) => {
    w.once('ready-to-show', () => { w.show(); w.focus(); c.focus(); then?.() })
    void w.loadURL('crowler://app/signin.html')
  }
  return { w, c, say, show }
}

/** The window the user signs in with now. There is only one. */
let open: { w: BrowserWindow; done: () => void } | null = null
export const signingIn = {
  done: () => open?.done(),
  cancel: () => open?.w.close(),
}

/**
 * Opens the service's own page in a window of ours. It closes by itself once `who` knows who signed in; without
 * `who`, when the user says so. Null: closed before that. What is typed goes to the service only.
 */
export function signIn(o: { name: string; start: string; profile: string; hosts?: RegExp; who?: (web: Web) => Promise<Who | null> }): Promise<Who | null> {
  open?.w.close()
  const s = profile(o.profile), { w, c, say, show } = framed(`Sign in to ${o.name}`, s, { name: o.name, address: o.start, by: o.who ? 'itself' : 'user', state: 'open', said: '' })

  // some services sign in through a window of another one ("Continue with…"): it opens beside, and says where it is from
  const windows = new Set<WebContents>([c])
  const watch = (x: WebContents) => {
    x.setWindowOpenHandler(({ url }) => (fine(url) ? { action: 'allow', overrideBrowserWindowOptions: { width: 520, height: 700, parent: w, autoHideMenuBar: true, fullscreenable: false, title: new URL(url === 'about:blank' ? x.getURL() : url).host, webPreferences: { ...SAFE, session: s } } } : { action: 'deny' }))
    x.on('did-create-window', child => {
      const k = child.webContents
      windows.add(k)
      tie(k)
      watch(k)
      child.on('page-title-updated', e => { e.preventDefault(); child.setTitle(origin(k.getURL()).replace(/^https?:\/\//, '')) })
      child.on('closed', () => { windows.delete(k); void look() })
    })
    for (const e of ['did-navigate', 'did-navigate-in-page', 'did-finish-load'] as const) x.on(e as 'did-navigate', () => void look())
  }

  return new Promise(resolve => {
    let ended = false, busy = false, last = 0
    const end = async (who: Who | null) => {
      if (ended) return
      ended = true
      clearInterval(clock)
      if (who) {
        say({ state: 'done', said: who.name })
        await settle(s).catch(() => {})
        await wait(o.who ? 900 : 0)
      }
      if (!w.isDestroyed()) w.close()
      resolve(who)
    }
    /** Is somebody signed in by now? Asked after each page, and now and then for pages that change by themselves. */
    look = async (asked = false) => {
      if (!o.who || ended || busy || (!asked && Date.now() - last < 1200) || c.isDestroyed()) return
      if (o.hosts && !asked && ![...windows].some(x => !x.isDestroyed() && fine(x.getURL()) && o.hosts!.test(new URL(x.getURL()).host))) return
      busy = true
      last = Date.now()
      const hidden = new Hidden(s, c)
      try {
        const who = await o.who(new Web(through(s), 100, undefined, hidden))
        if (who) await end(who)
        else if (asked) say({ said: 'Crowler does not see yet that you are signed in.' })
      } catch (e) {
        // while pages still change this means little; when the user asks, it says what is wrong
        if (asked) say({ said: e instanceof Error && !(e instanceof SignedOut) ? e.message : 'Crowler does not see yet that you are signed in.' })
      } finally {
        busy = false
        hidden.close()
      }
    }
    const clock = setInterval(() => void look(), 2500)
    c.on('did-fail-load', (_e, code, why, _url, main) => { if (main && code !== -3) say({ said: unopened(why) }) })
    c.on('did-start-navigation', e => { if (e.isMainFrame) say({ said: '' }) })
    watch(c)
    open = { w, done: () => void (o.who ? look(true) : end({ name: o.name, me: '' })) }
    w.on('close', () => { if (open?.w === w) open = null; for (const x of windows) if (!x.isDestroyed()) x.close() })
    w.on('closed', () => { void end(null); giveBack() })
    show()
    void c.loadURL(o.start).catch(() => {})
  })
}
let look: (asked?: boolean) => Promise<void> = async () => {}

/** A page of a service, out of sight: for what only its own code knows or does. */
export class Hidden implements Window {
  readonly #s: Session
  /** The page in front of the user, when it is of the same place. */
  readonly #near: WebContents | null
  #w: BrowserWindow | null = null
  /** The place whose page opened last. */
  #at = ''

  constructor(s: Session, near: WebContents | null = null) {
    this.#s = s
    this.#near = near
  }

  #page(): WebContents {
    if (this.#w && !this.#w.isDestroyed()) return this.#w.webContents
    const w = new BrowserWindow({ width: 1280, height: 900, show: false, webPreferences: { ...SAFE, session: this.#s, backgroundThrottling: false, webgl: false, autoplayPolicy: 'user-gesture-required', images: false } })
    w.webContents.setAudioMuted(true)
    w.webContents.setWindowOpenHandler(() => ({ action: 'deny' }))
    w.webContents.on('will-prevent-unload', e => e.preventDefault())
    tie(w.webContents)
    this.#w = w
    return w.webContents
  }

  async run<T>(page: string, code: string): Promise<T> {
    const n = this.#near
    if (n && !n.isDestroyed() && origin(n.getURL()) === origin(page)) return await n.executeJavaScriptInIsolatedWorld(APART, [{ code }]) as T
    const c = this.#page(), to = origin(page)
    if (this.#at !== to || c.isCrashed() || origin(c.getURL()) !== to) {
      this.#at = ''
      // a page that goes on to another one at once counts as opened
      const opened = await Promise.race([c.loadURL(page).then(() => true, (e: { code?: string }) => e.code === 'ERR_ABORTED'), wait(30_000).then(() => false)])
      if (!opened) throw new Error(`${new URL(page).host} could not be reached.`)
      // sent on to another place: to where one signs in
      if (origin(c.getURL()) !== to) throw new SignedOut()
      this.#at = to
    }
    return await c.executeJavaScriptInIsolatedWorld(APART, [{ code }]) as T
  }

  async cookie(url: string, name: string): Promise<string | null> { return (await this.#s.cookies.get({ url, name }))[0]?.value ?? null }

  close(): void {
    if (this.#w && !this.#w.isDestroyed()) this.#w.destroy()
    this.#w = null
  }
}
