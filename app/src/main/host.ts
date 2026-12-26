import { BrowserWindow, type Session, app, session } from 'electron'
import type { Account } from '@shared/types'
import type { Engine } from './engine'
import { inside } from './inside'

type Call = { call: number } & (
  | { do: 'render'; url: string; profile: string; picture: boolean }
  | { do: 'cookies'; url: string; profile: string }
  | { do: 'agent'; profile: string }
  | { do: 'account'; account: Account; key: string; cursor: string }
  | { do: 'stop' }
)

/** How many pages are opened at once. */
const AT_ONCE = 2

/** The browser Crowl's windows say they are: the one they are, without the app's own name in it. */
export const agent = () => session.defaultSession.getUserAgent().replace(/ (Crowl|crowl|Electron)\/\S+/g, '')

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

const ready = new Set<Session>()
/** Where a sign-in lives, apart from everything else. Without a name: a visitor nobody knows, forgotten at the end. */
export const profile = (name: string) => made(name ? `persist:${name}` : 'visitor')
/** For what Crowl asks by itself and without a sign-in, apart from the pages a visitor opens. */
export const bare = () => made('bare')
function made(place: string): Session {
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
export function host(engine: Engine, read: (a: Account, key: string, cursor: string, hand: (batch: object) => Promise<void>, stop: AbortSignal) => Promise<void>): void {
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

/** How long nothing may have come, in milliseconds, until a page is taken for finished: one with text on it, and one
 * that still shows nothing. */
const WRITTEN = 200, EMPTY = 600

/** Opens a page out of sight, lets its own code run, and hands back what is there then. */
async function render(url: string, name: string, picture: boolean): Promise<object> {
  const s = profile(name), home = await inside(url, s)
  opened.add(s)
  const w = new BrowserWindow({ width: 1280, height: 1600, show: false, webPreferences: { session: s, sandbox: true, contextIsolation: true, nodeIntegration: false, offscreen: true, backgroundThrottling: false, webgl: false, spellcheck: false, autoplayPolicy: 'user-gesture-required' } })
  const c = w.webContents, id = c.id, p: Opening = { home, asked: new Set(), quiet: Date.now() }
  opening.set(id, p)
  // calls between browsers go past the check above
  c.setWebRTCIPHandlingPolicy('disable_non_proxied_udp')
  c.setAudioMuted(true)
  c.setFrameRate(4)
  c.setWindowOpenHandler(() => ({ action: 'deny' }))
  c.on('will-prevent-unload', e => e.preventDefault())
  const read = async () => {
    // a page that leads on to another at once breaks its own opening off: then the other counts
    const loaded = w.loadURL(url).catch((e: { code?: string }) => { if (e.code !== 'ERR_ABORTED') throw e })
    await Promise.race([loaded, wait(25_000)])
    // until nothing has come for a moment (some pages never stop asking: then after a while)
    const still = () => p.asked.size || c.isLoading() ? 0 : Date.now() - p.quiet
    for (const t = Date.now(); Date.now() - t < 8000 && still() < EMPTY;) {
      const written = still() >= WRITTEN && await c.executeJavaScriptInIsolatedWorld(999, [{ code: 'document.body?.innerText.length > 200' }])
      // the page answers once its code has nothing to do, and that may just have asked for more
      await wait(50)
      if (written && still() >= WRITTEN) break
    }
    const html = await c.executeJavaScriptInIsolatedWorld(999, [{ code: 'document.documentElement.outerHTML' }]) as string
    const shot = picture ? await Promise.race([c.capturePage(), wait(5000).then(() => null)]) : null
    return { html, url: c.getURL(), picture: shot && !shot.isEmpty() ? shot.resize({ width: 1024 }).toJPEG(80).toString('base64') : null }
  }
  try {
    // one that never comes to an end must not keep the others waiting
    return await Promise.race([read(), wait(45_000).then(() => { throw new Error('The page took too long to open.') })])
  } finally {
    opening.delete(id)
    if (!w.isDestroyed()) w.destroy()
  }
}

app.on('web-contents-created', (_e, c) => {
  // nothing inside a window of ours may bring in another
  c.on('will-attach-webview', e => e.preventDefault())
})
