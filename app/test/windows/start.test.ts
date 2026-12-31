import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:http'
import type { AddressInfo } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { DatabaseSync } from 'node:sqlite'
import { test } from 'node:test'
import { Driven } from '../drive'
import { Crowler, press, until, wait } from './kit'

const files = { 'crane plan.md': 'The crane stands on the west pier.\n' }
const shown = (c: Crowler) => c.noted.filter(n => n[0] === 'show').map(n => n[1])
const kept = <T>(c: Crowler, file: string) => JSON.parse(readFileSync(join(c.at, 'data', file), 'utf8')) as T

test('the first steps go on where they were, and later a start opens the search', async () => {
  const env = { CROWLER_QUIET: '' }, c = await Crowler.start({ files, env })
  try {
    let p = await c.page('settings.html')
    await p.until('document.querySelector(".welcome .hello")')
    await press(p, 'Go on')
    await p.until('/What should Crowler search/.test(document.body.innerText)')
    // some permissions only count for a program that is started again
    await c.again({ env })
    p = await c.page('settings.html')
    await p.until('/What should Crowler search/.test(document.body.innerText)')
    await until('the window', async () => shown(c).length)
    assert.deepEqual(shown(c), ['settings.html#welcome/1'])
    await press(p, 'Go on')
    await press(p, 'Start searching').catch(e => assert.match(String(e), /window is gone/))
    await until('the search', async () => shown(c).includes('index.html'))
    await until('it to be remembered', async () => kept<{ welcomed?: boolean }>(c, 'window.json').welcomed)

    await c.again({ env })
    await until('the search again', async () => shown(c).length)
    assert.deepEqual(shown(c), ['index.html'])
    // with the settings open, they come back, once
    await c.settings('apps')
    await c.again({ env })
    await until('the settings', async () => shown(c).length)
    assert.deepEqual(shown(c), ['settings.html#apps'])
    // after a login it only waits to be called
    await c.again({ env, args: ['--quiet'] })
    await until('the file', async () => (await c.find('crane')).length === 1)
    await wait(1000)
    assert.deepEqual(shown(c), [])
  } finally { await c.end() }
})

test('on a Mac the app before has the keys again when the last window is gone', { skip: process.platform !== 'darwin' }, async () => {
  const c = await Crowler.start({ files })
  try {
    // the window may be gone before it has answered
    const close = async () => { const p = await c.page('settings.html'); await p.run('setTimeout(() => window.close())').catch(() => {}) }
    const front = () => c.noted.filter(n => ['show', 'gone', 'back'].includes(n[0]!)).map(n => n.join(' '))
    await c.settings('apps')
    await until('the settings', async () => front().length)
    await close()
    await until('Crowler to go', async () => front().length === 2)
    // called again it is there again, and Settings closed for the search leave the keys to that
    await c.settings('files')
    await until('the settings again', async () => front().length === 4)
    await c.search.run('window.crowler.ask("search")')
    await until('the search', async () => front().length === 5)
    await wait(300)
    await c.search.run('window.crowler.ask("hide")')
    await until('Crowler to go again', async () => front().length === 6)
    assert.deepEqual(front(), ['show settings.html#apps', 'gone', 'back', 'show settings.html#files', 'show index.html', 'gone'])
  } finally { await c.end() }
})

test('an engine that falls is started again, and the search goes on', async () => {
  const c = await Crowler.start({ files })
  try {
    await until('the file', async () => (await c.find('crane')).length === 1)
    const pid = () => kept<{ pid: number }>(c, 'engine.json').pid, before = pid()
    process.kill(before, 'SIGKILL')
    const t = Date.now()
    // typed at that very moment: the marks show that it is an answer to these words
    await c.type('west pier', '[...document.querySelectorAll(".left .row .l2 mark")].map(m => m.innerText).join(" ") === "west pier"')
    assert.notEqual(pid(), before)
    assert.ok(Date.now() - t < 8000, `it took ${Date.now() - t} ms`)
    assert.equal(await c.search.run('document.querySelector(".foot .bad")?.innerText ?? ""'), '')
    // search by meaning is switched off here: nothing is said to be left to learn
    await c.type('')
    await c.search.until('document.querySelector(".foot span")?.innerText === "1 item"')
  } finally { await c.end() }
})

test('what is due when it starts waits until the sign-ins are there', async () => {
  const asked: string[] = []
  const s = createServer((q, r) => {
    asked.push(`${q.url} ${q.headers['user-agent']}`)
    if (q.url !== '/') { r.writeHead(404).end(); return }
    r.setHeader('content-type', 'text/html')
    r.end('<title>The lamp</title><main><h1>The lamp</h1><p>Ada Wren kept the lamp for thirty years, and wrote down every ship that passed in the fog. Her books are in the harbour office.</p></main>')
  })
  await new Promise<void>(go => s.listen(0, '127.0.0.1', go))
  const start = [`http://127.0.0.1:${(s.address() as AddressInfo).port}/`]
  const c = await Crowler.start({ settings: { sites: [{ id: 'lamp', name: 'Lamp', start, signed_in: 'site:lamp' }], accounts: [{ id: 'one', service: 'nothing', name: 'One' }] } })
  try {
    await until('the page', async () => (await c.find('ada wren')).length === 1)
    // a site ends a sign-in that comes back from another browser, and shows a stranger something else
    assert.deepEqual(asked.filter(a => !a.includes(' Mozilla/5.0 ') || /crowler/i.test(a)), [])
    const error = await until('the account', async () => (await c.api<{ id: string; error: string }[]>('/v1/sources')).find(x => x.id === 'nothing:one')?.error)
    assert.equal(error, 'This version of Crowler does not read “nothing”.')
  } finally { await c.end(); s.close(); s.closeAllConnections() }
})

test('a window shows what it got, and asks again for what it did not get', async () => {
  const c = await Crowler.start({ files })
  try {
    const p = await c.settings('files')
    await p.send('Page.enable')
    // at first nothing comes, then only the settings
    await p.send('Page.addScriptToEvaluateOnNewDocument', { source: `{
      const real = window.fetch, left = window.left = { '/v1/settings': 1, '/v1/status': 3 }
      window.fetch = (at, o) => (left[at]-- > 0 ? Promise.reject(new TypeError('Failed to fetch')) : real(at, o))
    }` })
    await p.run('location.reload()')
    await p.until('window.left && /One moment/.test(document.body.innerText)')
    await p.until('document.querySelector(".in.files > *")')
    assert.ok(await p.run<number>('window.left["/v1/status"]') > 0)
    await p.until('window.left["/v1/status"] < 0')
    await press(p, 'Index and privacy', 'nav')
    await p.until('/Room on the disk/.test(document.body.innerText)')
  } finally { await c.end() }
})

/** The programs a program has started, and theirs. */
function under(pid: number): { pid: number; what: string }[] {
  const all = execFileSync('ps', ['-axo', 'pid=,ppid=,command='], { encoding: 'utf8', maxBuffer: 1 << 26 }).split('\n').map(l => /^\s*(\d+)\s+(\d+)\s+(.*)$/.exec(l)).filter(m => m !== null).map(m => ({ pid: Number(m[1]), of: Number(m[2]), what: m[3]! }))
  const out = all.filter(p => p.of === pid)
  for (let i = 0; i < out.length; i++) out.push(...all.filter(p => p.of === out[i]!.pid))
  return out
}
const pages = (c: Crowler) => under(c.pid).filter(p => p.what.includes('--type=renderer'))

test('a page that falls is opened again', { skip: process.platform === 'win32' }, async () => {
  const c = await Crowler.start({ files })
  try {
    await until('the file', async () => (await c.find('crane')).length === 1)
    for (const p of pages(c)) process.kill(p.pid, 'SIGKILL')
    await assert.rejects(c.search.run('1'))
    c.search = await c.page('index.html')
    await c.search.until('document.querySelector(".q input")')
    await c.type('west pier', 'document.querySelector(".left .row b")?.textContent === "crane plan.md"')
  } finally { await c.end() }
})

test('it ends even when its pages and its engine are ended with it, as at a logout', { skip: process.platform === 'win32' }, async () => {
  const c = await Crowler.start({ files })
  try {
    await c.settings('look')
    const all = under(c.pid)
    assert.ok(all.length >= 4, JSON.stringify(all))
    for (const p of [...all.reverse(), c]) process.kill(p.pid, 'SIGTERM')
    assert.ok(await c.gone(), 'it still runs')
  } finally { await c.end() }
})

test('settings that cannot be read are said in a box, and when they are mended it starts', async () => {
  const at = mkdtempSync(join(tmpdir(), 'crowler-test-')), file = join(at, 'settings.json')
  const good = JSON.stringify({ files: { folders: [at], apps: false }, meaning: { with: 'off' }, look: { shortcut: '', wall_shortcut: '' } })
  writeFileSync(file, good.replace(',', ''))
  let c = new Driven(at, { CROWLER_SAYS: 'Show its folder' })
  const boxes = () => c.noted.filter(n => n[0] === 'box')
  try {
    await until('the box', async () => boxes().length)
    assert.equal(boxes()[0]![1], 'Crowler could not start')
    assert.match(boxes()[0]![2]!, /settings\.json is not valid: .* at line 1 column \d+$/)
    // it goes on trying, and does not say the same thing twice
    await wait(3000)
    assert.deepEqual(c.noted.map(n => n[0]), ['box', 'open'])
    writeFileSync(file, good)
    await (await c.page('index.html')).until('document.querySelector(".q input")')
    await c.end()

    writeFileSync(file, '{')
    c = new Driven(at, { CROWLER_SAYS: 'Try again,Quit' })
    assert.ok(await c.gone(20_000), 'it still runs')
    assert.equal(boxes().length, 2)
  } finally { await c.end(); rmSync(at, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }) }
})

test('a damaged index is made anew, and that is said', async () => {
  const c = await Crowler.start({ files, settings: { look: { close_on_blur: false, shortcut: 'Nope+Nope', wall_shortcut: '' } } })
  const told = () => c.search.run<string>('document.querySelector(".foot .bad")?.innerText ?? ""')
  /** Damages the part of the index that holds these words, or its beginning. */
  const spoil = (words: string) => () => {
    const file = join(c.at, 'data/index/crowler.db'), db = new DatabaseSync(file)
    db.exec('PRAGMA wal_checkpoint(TRUNCATE)')
    db.close()
    const b = readFileSync(file), at = words ? b.indexOf(words) : 0
    assert.ok(at >= 0)
    b.fill(0xa5, at - at % 8192, at - at % 8192 + 8192)
    writeFileSync(file, b)
  }
  try {
    await until('the file', async () => (await c.find('crane')).length === 1)
    // what is said before the window is there is not lost either
    assert.equal(await told(), 'Nope+Nope is not a name of keys. Choose other keys in Settings, under Look and keys.')
    await c.api('/v1/settings', 'PATCH', { look: { shortcut: '' } })
    // the first is noticed when it starts; the second when it is read, while the window is open
    for (const words of ['', 'west pier']) {
      await c.again({ between: spoil(words) })
      if (words) await c.search.run(`fetch('/v1/search', { method: 'POST', headers: { 'content-type': 'application/json' }, body: '{"text":"crane"}' }).then(r => r.text())`)
      await until('the word of it', async () => (await told()).startsWith('Crowler’s index was damaged and is being made anew.'))
      await until('the file again', async () => (await c.find('crane')).length === 1)
    }
  } finally { await c.end() }
})

test('after an update it says so once, and shows what changed', async () => {
  const c = await Crowler.start({ files })
  try {
    // while it is put away nothing on it changes
    const foot = async () => { await c.search.run('window.crowler.ask("search")'); await wait(300); return c.search.run<string>('document.querySelector(".foot").innerText') }, version = await c.search.run<string>('window.crowler.ask("about").then(a => a.version)')
    // the first Crowler on this computer is no news
    assert.equal(kept<{ version: string }>(c, 'window.json').version, version)
    assert.doesNotMatch(await foot(), /updated/)
    await c.again({ between: () => writeFileSync(join(c.at, 'data/window.json'), JSON.stringify({ welcomed: true, version: '0.0.1' })) })
    assert.ok((await foot()).includes(`Crowler was updated to ${version}. See what changed`))
    await press(c.search, 'Crowler was updated')
    const p = await c.page('settings.html')
    await p.until(`document.querySelector(".in.about")?.innerText.includes("What changed in ${version}") && document.querySelectorAll(".notes .point b").length > 0`)
    assert.ok(await p.run('[...document.querySelectorAll(".notes p")].every(l => l.scrollHeight <= l.clientHeight + 1 && l.scrollWidth <= l.clientWidth + 1)'), 'each line has the room it needs')
    await until('it to be remembered', async () => kept<{ news: boolean }>(c, 'window.json').news === false)
    await c.again()
    assert.doesNotMatch(await foot(), /updated/)
  } finally { await c.end() }
})

test('a newer version is told of, with what is new in it', async () => {
  let notes = '', asked = 0
  const s = createServer((q, r) => { asked++; if (!notes) { r.writeHead(404).end(); return } assert.equal(q.url, '/latest/download/crowler.json'); r.end(JSON.stringify({ version: '9.0.0', notes, files: [] })) })
  await new Promise<void>(go => s.listen(0, '127.0.0.1', go))
  const c = await Crowler.start({ files, env: { CROWLER_UPDATES: `http://127.0.0.1:${(s.address() as AddressInfo).port}` } })
  try {
    const p = await c.settings('about')
    await p.until('/has not looked yet/.test(document.querySelector(".in").innerText)')
    assert.equal(asked, 0)
    await press(p, 'Look now')
    // nothing that everyone may see, and no key
    await p.until('/Versions are not open to everyone yet/.test(document.querySelector(".in").innerText) && !!document.querySelector("input[type=password]")')
    notes = '- **Finds more.** Also [boats](https://x.example).\n\nFor those who fetch it by hand.'
    await press(p, 'Look now')
    // one that is being written cannot take in the published one
    await p.until('/Version 9.0.0 is out/.test(document.querySelector(".in").innerText)')
    const said = await p.run<string>('document.querySelector(".in").innerText')
    assert.match(said, /This copy of Crowler was not installed, so it cannot update itself/)
    assert.match(said, /Finds more\. Also boats\./)
    assert.doesNotMatch(said, /by hand/)
    await press(p, 'Open its page')
    await until('its page', async () => c.noted.some(n => n[0] === 'address' && n[1] === 'https://github.com/algoprog/crowler/releases/latest'))
    await press(p, 'Update by itself')
    await until('the setting', async () => kept<{ updates?: { automatic: boolean } }>(c, 'settings.json').updates?.automatic === false)
    await c.search.run('window.crowler.ask("search")')
    await c.search.until('/Version 9.0.0 is out/.test(document.querySelector(".foot").innerText)')
  } finally { await c.end(); s.close() }
})
