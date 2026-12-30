import { BrowserWindow } from 'electron'
import { SAFE, framed, unopened } from './accounts/window'
import { made, tend } from './host'
import { inside } from './inside'

/** By what one sees what stands on a page with results, each a CSS selector: a result, that there is none, the button that
 * says no to cookies, and a question to the one who asks. The engine knows them for each service. */
type Marks = Record<'there' | 'none' | 'no' | 'asks', string>
export interface Sought { url: string; service: string; marks: Marks; /** Somebody sits at a window of Crowler, and can answer a question. */ person: boolean }
/** What the user has open of Crowler. */
export interface Near { open(): boolean; away(): void; back(): void }

/** So long a page may take, so long it may have come to rest without anything known on it, and so long the user has for a question. */
const LONGEST = 25_000, AT_REST = 3000, ANSWER = 5 * 60_000
/** That there is no result counts once it has stood there so long: before that, some may still be on their way. */
const SURE = 600
const wait = (ms: number) => new Promise<void>(go => setTimeout(go, ms))

/** At each service Crowler is a visitor of its own, whom nobody knows from elsewhere, and who is forgotten when it ends. */
const visitor = (url: string) => made(`results of ${new URL(url).host}`)

/** What stands there now. Whole, but without what only a browser needs, once there are results or the words that there are none. */
const look = (marks: Marks) => `(m => {
  if (document.readyState === 'loading') return {}
  const at = ['there', 'none', 'no', 'asks'].find(k => m[k] && document.querySelector(m[k]))
  if (at !== 'there' && at !== 'none') return { at }
  const all = document.documentElement.cloneNode(true)
  for (const x of all.querySelectorAll('script, style, svg, img, iframe, noscript, template')) x.remove()
  return { at, url: location.href, html: all.outerHTML }
})(${JSON.stringify(marks)})`
interface Seen { at?: keyof Marks; url?: string; html?: string }

/**
 * Opens the page with the results of a service out of sight, as a browser does, and hands it over once they stand there.
 * A question of the service is for the user: they are shown the page, and nothing here answers it. `asks`: nobody did.
 */
export async function results(o: Sought, near: Near): Promise<Seen | { asks: true }> {
  const s = visitor(o.url), { w, c, show } = framed(`A question from ${o.service}`, s, { name: o.service, address: o.url, by: 'answer', state: 'open', said: '' })
  let wrong = '', shown = false, refused = 0, empty = 0, rests = Date.now(), until = Date.now() + LONGEST
  // (its code runs in the page at once. Out of its reach it would only do so when each picture has come)
  const ask = async <T>(code: string) => { try { return await Promise.race([c.mainFrame.executeJavaScript(code) as Promise<T>, wait(2000).then(() => null)]) } catch { return null } }
  try {
    tend(c, s, await inside(o.url, s))
    c.loadURL(o.url).catch((e: { code?: string }) => { if (e.code !== 'ERR_ABORTED') wrong = unopened(e.code ?? '') })
    for (; !w.isDestroyed(); await wait(60)) {
      if (wrong) throw new Error(wrong)
      const seen = await ask<Seen>(look(o.marks)), now = Date.now()
      empty = seen?.at === 'none' ? empty || now : 0
      if (empty && now - empty < SURE) continue
      if (seen?.html !== undefined) { if (shown) near.back(); return seen }
      if (seen?.at === 'no' && !refused) { refused = now; void ask(`document.querySelector(${JSON.stringify(o.marks.no)}).click()`) }
      // one that comes back after a no is for the user, too
      if (!shown && (seen?.at === 'asks' || (refused && now - refused > 5000 && seen?.at === 'no'))) {
        if (!o.person || !near.open()) return { asks: true }
        shown = true
        until = now + ANSWER
        show(near.away)
      }
      if (seen?.at || w.isDestroyed() || c.isLoading()) rests = now
      if (now > until || (!shown && now - rests > AT_REST)) return shown ? { asks: true } : {}
    }
    near.back()
    return { asks: true }
  } finally {
    // (a page in a window does not go with it)
    if (!c.isDestroyed()) c.close()
    if (!w.isDestroyed()) w.destroy()
  }
}

/** Links of the services' own sites, which lead on to what was found. */
const LEADS = /^https:\/\/(www\.google\.com\/goto|search\.brave\.com\/go)\b/

/**
 * Where a link among the results leads. Over the service's own site it goes on only for the one who found it: so it is
 * followed here, up to the door of the other site, when the user wants to go there. If that fails, the link itself has to do.
 */
export async function leads(url: string): Promise<string> {
  if (!LEADS.test(url)) return url
  const s = visitor(url), w = new BrowserWindow({ show: false, webPreferences: { ...SAFE, session: s } }), c = w.webContents, own = new URL(url).host
  try {
    tend(c, s, await inside(url, s))
    return await new Promise(go => {
      const on = (e: { preventDefault(): void; url: string; isMainFrame: boolean }) => { if (e.isMainFrame && /^https?:/i.test(e.url) && new URL(e.url).host !== own) { e.preventDefault(); go(e.url) } }
      c.on('will-redirect', on)
      c.on('will-navigate', on)
      c.loadURL(url).catch(() => {})
      setTimeout(go, 5000, url)
    })
  } finally { w.destroy() }
}
