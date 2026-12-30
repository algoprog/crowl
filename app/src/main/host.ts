import { BrowserWindow, type Session, type WebContents, app, session } from 'electron'
import type { Account } from '@shared/types'
import type { Engine } from './engine'
import { inside } from './inside'
import { looks } from './picture'
import type { Sought } from './results'
import { settled } from './settled'

type Call = { call: number } & (
  | { do: 'render'; url: string; profile: string; picture: boolean }
  | { do: 'cookies'; url: string; profile: string }
  | { do: 'agent'; profile: string }
  | ({ do: 'results' } & Sought)
  | { do: 'account'; account: Account; key: string; cursor: string }
  | { do: 'stop' }
)

/** How many pages are opened at once. */
const AT_ONCE = 2

/** The browser Crowler's windows say they are: the one they are, without the app's own name in it. */
export const agent = () => session.defaultSession.getUserAgent().replace(/ (Crowler|crowler|Electron)\/\S+/g, '')

/** What a page opened for the engine still waits for. */
interface Opening { home: boolean; asked: Set<number>; quiet: number }
/** The pages being opened, by the number of their window. */
const opening = new Map<number, Opening>()
/** Where pages were opened for the engine. What has no window there is a helper that one of them has left behind. */
const opened = new WeakSet<Session>()
/** These may last as long as the page does. */
const LASTING = new Set(['webSocket', 'media', 'ping', 'cspReport'])

/** A session tells only one listener of its requests, so this one serves all the pages opened in it. */
function follow(s: Session): void {
  const page = (d: { webContentsId?: number }) => opening.get(d.webContentsId ?? -1)
  s.webRequest.onBeforeRequest((d, go) => {
    const p = page(d)
    if (!p && (d.webContentsId !== undefined || !opened.has(s))) { go({}); return }
    if (p && !LASTING.has(d.resourceType)) { p.asked.add(d.id); p.quiet = Date.now() }
    // a public page has no business inside this computer or its network, and neither have its helpers
    const wrong = async () => !(p ? p.home : d.referrer && await inside(d.referrer, s)) && await inside(d.url, s)
    void wrong().catch(() => true).then(cancel => { if (cancel) p?.asked.delete(d.id); go({ cancel }) })
  })
  const ended = (d: { id: number; webContentsId?: number }) => { const p = page(d); if (p?.asked.delete(d.id)) p.quiet = Date.now() }
  s.webRequest.onCompleted(ended)
  s.webRequest.onErrorOccurred(ended)
}

/** Looks after a page that is opened for the engine, until it is closed: it opens no windows, makes no sound, and gets no
 * further than the web. `home`: it lies inside this computer's network itself. */
export function tend(c: WebContents, s: Session, home: boolean): Opening {
  const id = c.id, p: Opening = { home, asked: new Set(), quiet: Date.now() }
  opened.add(s)
  opening.set(id, p)
  c.once('destroyed', () => opening.delete(id))
  // calls between browsers go past the check above
  c.setWebRTCIPHandlingPolicy('disable_non_proxied_udp')
  c.setAudioMuted(true)
  c.setWindowOpenHandler(() => ({ action: 'deny' }))
  c.on('will-prevent-unload', e => e.preventDefault())
  return p
}

const ready = new Set<Session>()
/** Where a sign-in lives, apart from everything else. Without a name: a visitor nobody knows, forgotten at the end. */
export const profile = (name: string) => made(name ? `persist:${name}` : 'visitor')
/** For what Crowler asks by itself and without a sign-in, apart from the pages a visitor opens. */
export const bare = () => made('bare')
export function made(place: string): Session {
  const s = session.fromPartition(place)
  if (!ready.has(s)) {
    ready.add(s)
    s.setUserAgent(agent())
    // pages get no camera, no place, no notes, nothing of the computer
    s.setPermissionRequestHandler((_w, _p, answer) => answer(false))
    s.setPermissionCheckHandler(() => false)
    s.on('will-download', e => e.preventDefault())
    follow(s)
  }
  return s
}

/** Does what only a browser window can, for the engine. */
export function host(engine: Engine, read: (a: Account, key: string, cursor: string, hand: (batch: object) => Promise<void>, stop: AbortSignal) => Promise<void>, results: (o: Sought) => Promise<object>): void {
  const stops = new Map<number, AbortController>()
  let busy = 0
  const line: (() => void)[] = []
  const turn = async () => { if (busy >= AT_ONCE) await new Promise<void>(go => line.push(go)); busy++ }
  const next = () => { busy--; line.shift()?.() }
  const say = (id: number, v: object) => engine.ask<{ heard: boolean }>('POST', `/v1/calls/${id}`, v).then(a => a.heard, () => false)

  const answer = async (c: Call): Promise<object> => {
    switch (c.do) {
      case 'render': {
        await turn()
        try { return await render(c.url, c.profile, c.picture) } finally { next() }
      }
      case 'cookies': return { cookies: (await profile(c.profile).cookies.get({ url: c.url })).map(k => [k.name, k.value]) }
      case 'agent': return { agent: agent() }
      // somebody may be waiting: this goes before all that is only read ahead
      case 'results': return results(c)
      default: return {}
    }
  }
  void engine.listen('/v1/calls', (c: Call) => {
    if (c.do === 'stop') { stops.get(c.call)?.abort(); return }
    if (c.do === 'account') {
      const stop = new AbortController()
      stops.set(c.call, stop)
      // the engine takes the next batch when it is done with the last; when it no longer listens, the reading ends
      const hand = async (b: object) => { if (!await say(c.call, b)) stop.abort() }
      read(c.account, c.key, c.cursor, hand, stop.signal)
        .catch((e: unknown) => say(c.call, { error: e instanceof Error ? e.message : String(e) }))
        .finally(() => stops.delete(c.call))
      return
    }
    void answer(c).catch((e: unknown) => ({ error: e instanceof Error ? e.message : String(e) })).then(v => say(c.call, v))
  })
}

const wait = (ms: number) => new Promise<void>(go => setTimeout(go, ms))


/** Opens a page out of sight, lets its own code run, and hands back what is there then. */
async function render(url: string, name: string, picture: boolean): Promise<object> {
  const s = profile(name), home = await inside(url, s)
  const w = new BrowserWindow({ width: 1280, height: 1600, show: false, webPreferences: { session: s, sandbox: true, contextIsolation: true, nodeIntegration: false, offscreen: true, backgroundThrottling: false, webgl: false, spellcheck: false, autoplayPolicy: 'user-gesture-required' } })
  const c = w.webContents, p = tend(c, s, home)
  c.setFrameRate(4)
  const look = picture ? looks(c) : null
  const read = async () => {
    // a page that leads on to another at once breaks its own opening off: then the other counts
    const loaded = w.loadURL(url).catch((e: { code?: string }) => { if (e.code !== 'ERR_ABORTED') throw e })
    await Promise.race([loaded, wait(25_000)])
    const ask = <T>(code: string) => c.executeJavaScriptInIsolatedWorld(999, [{ code }]) as Promise<T>
    await settled({ still: () => (p.asked.size || c.isLoading() ? 0 : Date.now() - p.quiet), stirred: () => { p.quiet = Date.now() }, ask })
    const html = await ask<string>('document.documentElement.outerHTML')
    const shot = await look?.()
    return { html, url: c.getURL(), picture: shot ? shot.resize({ width: 1024 }).toJPEG(80).toString('base64') : null }
  }
  try {
    // one that never comes to an end must not keep the others waiting
    return await Promise.race([read(), wait(45_000).then(() => { throw new Error('The page took too long to open.') })])
  } finally { if (!w.isDestroyed()) w.destroy() }
}

app.on('web-contents-created', (_e, c) => {
  // nothing inside a window of ours may bring in another
  c.on('will-attach-webview', e => e.preventDefault())
})
