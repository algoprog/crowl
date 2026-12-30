import assert from 'node:assert/strict'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:http'
import type { AddressInfo } from 'node:net'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { after, before, test } from 'node:test'
import type { Page } from '../drive'
import { Crowler, type Hit, fill, press, put, until, wait } from './kit'
import { model } from './model'
import { naget } from './naget'

const files = {
  'Harbour/crane plan.md': '# The new crane\n\nThe crane stands on the west pier. Its base needs forty bolts.\n',
  'Harbour/tide table.txt': 'High water at noon, low water at six. The west pier floods in spring.\n',
  'Harbour/pier.csv': 'pier,length\nwest pier,120\neast pier,90\n',
  // a name too long for any list
  'Harbour/A letter to everybody who lives on the other side of the river and crosses it each morning.md': 'The first boat leaves at six.\n',
  // not looked at before it is chosen
  '../more/tram lines.txt': 'The yellow tram climbs the hill every nine minutes.\n',
  '../more/WhatsApp Chat with Mia.txt': '14/03/2026, 21:05 - Mia: The lantern is in the shed\n14/03/2026, 21:06 - Robin: Thank you\n',
}
const MOD = process.platform === 'darwin' ? 'Meta' : 'Control'
let c: Crowler, p: Page, llm: Awaited<ReturnType<typeof model>>

before(async () => {
  llm = await model(last => (last.includes('clear sky') ? 'Blue' : JSON.stringify({ about: 'Something about the harbour.', keywords: last.includes('crane') ? ['lifting gear'] : ['shoreline'], topic: last.includes('crane') ? 'Work' : 'Travel' })))
  c = await Crowler.start({ files, picks: 'more', args: ['--host-resolver-rules=MAP inner.example 127.0.0.1'] })
  await until('the files', async () => (await c.find('west pier')).length === 3)
  p = await c.settings('sources')
})
after(async () => { await c?.end(); llm?.end() })

const kept = () => JSON.parse(readFileSync(join(c.at, 'data/settings.json'), 'utf8')) as Record<string, Record<string, unknown>>
const keeps = (what: string, f: (k: Record<string, Record<string, unknown>>) => unknown) => until(what, async () => f(kept()))
async function go(name: string): Promise<void> {
  await press(p, name, 'nav')
  await p.until(`document.querySelector('nav [aria-current=page]')?.innerText.trim() === ${JSON.stringify(name)} && document.querySelector('.in > *')`)
}
/** As on a busy computer: a change is long on its way to the engine, and a question is not. */
const slowly = (on: boolean) => p.run(on ? 'void (window.quick ??= window.fetch, window.fetch = (at, o) => (o?.method === "PATCH" ? new Promise(go => setTimeout(go, 700)) : Promise.resolve()).then(() => window.quick(at, o)))' : 'void (window.fetch = window.quick)')
const nothingWrong = async () => assert.equal(await p.run('document.querySelector(".trouble, .blank")?.innerText ?? ""'), '')

test('every part opens, and nothing in it goes wrong', async () => {
  const all = await p.run<string[]>('[...document.querySelectorAll("nav button")].map(b => b.innerText.trim())')
  assert.equal(all.length, 16)
  for (const name of all) {
    await go(name)
    await p.until('document.querySelector(".in").innerText.trim().length > 40')
    await nothingWrong()
    // nothing sticks out at the side, and the end of a long page can be reached
    assert.ok(await p.run('document.querySelector(".page").scrollWidth <= document.querySelector(".page").clientWidth'), name)
    assert.ok(await p.run('document.querySelector(".page").getBoundingClientRect().bottom <= innerHeight'), name)
  }
})

test('a long page follows the wheel', async () => {
  await go('Look and keys')
  await p.send('Input.dispatchMouseEvent', { type: 'mouseWheel', x: 600, y: 400, deltaX: 0, deltaY: 500 })
  await p.until('document.querySelector(".page").scrollTop > 200')
})

test('what is changed is kept at once, and only that', async () => {
  await go('Look and keys')
  await press(p, 'Light', '.themes')
  await press(p, 'Tight')
  await keeps('the look', k => k.look?.theme === 'light' && k.look.rows === 'tight')
  await c.search.until('document.documentElement.dataset.rows === "tight" && matchMedia("(prefers-color-scheme: light)").matches')
  await press(p, 'Like the system', '.themes')
  await press(p, 'Roomy')
  await keeps('the usual look to leave the file', k => !('theme' in (k.look ?? {})) && !('rows' in (k.look ?? {})))
  await nothingWrong()
})

test('a tab that is switched off is gone from the search window', async () => {
  await c.type('west', 'document.querySelectorAll(".tabs [role=tab]").length > 1')
  await press(p, 'Files', '.tabset')
  await c.search.until('![...document.querySelectorAll(".tabs [role=tab]")].some(t => t.innerText.startsWith("Files"))')
  await press(p, 'Files', '.tabset')
  await keeps('every tab, which needs no word in the file', k => !('tabs' in (k.look ?? {})))
})

test('other keys are heard, work, and are put back', async () => {
  const keyb = (name: string) => `[...document.querySelectorAll('.keyb')].find(b => b.getAttribute('aria-label').startsWith('${name}:'))`
  await p.run(`(() => { const b = ${keyb('Picture wall')}; b.focus(); b.click() })()`)
  await p.until(`${keyb('Picture wall')}.innerText === 'Press keys…'`)
  await p.key('j', [MOD])
  await keeps('the keys', k => (k.look?.keys as Record<string, string> | undefined)?.wall === 'Mod+J')
  await c.search.run('document.querySelector(".q input").focus()')
  await c.search.key('j', [MOD])
  await c.search.until('document.querySelector(".wall, .blank")')
  await c.search.key('Escape')
  // the same keys for two things are pointed out
  await p.run(`(() => { const b = ${keyb('Find similar')}; b.focus(); b.click() })()`)
  await p.key('j', [MOD])
  await p.until('/Also set for “Picture wall”/.test(document.querySelector(".in").innerText)')
  for (const name of ['Picture wall', 'Find similar']) await p.run(`${keyb(name)}.parentElement.querySelector('[aria-label="Put back"]').click()`)
  await keeps('the usual keys', k => !Object.keys((k.look?.keys as object | undefined) ?? {}).length)
})

test('a folder is found as soon as it is added, and gone when it is taken out', async () => {
  assert.equal((await c.find('tram')).length, 0)
  await go('Files')
  await press(p, 'Add a folder')
  await until('what is in it', async () => (await c.find('tram')).length === 1)
  await press(p, `Take out ${join(c.at, 'more')}`)
  await until('it to be forgotten', async () => !(await c.find('tram')).length)
  await nothingWrong()
})

test('a collection is made, filled, looked in alone, and removed', async () => {
  const its = '[...document.querySelectorAll(".left .row b")].map(b => b.textContent).sort().join()', text = '/%/.test(document.querySelector(".in").innerText)'
  const says = (words: string) => p.until(text.replace('%', words))
  assert.equal(await c.search.run('!!document.querySelector(".within")'), true, 'documents are a collection without anybody making it')
  await go('Collections')
  await says('Everything\\s+\\d+ items: all that Crowler keeps')
  await fill(p, 'Name of a new collection', 'Trams')
  await press(p, 'Make it')
  await says('Trams\\s+Nothing in it yet')
  await press(p, 'Add a folder')
  await until('what is in it', async () => (await c.find('tram')).length === 1 && (await c.find('lantern')).length === 1)
  await says('Trams\\s+2 items from more')
  const kept1 = () => (kept().collections as unknown as { id: string; folders: string[]; only?: string[]; apart?: boolean; settings?: object }[] | undefined)?.[0]
  assert.deepEqual([kept1()?.id, kept1()?.folders], ['trams', [join(c.at, 'more')]])

  // in the search window: chosen with a click, or with keys
  await c.type('e', 'document.querySelector(".within")')
  await press(c.search, 'Everything', '.within')
  await c.search.until('/Trams\\s*2/.test(document.querySelector(".within .over")?.innerText)')
  await press(c.search, 'Trams', '.within .over')
  await c.type('', `${its} === 'WhatsApp Chat with Mia.txt,tram lines.txt'`)
  assert.match(await c.search.run('document.querySelector(".prev .meta").innerText'), /In\s+Trams/)
  await c.search.key('p', [MOD])
  await c.search.until('/Trams/.test(document.querySelector(".q .chip")?.innerText)')
  await c.search.key('Escape')
  await c.search.key('e', [MOD])
  await c.type('west pier', 'document.querySelectorAll(".left .row").length === 3')
  await c.search.key('e', [MOD])
  await c.search.until('/Nothing found/.test(document.body.innerText)')
  await press(c.search, 'Look everywhere')
  await c.search.until('document.querySelectorAll(".left .row").length === 3')

  // only some of its files, and only when it is asked for
  await fill(p, 'Only these files', 'tram*')
  await until('the chat to go', async () => !(await c.find('lantern')).length)
  await click('Found only when you look in it')
  await until('it to be kept apart', async () => !(await c.find('tram')).length && (await c.find('tram', { filter: { collections: ['trams'] } })).length === 1)
  await says('Trams\\s+1 item from more. Kept apart')
  // what is as for all again leaves no word behind
  await p.run('document.querySelector("details.fold").open = true')
  await press(p, 'Left out', '[aria-label="Hidden files"]')
  await keeps('its own setting', () => JSON.stringify(kept1()?.settings) === '{"files":{"hidden":false}}')
  await press(p, 'As for all', '[aria-label="Hidden files"]')
  await keeps('the usual one', () => JSON.stringify(kept1()?.settings) === '{}')
  await press(p, 'Remove the collection')
  await press(p, 'Remove “Trams”?')
  await until('it to be gone', async () => !kept().collections && !(await c.find('tram', { filter: {} })).length)
  await c.search.until('/Everything/.test(document.querySelector(".within button").innerText)')
  await nothingWrong()
})

test('collections are parts of each other, and each folder can be looked in like one', async () => {
  // a made-up project with folders in it
  for (const [name, text] of [['boats/ferry/plan.txt', 'The keel is of oak.'], ['boats/ferry/old/plan.txt', 'The keel was of elm.'], ['boats/canoe.txt', 'No keel at all.'], ['sails/jib.txt', 'It has no keel.']] as const) { const p = join(c.at, 'files', name); mkdirSync(dirname(p), { recursive: true }); writeFileSync(p, text) }
  await until('the plans', async () => (await c.find('keel')).length === 4)
  const text = '/%/.test(document.querySelector(".in").innerText)', says = (words: string) => p.until(text.replace('%', words))
  const list = '[...document.querySelectorAll(".within .over button:not(.twist)")].map(b => `${b.innerText.replace(/\\s+/g, " ")}@${parseInt(b.style.paddingLeft || b.parentElement.style.paddingLeft) || 0}`).join("|")'
  await go('Collections')
  for (const name of ['Harbour', 'Harbour/Boats', 'Sails']) { await fill(p, 'Name of a new collection', name); await press(p, 'Make it'); await says(`${name.split('/').at(-1)!}\\s+Nothing in it yet`) }
  assert.deepEqual((kept().collections as unknown as { id: string; part_of: string }[]).map(x => [x.id, x.part_of]), [['harbour', ''], ['boats', 'harbour'], ['sails', '']])
  for (const [id, folder] of [['boats', 'boats/ferry'], ['sails', 'sails']] as const) await c.api(`/v1/collections/${id}`, 'PATCH', { folders: [join(c.at, 'files', folder)] })
  // (a folder in a folder is a thing in it, too)
  await says('Harbour\\s+3 items')
  // (each one opened as it was made: the last one is Sails)
  await put(p, 'A part of', 'harbour')
  await says('Harbour\\s+4 items')
  assert.equal(await p.run('[...document.querySelectorAll(".part")].map(x => parseInt(x.style.paddingLeft)).join()'), '0,24,24')

  // folders are offered by how much is in them, and one is unfolded where there is more
  await fill(p, 'Folders are offered from so many things on', '2')
  await keeps('from how many', k => (k.look as { folders_from?: number } | undefined)?.folders_from === 2)
  await c.type('keel', 'document.querySelectorAll(".left .row").length === 4 && document.querySelector(".within")')
  await press(c.search, 'Everything', '.within')
  await c.search.until(`/Folders/.test(document.querySelector('.within .over')?.innerText) && /Harbour 4@9.Boats 3@25.Sails 1@25.*Documents \\d+@0.*boats \\d+@0/.test(${list})`)
  await press(c.search, 'What is in boats')
  await c.search.until(`/boats \\d+@0.ferry \\d+@16/.test(${list})`)
  await press(c.search, 'ferry', '.within .over')
  await c.search.until('document.querySelectorAll(".left .row").length === 2 && /ferry/.test(document.querySelector(".within button").innerText)')
  await press(c.search, 'ferry', '.within')
  await c.search.until(`/Harbour 4@/.test(${list})`)
  await press(c.search, 'Harbour', '.within .over')
  await c.search.until('document.querySelectorAll(".left .row").length === 3')
  assert.match(await c.search.run('document.querySelector(".prev .meta").innerText'), /In\s+Harbour › (Boats|Sails)/)
  // with the keys: from one to its parts, and into the folder of what was found
  await c.search.key('e', [MOD])
  await c.search.until('document.querySelectorAll(".left .row").length === 2 && /Boats/.test(document.querySelector(".within button").innerText)')
  await c.type('elm', 'document.querySelectorAll(".left .row").length === 1')
  await c.search.key('e', [MOD, 'Shift'])
  await c.type('keel', 'document.querySelectorAll(".left .row").length === 1 && /old/.test(document.querySelector(".within button").innerText)')
  await c.search.key('e', [MOD])
  await c.search.until('document.querySelectorAll(".left .row").length === 4 && /Everything/.test(document.querySelector(".within button").innerText)')

  await press(p, 'Remove the collection', '.part:last-child')
  await press(p, 'Remove “Sails”?')
  await c.api('/v1/collections/harbour', 'DELETE')
  await says('Boats\\s+3 items')
  assert.deepEqual((kept().collections as unknown as { id: string; part_of: string }[]).map(x => [x.id, x.part_of]), [['boats', '']], 'the parts of one that is gone stay')
  await c.api('/v1/collections/boats', 'DELETE')
  await c.api('/v1/settings', 'PATCH', { look: { folders_from: null } })
  for (const folder of ['boats', 'sails']) rmSync(join(c.at, 'files', folder), { recursive: true })
  await until('the plans to be gone', async () => !(await c.find('keel')).length)
  await c.type('')
  await nothingWrong()
})

test('the whole home folder is one click', async () => {
  // a made-up one: never that of the person who runs this
  const home = mkdtempSync(join(tmpdir(), 'crowler-home-'))
  for (const [name, text] of [['Boats/oars.txt', 'They hang in the shed.'], ['Library/oars of a program.txt', 'Nothing to see.'], ['code/pyvenv.cfg', ''], ['code/oars.py', 'oars = 2']] as const) { mkdirSync(join(home, dirname(name)), { recursive: true }); writeFileSync(join(home, name), text) }
  const c = await Crowler.start({ files, env: { HOME: home, USERPROFILE: home } })
  try {
    const p = await c.settings('files')
    await press(p, 'My whole home folder')
    // (before it is read the word may be taken for one in the name of the test's own folder)
    await until('what is in it', async () => (await c.find('oars')).some(h => h.item.title === 'oars.txt'))
    await p.until('/My home folder/.test(document.querySelector(".in").innerText) && ![...document.querySelectorAll("button")].some(b => b.innerText.trim() === "My whole home folder")')
    assert.deepEqual((await c.find('oars')).map(h => h.item.title), ['oars.txt'])
    await press(p, 'Take out ~')
    await until('it to be forgotten', async () => !(await c.find('oars')).length && (await c.find('west pier')).length === 3)
  } finally { await c.end(); rmSync(home, { recursive: true, force: true }) }
})

test('an assistant is connected with a click, and is given what is open to it', async () => {
  const its = join(c.at, 'home/.claude.json'), tools = () => (JSON.parse(readFileSync(its, 'utf8')) as { theme: string; mcpServers?: { crowler?: { command: string; args: string[] } } })
  writeFileSync(its, '{\n  "theme": "dark"\n}\n')
  const ask = (tool: string, w: object) => c.api<{ content: { text: string }[]; isError: boolean }>('/v1/assistants/ask', 'POST', { who: 'claude-code', tool, with: w })
  assert.match((await ask('search', { query: 'west pier' })).content[0]!.text, /has not let AI assistants into Crowler/)
  await go('AI assistants')
  await press(p, 'Connect Claude Code')
  await p.until('/Connected. Start it anew/.test(document.querySelector(".in").innerText)')
  assert.deepEqual([tools().theme, tools().mcpServers?.crowler?.args.slice(0, 1)], ['dark', ['mcp']])
  assert.ok(existsSync(tools().mcpServers!.crowler!.command))
  await keeps('that they were let in', k => k.assistants?.on === true)
  // what it asks for is seen here
  assert.match((await ask('search', { query: 'west pier', limit: 2 })).content[0]!.text, /> crane plan\.md|> tide table\.txt/)
  await p.until('/Claude Code searched for “west pier”: 2 given/.test(document.querySelector(".asked").innerText)')
  await press(p, 'Files', '.some')
  await keeps('that files are closed to them', k => (k.assistants?.find as Record<string, boolean> | undefined)?.files === false)
  assert.match((await ask('search', { query: 'west pier' })).content[0]!.text, /Nothing found/)
  await press(p, 'Files', '.some')
  // they set up collections once they may
  const set = () => ask('set_collection', { name: 'Boats', folders: [join(c.at, 'more')] })
  assert.match((await set()).content[0]!.text, /AI assistants/)
  await press(p, 'Let them set up collections')
  await keeps('that they may', k => k.assistants?.collections === true)
  await press(p, 'Copy the command')
  await until('the command to be copied', async () => c.noted.some(n => n[0] === 'copy' && /crowler(\.exe)?"? mcp/.test(n[1]!)))
  await press(p, 'Disconnect Claude Code')
  await p.until('[...document.querySelectorAll("button")].some(b => b.getAttribute("aria-label") === "Connect Claude Code")')
  assert.deepEqual(tools(), { theme: 'dark', mcpServers: {} })
  await press(p, 'Let AI assistants search with Crowler')
  await until('it to be closed again', async () => (await ask('sources', {})).isError)
  await nothingWrong()
})

test('a downloaded chat is found as a chat, until its folder is taken out', async () => {
  await go('Apps')
  await press(p, 'Add a folder')
  await until('the chat', async () => (await c.find('lantern'))[0]?.item.source === 'downloads')
  const its = () => kept().apps?.downloads as { on?: boolean; with: { folder: string[] } }
  assert.deepEqual([its().on, its().with.folder], [true, [join(c.at, 'more')]])
  await press(p, `Take out ${join(c.at, 'more')}`)
  await until('it to be out of the search', async () => !(await c.find('lantern')).length)
  await p.until('/1 item kept, but not searched/.test(document.querySelector(".in").innerText)')
  await press(p, 'More about Downloaded data')
  await press(p, 'Take out of Crowler')
  await press(p, 'Take out 1 item?')
  await p.until('![...document.querySelectorAll("button")].some(b => b.getAttribute("aria-label") === "More about Downloaded data")')
  await nothingWrong()
})

test('what another program hands in is seen, and can be taken out', async () => {
  await c.api('/v1/ingest/plants', 'POST', { items: [{ id: '7', kind: 'note', title: 'Fern', text: 'Water it twice a week.' }], done: 'whole' })
  const fern = async () => (await c.find('fern')).map(h => [h.item.title, h.item.open])
  await until('the fern', async () => (await fern()).length === 1)
  assert.deepEqual(await fern(), [['Fern', '']])
  await go('What is searched')
  await p.until('/Plants\\s+1 item, handed in by another program/.test(document.body.innerText)')
  assert.equal(await p.run('document.querySelectorAll("[aria-label=\\"Search Plants\\"]").length'), 0)
  await press(p, 'More about Plants')
  await press(p, 'Take out of Crowler')
  await press(p, 'Take out 1 item')
  await p.until('!document.body.innerText.includes("Plants")')
  await until('the fern to go', async () => (await fern()).length === 0)
})

test('an app that searches with Crowler is seen, and can be shut out and let in again', async () => {
  const at = JSON.parse(readFileSync(join(c.at, 'data/connect.json'), 'utf8')) as { port: number; word: string }
  const ask = async (key: string, method: string, path: string, body?: object) => {
    const r = await fetch(`http://127.0.0.1:${at.port}${path}`, { method, headers: { authorization: `Bearer ${key}`, 'content-type': 'application/json' }, ...(body && { body: JSON.stringify(body) }) })
    return [r.status, await r.json()] as [number, { key: string; results: Hit[] }]
  }
  const connect = () => ask(at.word, 'POST', '/v1/apps/connect', { id: 'garden', name: 'Garden diary' })
  await go('What is searched')
  assert.equal(await p.run('document.body.innerText.includes("Apps that search with Crowler")'), false)
  const [, { key }] = await connect()
  await p.until('/Garden diary\\s+0 items, used just now/.test(document.body.innerText)')
  await ask(key, 'POST', '/v1/ingest/entries', { items: [{ id: '1', title: 'Quince', text: 'Pruned in March.' }, { id: '2', title: 'Medlar', text: 'Planted by the wall.' }], done: 'whole' })
  assert.deepEqual((await ask(key, 'POST', '/v1/search', { text: 'quince' }))[1].results.map(h => h.item.title), ['Quince'])
  assert.deepEqual(await c.find('quince'), [])
  await p.until('/Garden diary\\s+2 items, [\\d.]+ .B, used just now/.test(document.body.innerText)')
  await press(p, 'Let Garden diary search with Crowler')
  await p.until('/Garden diary\\s+Not let in/.test(document.body.innerText)')
  assert.equal((await ask(key, 'POST', '/v1/search', { text: 'quince' }))[0], 401)
  assert.equal((await connect())[0], 403)
  await press(p, 'Let Garden diary search with Crowler')
  await p.until('/Garden diary\\s+0 items/.test(document.body.innerText)')
  assert.equal((await connect())[0], 200)
  await nothingWrong()
})

test('while it is paused nothing new comes in, and all of it when it goes on', async () => {
  await go('What is searched')
  await press(p, 'Pause for an hour')
  await p.until('/Paused\\. What is there can be searched/.test(document.querySelector(".in").innerText)')
  const rope = join(c.at, 'files/Harbour/rope.txt')
  writeFileSync(rope, 'A new rope for the pilot boat.\n')
  await wait(2500)
  assert.deepEqual([(await c.find('rope')).length, (await c.find('crane')).length > 0], [0, true])
  await press(p, 'Go on')
  await until('the new file', async () => (await c.find('rope')).length === 1)
  await p.until('/All up to date/.test(document.querySelector(".in").innerText)')
  rmSync(rope)
  await until('it to be gone', async () => !(await c.find('rope')).length)
})

test('names that are left out are gone, and back when they are not', async () => {
  await go('Files')
  await fill(p, 'Files and folders left out', '*.csv')
  await until('the table to go', async () => (await c.find('west pier')).length === 2)
  await press(p, 'Take out *.csv')
  await until('the table to come back', async () => (await c.find('west pier')).length === 3)
})

/** A made-up website whose pages are empty until their own code has run. With `door`, only for who has signed in. */
async function website(words: Record<string, [string, string]>, door = false): Promise<{ at: string; end(): void }> {
  const s = createServer((q, r) => {
    const at = q.url ?? '/', of = words[at.replace(/^\/words/, '') || '/']
    const html = (body: string) => { r.setHeader('content-type', 'text/html'); r.end(`<!doctype html>${body}`) }
    if (at === '/login') {
      if (q.method === 'POST') { r.writeHead(303, { location: '/', 'set-cookie': 'member=yes; HttpOnly; Path=/' }).end(); return }
      html('<title>Sign in</title><form method="post"><input name="word" type="password"><button>Sign in</button></form>')
      return
    }
    if (!of) { r.writeHead(404).end(); return }
    if (door && !/member=yes/.test(q.headers.cookie ?? '')) { r.writeHead(302, { location: '/login' }).end(); return }
    if (at.startsWith('/words')) { r.setHeader('content-type', 'application/json'); r.end(JSON.stringify(of)); return }
    html(`<title>Loading</title><div id="app"></div><script>fetch('/words' + location.pathname).then(r => r.json()).then(([title, text]) => setTimeout(() => { document.title = title; document.querySelector('#app').innerHTML = '<main style="background:#204060;color:white;padding:200px"><h1>' + title + '</h1><p>' + text + '</p></main>' }, 50))</script>`)
  })
  await new Promise<void>(go => s.listen(0, '127.0.0.1', go))
  return { at: `http://127.0.0.1:${(s.address() as AddressInfo).port}/`, end: () => { s.close(); s.closeAllConnections() } }
}
const named = (label: string) => `document.querySelector('[aria-label="${label}"]')`
async function click(label: string): Promise<void> { await p.until(named(label)); await p.run(`${named(label)}.click()`) }
async function addSite(at: string): Promise<void> { await go('Websites'); await fill(p, 'Address of a website', at); await press(p, 'Add', '.add') }
async function outWithSite(name = '127.0.0.1', word = 'lamp'): Promise<void> {
  await press(p, 'Take out of Crowler')
  // the list hears of the pages a moment after the engine has them
  await p.until('[...document.querySelectorAll("button")].some(b => b.innerText.startsWith("Take out it and"))')
  await press(p, 'Take out it and')
  await p.until(`!${named(`More about ${name}`)}`)
  await until('its pages to go', async () => !(await c.find(word)).length)
}

test('a website whose pages are empty without their own code is read in a hidden window', async () => {
  const s = await website({
    '/': ['Friends of the lighthouse', 'We paint the lighthouse each summer. <a href="/keepers">Who kept the lamp</a>'],
    '/keepers': ['Who kept the lamp', 'Ada Wren kept the lamp for thirty years, and wrote down every ship that passed in the fog.'],
  })
  try {
    await addSite(s.at)
    await until('both pages', async () => (await c.find('lamp')).length === 2 && (await c.find('fog'))[0]?.item.title === 'Who kept the lamp')
    // and as they look
    await click('More about 127.0.0.1')
    await click('A picture of each page')
    const look = async () => { const [h] = await c.find('fog'); return c.search.run<string>(`fetch('/v1/item/${h?.item.id}/picture').then(r => r.status + ' ' + r.headers.get('content-type'))`) }
    await until('its picture', async () => /^200 image/.test(await look()))
    await outWithSite()
    await nothingWrong()
  } finally { s.end() }
})

test('a page that shows some of its text at once is read with all of it', async () => {
  const some = 'This website keeps a small note on your computer so that it knows you when you come back, and it tells nobody else about that. '.repeat(3)
  const s = createServer((q, r) => {
    if (q.url === '/rest') { setTimeout(() => r.end('The harbour master feeds two herons every morning.'), 300); return }
    if (q.url !== '/') { r.writeHead(404).end(); return }
    r.setHeader('content-type', 'text/html')
    r.end(`<!doctype html><title>Loading</title><div id="app"></div><script>
      const app = document.querySelector('#app'), busy = Date.now() + 700
      setTimeout(() => {
        app.innerHTML = '<div>${some}</div>'
        setTimeout(async () => {
          while (Date.now() < busy) { /* a computer that takes its time */ }
          const rest = await (await fetch('/rest')).text()
          document.title = 'Herons'
          app.innerHTML = '<main><h1>Herons</h1><p>' + rest + '</p></main>'
        }, 50)
      }, 50)</script>`)
  })
  await new Promise<void>(go => s.listen(0, '127.0.0.1', go))
  try {
    await addSite(`http://127.0.0.1:${(s.address() as AddressInfo).port}/`)
    await until('all of it', async () => (await c.find('herons'))[0]?.item.title === 'Herons')
    await click('More about 127.0.0.1')
    await outWithSite('127.0.0.1', 'herons')
    await nothingWrong()
  } finally { s.close(); s.closeAllConnections() }
})

test('a public website gets at nothing in this computer or its network', async () => {
  const asked: string[] = []
  const inner = createServer((q, r) => { asked.push(q.url ?? ''); r.setHeader('access-control-allow-origin', '*'); r.end('within') })
  await new Promise<void>(go => inner.listen(0, '127.0.0.1', go))
  const at = (host: string, path: string) => `http://${host}:${(inner.address() as AddressInfo).port}/${path}`
  // by its number, by a name that only leads there, by being sent on, and by helpers that belong to no window
  const page = `<title>Loading</title><div id="app"></div><script>
    try { new SharedWorker('/shared.js') } catch {}
    navigator.serviceWorker?.register('/service.js').catch(() => {})
    new Image().src = '${at('inner.example', 'picture')}'
    Promise.allSettled(['${at('127.0.0.1', 'number')}', '${at('inner.example', 'name')}', '/on'].map(a => fetch(a, { mode: 'no-cors' }))).then(all => setTimeout(() => {
      document.title = 'Harmless'
      document.querySelector('#app').innerHTML = '<main><h1>Harmless</h1><p>This gentle page asked for ' + all.length + ' things and was given ' + all.filter(x => x.status === 'fulfilled').length + '.</p></main>'
    }, 500))</script>`
  const outer = createServer((q, r) => {
    if (q.url === '/on') { r.writeHead(302, { location: at('127.0.0.1', 'on') }).end(); return }
    const helper = /^\/(shared|service)\.js$/.exec(q.url ?? '')
    if (helper) { r.setHeader('content-type', 'text/javascript'); r.end(`fetch('${at('inner.example', helper[1]!)}', { mode: 'no-cors' }).catch(() => {})`); return }
    if (q.url !== '/') { r.writeHead(404).end(); return }
    r.setHeader('content-type', 'text/html')
    r.end(`<!doctype html>${page}`)
  })
  await new Promise<void>(go => outer.listen(0, '127.0.0.1', go))
  try {
    await addSite(`http://[::ffff:7f00:1]:${(outer.address() as AddressInfo).port}/`)
    const [hit] = await until('the page', async () => { const all = await c.find('gentle page'); return all.length && all })
    const { chunks } = await c.api<{ chunks: { text: string }[] }>(`/v1/item/${hit!.item.id}?most=9`)
    assert.match(chunks.map(x => x.text).join(' '), /asked for 3 things and was given 0\./)
    assert.deepEqual(asked, [])
    await click('More about [::ffff:7f00:1]')
    await outWithSite('[::ffff:7f00:1]', 'gentle')
    await nothingWrong()
  } finally { for (const s of [inner, outer]) { s.close(); s.closeAllConnections() } }
})

test('a website behind a sign-in is read once the user has signed in', async () => {
  const s = await website({ '/': ['Lamp keepers only', 'The spare lamp is behind the third stair. <a href="/rota">Rota</a>'], '/rota': ['Rota', 'Mia minds the lamp in March, Robin in April.'] }, true)
  try {
    await addSite(s.at)
    await p.until('/This site asks you to sign in/.test(document.querySelector(".in").innerText)')
    assert.equal((await c.find('lamp')).length, 0)
    await click('More about 127.0.0.1')
    await press(p, 'Sign in…')
    const bar = await c.page('signin.html'), view = await c.page('/login')
    // it says whose page this is, and the page itself reaches nothing of Crowler or of the computer
    await bar.until('/127\\.0\\.0\\.1/.test(document.querySelector("header")?.innerText)')
    assert.equal(await view.run('typeof process + typeof require + typeof window.crowler'), 'undefinedundefinedundefined')
    await view.run('document.querySelector("button").click()')
    await view.until('document.querySelector("main")')
    await bar.run('document.querySelector("header button").click()')
    await until('the pages behind the door', async () => (await c.find('lamp')).map(h => h.item.title).sort().join() === 'Lamp keepers only,Rota')
    await p.until('/Read as you see it when you are signed in/.test(document.querySelector(".in").innerText)')
    await outWithSite()
    await nothingWrong()
  } finally { s.end() }
})

test('the order page shows what its sliders do', async () => {
  await go('Order of results')
  await fill(p, 'Words to try', 'west pier')
  const first = () => p.run<string>('document.querySelector(".tryit li b")?.innerText ?? ""')
  await p.until('document.querySelectorAll(".tryit li").length === 3')
  await put(p, 'Spreadsheets', 0)
  await until('the table to be last', async () => (await p.run('[...document.querySelectorAll(".tryit li b")].at(-1).innerText')) === 'pier.csv')
  await put(p, 'Spreadsheets', 2)
  await until('the table to be first', async () => (await first()) === 'pier.csv')
  await put(p, 'Spreadsheets', 1)
  await keeps('the usual order', k => !Object.keys((k.ranking?.kinds as object | undefined) ?? {}).length)
  await nothingWrong()
})

test('a language model is found, tried with its key, and labels what is there', async () => {
  await go('Answers')
  await press(p, 'Answer questions')
  await p.until('document.querySelector(".services")')
  await press(p, 'Another', '.services')
  await slowly(true)
  await fill(p, 'Address', (llm.settings as { base_url: string }).base_url)
  await fill(p, 'Key', 'made-up-key')
  await press(p, 'Keep')
  await p.until('/In your keychain/.test(document.querySelector(".in").innerText)')
  // the server says which it has
  await p.until(`document.querySelector('select[aria-label="Model"] option[value="made-up"]')`)
  await put(p, 'Model', 'made-up')
  await slowly(false)
  await keeps('the model', k => k.llm?.model === 'made-up' && k.llm.key === 'llm')
  // the key itself is in no file
  assert.ok(!JSON.stringify(kept()).includes('made-up-key'))
  await press(p, 'Ask', '.ctl')
  await p.until('/It says “Blue”/.test(document.querySelector(".in").innerText)')
  await press(p, 'The language model')
  // asked for each file, once nobody searches for a moment
  await until('all to be labelled', async () => llm.asked.filter(m => JSON.stringify(m).includes('You label items')).length === 4, 60_000)
  // found by a keyword that stands in none of the files
  await until('the labels', async () => (await c.find('lifting gear'))[0]?.item.title === 'crane plan.md')
  await nothingWrong()
})

test('web search is switched on, tried with a key, and given to an assistant', async () => {
  const web = await naget(() => [{ title: 'Why the sky is blue', url: 'https://sky.example/', snippet: 'Light is scattered.' }])
  try {
    await c.api('/v1/settings', 'PATCH', { web: web.settings, assistants: { on: true } })
    await go('Web search')
    await press(p, 'Search the web')
    await press(p, 'Fast', '.pick')
    await press(p, 'Enter a key')
    await fill(p, 'Key for Naget', 'made-up-key')
    await press(p, 'Keep')
    await p.until('/Signed in with your key/.test(document.querySelector(".in").innerText)')
    await press(p, 'Try', '.ctl')
    await p.until('/1 page found after [\\d.]+ seconds, the first on sky\\.example/.test(document.querySelector(".in").innerText)')
    assert.deepEqual([web.asked[0]!.depth, web.asked[0]!.key], ['fast', 'Bearer made-up-key'])
    await press(p, 'Let AI assistants search the web')
    await keeps('all of it', k => k.web?.on === true && k.web.depth === 'fast' && k.web.key === 'naget' && k.assistants?.web === true)
    await go('AI assistants')
    assert.equal(await p.run('document.querySelector("[aria-label=\\"Let them search the web\\"]").ariaChecked'), 'true')
    await nothingWrong()
  } finally {
    await c.api('/v1/settings', 'PATCH', { web: null, assistants: null })
    web.end()
  }
})

test('a short word looks up the web, and an action of one’s own runs', async () => {
  await go('Web search')
  await press(p, 'Start with Wikipedia')
  await p.until('document.querySelectorAll(".cat").length === 5')
  await c.type('w low water', '/Search Wikipedia for “low water”/.test(document.querySelector(".left")?.innerText)')
  await c.search.key('Enter')
  await until('the address', async () => c.noted.some(n => n[0] === 'address' && n[1] === 'https://en.wikipedia.org/w/index.php?search=low%20water'))
  await go('Own actions')
  const out = join(c.at, 'copied')
  await p.run('[...document.querySelectorAll(".grp")].at(-1).querySelector("header button").click()')
  await p.until('document.querySelector(".act")')
  await fill(p, 'Name', 'Keep a copy')
  await fill(p, 'Runs', [process.execPath, '-e', 'require("fs").copyFileSync(process.argv[1], process.argv[2])', '{path}', out].join('\n'))
  await keeps('the action', k => (k.actions as unknown as { name: string; run: string[] }[])?.[0]?.run.length === 5)
  await c.type('crane', 'document.querySelector(".left .row b")?.innerText === "crane plan.md"')
  await c.search.key('k', [MOD])
  await c.search.until('document.querySelector(".acts-menu input")')
  await c.search.type('keep a')
  await c.search.key('Enter')
  await until('the copy', async () => existsSync(out) && readFileSync(out, 'utf8') === files['Harbour/crane plan.md'])
})

test('any setting can be found, changed and put back', async () => {
  await go('All settings')
  await fill(p, 'Find a setting', 'half life')
  await p.until('document.querySelectorAll(".in .set").length > 0 && document.querySelectorAll(".in .set").length < 8')
  await fill(p, 'Find a setting', 'remember seconds')
  await fill(p, 'look.remember_seconds', '45')
  await keeps('the number', k => k.look?.remember_seconds === 45)
  await press(p, 'Put the usual value back')
  await keeps('the usual one', k => !('remember_seconds' in (k.look ?? {})))
  await fill(p, 'Find a setting', 'no such thing')
  await p.until('/No setting fits/.test(document.querySelector(".in").innerText)')
})

test('the index is tidied, and what was picked forgotten', async () => {
  await go('Index and privacy')
  await press(p, 'Tidy up')
  await p.until('!/Tidying/.test(document.querySelector(".in").innerText)', 30_000)
  await press(p, 'Forget')
  await press(p, 'Forget all of it?')
  await until('nothing opened', async () => (await c.api<{ results: { item: { opens: number } }[] }>('/v1/search', 'POST', { text: 'crane' })).results.every(h => !h.item.opens))
  await nothingWrong()
})

test('the user says what is worth learning', async () => {
  await go('Index and privacy')
  const on = (name: string) => p.run<string>(`[...document.querySelectorAll('[aria-label="Learn these"] button')].find(b => b.innerText.trim() === ${JSON.stringify(name)})?.getAttribute('aria-checked') ?? 'missing'`)
  assert.deepEqual([await on('Documents'), await on('Web pages'), await on('Code'), await on('Logs and data')], ['true', 'true', 'false', 'false'])
  await press(p, 'Code', '[aria-label="Learn these"]')
  await press(p, 'Web pages', '[aria-label="Learn these"]')
  await keeps('both', k => { const l = k.indexing?.learn as Record<string, boolean> | undefined; return l?.code === true && l.page === false && l.bookmark === false })
  assert.deepEqual([await on('Web pages'), await on('Code')], ['false', 'true'])
  await press(p, 'Code', '[aria-label="Learn these"]')
  await press(p, 'Web pages', '[aria-label="Learn these"]')
  await keeps('what it was', k => { const l = k.indexing?.learn as Record<string, boolean> | undefined; return l?.code !== true && l?.page !== false })
  await nothingWrong()
})

test('how Crowler searches by meaning is its own matter: no page speaks of it', async () => {
  const parts = await p.run<string[]>('[...document.querySelectorAll("nav button")].map(b => b.innerText)')
  assert.ok(parts.length > 10 && !parts.includes('Meaning'), parts.join(', '))
  for (const part of parts) {
    await go(part)
    await p.until('document.querySelector(".page .in")?.innerText.length > 40')
    assert.doesNotMatch(await p.run<string>('document.body.innerText'), /jina|embedding|hugging|meaning model|search model/i, part)
  }
  await go('All settings')
  assert.deepEqual(await p.run('[...document.querySelectorAll(".page code")].map(x => x.innerText).filter(x => x.startsWith("meaning"))'), [])
  assert.ok(await p.run<number>('document.querySelectorAll(".page code").length') > 40)
})

test('the folder, the licences and the settings file open', async () => {
  const opened = (end: string) => until(end, async () => c.noted.some(n => n[0] === 'open' && n[1]!.endsWith(end)))
  await go('Index and privacy')
  await press(p, 'Show the folder')
  await opened('/data')
  await go('About and updates')
  await press(p, 'Licences')
  await opened('/licences')
  await go('All settings')
  await press(p, 'Open settings.json')
  await opened('/data/settings.json')
})

test('the first steps lead through, and stay away afterwards', async () => {
  await p.run('location.hash = "welcome"; location.reload()')
  await p.until('document.querySelector(".welcome .hello")')
  await press(p, 'Go on')
  await p.until('/What should Crowler search/.test(document.body.innerText)')
  await press(p, 'Add a folder')
  await until('the folder', async () => (await c.find('tram')).length === 1)
  await press(p, 'Go on')
  await p.until('/Press these keys/.test(document.body.innerText)')
  await press(p, 'Back')
  await p.until('/What should Crowler search/.test(document.body.innerText)')
  await press(p, 'Go on')
  // the window closes with it
  await press(p, 'Start searching').catch(e => assert.match(String(e), /window is gone/))
  await until('it to be remembered', async () => (JSON.parse(readFileSync(join(c.at, 'data/window.json'), 'utf8')) as { welcomed?: boolean }).welcomed)
})
