import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { Crowler, press, until, wait } from './kit'
import { type Others, others } from './others'

const SEA = 'https://www.sea.example/tides', HARBOUR = 'https://harbour.example/tables'
const pages = [
  { title: 'Why tides come', url: SEA, says: 'The moon pulls the sea.', day: 'Mar 3, 2026' },
  { title: 'Tide tables', url: HARBOUR, says: 'High water at nine.' },
]
let c: Crowler, web: Others
before(async () => {
  web = await others(q => (q.includes('nothing') ? [] : pages))
  c = await Crowler.start({ files: { 'tide table.txt': 'High water at the pier is at nine.' }, args: web.args, env: web.env, settings: { web: { on: true, with: 'google' }, assistants: { on: true, web: true } } })
})
after(async () => { await c?.end(); web?.end() })

const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
const says = (what: string, t: string) => c.search.until(`document.querySelector(${JSON.stringify(what)})?.innerText.replace(/\\s+/g, " ").includes(${JSON.stringify(t)})`)
const look = async (words: string) => { await c.type(words); await c.search.key('Enter', ['Alt']) }
const found = async () => { await c.search.until('document.querySelectorAll(".left .row").length === 2'); assert.deepEqual(await c.rows(), ['Why tides come', 'Tide tables']) }
/** The windows that were shown, one after the other: "index.html" is the search, "signin.html" the page of a service. */
const windows = () => c.noted.filter(n => n[0] === 'show').map(n => n[1])
const shown = () => windows().filter(w => w === 'signin.html').length
const noted = (what: string, to: string) => until(`${what} ${to}`, async () => c.noted.some(n => n[0] === what && n[1] === to))
const outside = (text: string) => c.api<{ pages: { title: string }[]; note: string }>('/v1/web', 'POST', { text })

test('what stands on a page of Google, Brave or DuckDuckGo is shown, and leads to where it is', async () => {
  const s = c.search
  await look('tides')
  await found()
  await says('.tabs', 'found with Google')
  await says('.foot', '2 pages from google.com')
  await says('.prev', 'Why tides come The moon pulls the sea. Where sea.example › tides Published')
  // its links lead over the service: that is done here, and the browser gets the page itself
  await s.key('c', [mod, 'Shift'])
  await noted('copy', SEA)
  await s.key('Enter')
  await noted('address', SEA)
  await look('nothing')
  await says('.blank', 'Nothing found on the web for “nothing”')

  await c.api('/v1/settings', 'PATCH', { web: { with: 'brave' } })
  await look('low tide')
  await found()
  await s.key('ArrowDown')
  await s.key('Enter')
  await noted('address', HARBOUR)
  await c.api('/v1/settings', 'PATCH', { web: { with: 'duckduckgo' } })
  await look('ebb')
  await found()
  await says('.prev', 'Where sea.example/tides')
  await look('nothing')
  await says('.blank', 'Nothing found on the web for “nothing”')
  assert.deepEqual([web.asked, shown()], [['google tides', 'google nothing', 'brave low tide', 'duckduckgo ebb', 'duckduckgo nothing'], 0])
})

test('Google is told no when it asks about cookies', async () => {
  // (it knows no visitor of before: this one starts anew)
  await c.again({ args: web.args, env: web.env, between: () => { web.cookies = true } })
  await c.api('/v1/settings', 'PATCH', { web: { with: 'google' } })
  await look('spring tide')
  await found()
  assert.deepEqual([web.said, shown()], [['true'], 0])
})

test('a question whether a person is asking is for the user, and nobody else is shown it', async () => {
  const s = c.search
  web.asks = true
  // an assistant or a program: nobody may be there
  const v = await outside('neap tide')
  assert.deepEqual([v.pages, shown()], [[], 0])
  assert.match(v.note, /^Google wants to know whether a person is asking\. Look for something on the web in Crowler’s own window/)

  // closed without an answer. The search makes room for it, and comes back after
  await s.run('window.crowler.ask("search")')
  await look('neap tide')
  let bar = await c.page('signin.html')
  await bar.until('/www\\.google\\.com\\s+Google has a question before it shows what it found\\. Answer it here/.test(document.body.innerText) && !document.querySelector("button")')
  await bar.run('window.close()').catch(() => {})
  await says('.blank', 'its page was closed before that was answered')
  await press(s, 'Open Google in your browser')
  await noted('address', 'https://www.google.com/search?q=neap+tide')

  // and answered: it goes on by itself, and the page closes
  await s.run('window.crowler.ask("search")')
  await press(s, 'Try again')
  bar = await c.page('signin.html')
  await bar.until('document.querySelector("header")')
  const page = await c.page('www.google.com/search')
  await page.run('document.querySelector("#captcha-form button").click()')
  await found()
  await assert.rejects(c.page('signin.html', 800))
  assert.deepEqual(windows(), ['index.html', 'signin.html', 'index.html', 'index.html', 'signin.html', 'index.html'])
  // who has answered is known there until Crowler ends, also when an assistant asks
  assert.equal((await outside('high tide')).pages.length, 2)

  // this one is asked without a window, until it has a question
  await c.api('/v1/settings', 'PATCH', { web: { with: 'duckduckgo' } })
  await look('full moon')
  await c.page('signin.html')
  await (await c.page('/html/?q=full')).run('document.querySelector("#challenge-form button").click()')
  await found()
  web.asks = false
})

test('who searches the web is chosen in the settings, and tried there', async () => {
  const p = await c.settings('web'), text = 'document.querySelector(".in").innerText.replace(/\\s+/g, " ")'
  await c.api('/v1/settings', 'PATCH', { web: { with: null } })
  await p.until('document.querySelector(".services [aria-checked=true] b")?.innerText === "Naget"')
  await press(p, 'Brave', '.services')
  await p.until(`/Read from the page Brave shows to a browser .+ may ask whether you are a person/.test(${text})`)
  await until('the choice', async () => (JSON.parse(readFileSync(join(c.at, 'data/settings.json'), 'utf8')) as { web: { with?: string } }).web.with === 'brave')
  await press(p, 'Try', '.ctl')
  await p.until(`/2 pages found after [\\d.]+ seconds, the first on sea\\.example/.test(${text})`)
  assert.match(await p.run(text), /What you look for goes to brave\.com when you ask for the web/)
  // Naget is there for the pages that are kept here, whoever else is asked
  assert.match(await p.run(text), /Web pages kept here .+ Naget A search engine for the web.+ Sign in/)
  await wait(100)
  assert.equal(web.asked.at(-1), 'brave why the sky is blue')
})
