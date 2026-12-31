import assert from 'node:assert/strict'
import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import type { Asked } from '../accounts/kit'
import type { Page } from '../drive'
import { Crowler, fill, html, press, put, slowly, standIn, until, wait } from './kit'
import { model } from './model'
import { naget, vault } from './naget'

const long = (about: string) => Array.from({ length: 14 }, (_, k) => `Paragraph ${k + 1} is ${about}, and says so at some length, so that there is more of it than fits into a single passage of what was read, however large one is.`).join('\n\n')
const files = {
  'crane plan.md': '# Crane at the west pier\n\nThe base needs forty bolts. Marta orders them in March.',
  'long report.md': `# Report on the harbour\n\n${long('about the weather')}\n\nThe bolts for the crane come from Porto.\n\n${long('about the tides')}`,
  'bread.txt': 'Mix the flour, wait an hour, and bake.',
}
let c: Crowler, llm: Awaited<ReturnType<typeof model>>, web: Awaited<ReturnType<typeof naget>>, door: Awaited<ReturnType<typeof standIn>>
/** What the page of naget.com was asked for, and what it says to a new key. */
const asked: Asked[] = []
/** The packs of pages about tides, which take 0.2 credits. */
const page = (at: string, title: string, says: string) => ({ id: `https://${at}`, text: `${title}\n\n2026-03-14\n\n${says}`, metadata: { title, url: `https://${at}`, date: '2026-03-14', category: 'tier1/article' } })
const packs: Record<string, object> = {
  'POST /web-index/packs/plan': { data: [{ name: 'web-1', description: 'how tides work', document_count: 2, price_micros: 200_000 }] },
  'POST /web-index/packs/web-1/download': { documents: [page('www.sea.example/tides', 'Why tides come', 'The moon pulls the sea. Twice a day the water is high.'), page('boats.example/mud', 'A boat in the mud', 'Who anchors at high water may lie in the mud six hours later.')] },
}
let gives: object | Response = { key_id: 'k1', name: 'Crowler', key: 'made-by-crowler' }
/** What it keeps of private collections, and what stands in for its program that encrypts them. */
const atNaget = vault(), program = join(import.meta.dirname, '../../../target/debug/examples', `naget-local${process.platform === 'win32' ? '.exe' : ''}`)

before(async () => {
  llm = await model(() => 'The base needs **forty bolts** [1].')
  web = await naget(() => 503, a => packs[a.what] ?? atNaget.answer(a))
  door = await standIn(['naget.com'], q => {
    const at = q.url.pathname
    if (at === '/login') return html(`<h1>Made up</h1><button onclick="localStorage.setItem('access_token', 'of-the-page')">Sign in</button>`)
    if (at.startsWith('/api/')) asked.push(q)
    if (q.headers.authorization !== 'Bearer of-the-page') return new Response('{}', { status: 401 })
    if (at === '/api/auth/me') return { user_id: 'u1', display_name: 'Ada', email: 'ada@acme.example' }
    return at === '/api/developer/keys' && q.method === 'POST' ? gives : undefined
  })
  c = await Crowler.start({ files, args: door.args, settings: { llm: llm.settings, web: web.settings }, env: { NAGET_LOCAL_BIN: program } })
  await until('the files', async () => (await c.find('')).length === 3 && !(await c.api<{ reading: boolean }>('/v1/status')).reading)
})
after(async () => { await c?.end(); llm?.end(); web?.end(); door?.end() })

const kept = () => JSON.parse(readFileSync(join(c.at, 'data/settings.json'), 'utf8')) as { web?: { key?: string }; naget?: { account?: string; filter?: { results?: boolean; of?: object } } }
const text = 'document.querySelector(".in").innerText.replace(/\\s+/g, " ")'

const off = (label: string) => `document.querySelector('[aria-label="${label}"]')?.disabled === true`

test('signing in to Naget makes a key for Crowler, and nothing else of it is kept', async () => {
  // where a service is needed it stands with a button to sign in, and what needs it waits
  const p = await c.settings('answers')
  await p.until(`/Only what answers you .+ Naget Its context filter takes no credits Sign in Enter a key/.test(${text}) && ${off('Pick what answers in the results')}`)
  await c.settings('collections')
  await p.until(`/Private collections .+ Naget Keeps them for your other computers\\. The first GB is free Sign in Enter a key/.test(${text}) && ${off('The collection to keep at Naget')}`)
  await c.settings('web')
  await p.until(`/DuckDuckGo Up to 10 pages N Naget A search engine for the web/.test(${text}) && ${off('A subject')}`)
  const enter = async () => {
    await press(p, 'Sign in')
    const view = await c.page('naget.com/login')
    await view.until('document.querySelector("button")')
    await wait(1500)
    await view.run('document.querySelector("button").click()')
  }
  // without an invitation there is no key
  gives = Response.json({ error: { code: 'early_access_required', message: 'made up' } }, { status: 403 })
  await enter()
  await p.until('/lets in by invitation for now/.test(document.querySelector(".trouble")?.innerText)')
  await press(p, 'Put away')
  assert.equal(kept().naget?.account, undefined)

  // (what the last sign-in left is gone: the page asks again)
  gives = { key_id: 'k1', name: 'Crowler', key: 'made-by-crowler' }
  asked.length = 0
  await enter()
  await p.until(`/DuckDuckGo Up to 10 pages N Naget Signed in as Ada\\. 1.987.5 free credits left today/.test(${text})`)
  const made = asked.filter(q => q.url.pathname === '/api/developer/keys')
  assert.ok(made.length === 1 && /^Crowler \((Mac|Windows|Linux), \d+ \w+ \d{4}\)$/.test(String((made[0]!.json as { name: string }).name)), JSON.stringify(made.map(m => m.json)))
  assert.deepEqual([kept().web?.key, kept().naget?.account], ['naget', 'Ada'])
  assert.equal(web.all.at(-1)!.key, 'Bearer made-by-crowler')
  assert.doesNotMatch(readFileSync(join(c.at, 'data/settings.json'), 'utf8'), /made-by-crowler|of-the-page/)
  // it holds for all that needs it
  await c.settings('answers')
  await p.until(`!/Its context filter takes no credits/.test(${text}) && document.querySelector('[aria-label="Pick what answers in the results"]')?.disabled === false`)
  await c.settings('web')

  // out again, and in with a key of one's own
  await p.until(`/Signed in as Ada/.test(${text})`)
  const leave = async () => { await press(p, 'Sign out'); await press(p, 'Take the key away?'); await p.until(`/DuckDuckGo Up to 10 pages N Naget A search engine for the web/.test(${text})`) }
  await leave()
  assert.deepEqual([kept().web?.key, kept().naget?.account], [undefined, undefined])
  await press(p, 'Enter a key')
  await fill(p, 'Key for Naget', 'wrong')
  await press(p, 'Keep')
  await p.until(`/Signed in with your key\\. Naget does not take your key/.test(${text})`)
  await leave()
  await press(p, 'Enter a key')
  await fill(p, 'Key for Naget', 'my-own')
  await press(p, 'Keep')
  await p.until(`/Signed in with your key\\. 1.987.5 free credits/.test(${text})`)
})

test('of what is found only the sentences that answer are shown, once the user wants that', async () => {
  const p = await c.settings('answers'), s = c.search
  await c.type('bolts for the crane', 'document.querySelectorAll(".left .row").length === 2')
  await wait(900)
  assert.ok(!web.all.some(a => a.what === 'POST /read'), 'nothing goes there before that')
  await press(p, 'Pick what answers in the results')
  await until('the setting', async () => kept().naget?.filter?.results === true)

  const line = (title: string) => `[...document.querySelectorAll(".left .row")].find(r => r.querySelector("b").textContent === ${JSON.stringify(title)})?.querySelector(".l2.told")?.textContent`
  await s.until(`${line('crane plan.md')} === "The base needs forty bolts."`)
  assert.equal(await s.run(line('long report.md')), 'The bolts for the crane come from Porto.')
  assert.ok(await s.run('document.querySelector(".left .l2.told mark")?.textContent'))
  await s.until('/2 results in \\d+ ms, sentences picked by Naget/.test(document.querySelector(".foot").innerText)')

  // in what is short they are marked, in what is long they are listed as well
  const go = (title: string) => s.run(`[...document.querySelectorAll(".left .row")].find(r => r.querySelector("b").textContent === ${JSON.stringify(title)}).click()`)
  await go('crane plan.md')
  await s.until('document.querySelector(".view .told")?.textContent === "The base needs forty bolts."')
  assert.equal(await s.run('document.querySelector(".answers")'), null)
  await go('long report.md')
  await s.until('/What answers this/.test(document.querySelector(".answers")?.innerText)')
  await s.run('document.querySelector(".view").scrollTop = 0')
  await press(s, 'The bolts for the crane come from Porto.', '.answers')
  const seen = '(() => { const [m, v] = [".view .told.now", ".view"].map(q => document.querySelector(q)?.getBoundingClientRect()); return !!m && m.top > v.top && m.bottom < v.bottom })()'
  await s.until(seen)
  // again after scrolling away
  await s.run('document.querySelector(".view").scrollTop = 0')
  await press(s, 'The bolts for the crane come from Porto.', '.answers')
  await s.until(seen)

  // one word names a thing and asks nothing; and while somebody types nothing goes there
  const before = web.all.length
  await c.type('bolts', 'document.querySelectorAll(".left .row").length === 2')
  await wait(900)
  await c.type('forty bolts for', 'document.querySelector(".left .row b")?.textContent === "crane plan.md"')
  await c.type('spoiled bread', 'document.querySelector(".left .row b") || true')
  assert.equal(web.all.length, before)
  // what goes wrong is said, and what was found stays
  await c.type('spoiled bolts crane base', 'document.querySelectorAll(".left .row").length > 0')
  await s.until('/results?\\. Naget has a problem of its own/.test(document.querySelector(".foot").innerText)')
  assert.ok(await s.run('document.querySelectorAll(".left .row").length > 0 && !document.querySelector(".l2.told")'))
})

test('an answer is written from what is left, and says where the passages went', async () => {
  const p = await c.settings('answers'), s = c.search
  await press(p, 'Pick what answers for the language model')
  await until('the setting', async () => (kept().naget?.filter as { answers?: boolean })?.answers === true)
  await c.type('How many bolts for the crane?', 'true')
  await s.key('Tab')
  await s.until('/forty bolts/.test(document.querySelector(".ans")?.innerText)')
  await s.until('/The question and the passages went to naget.com, too/.test(document.querySelector(".foot").innerText)')
  const said = llm.asked.map(m => JSON.stringify(m)).find(m => m.includes('Sources:'))!
  assert.ok(said.includes('come from Porto') && !said.includes('about the tides'), said.slice(0, 1500))
  await s.key('Escape')
  await s.until('!document.querySelector(".ans")')

  await press(p, 'Mail and messages, too')
  await until('the setting', async () => JSON.stringify(kept().naget?.filter?.of) === '{"mail":true,"messages":true}')
  await p.until(`/Passages of your things go to naget.com this way/.test(${text})`)
})

test('pages about a subject are fetched after a yes, and then searched here without asking anybody', async () => {
  const p = await c.settings('web'), s = c.search, view = 'document.querySelector(".left")?.innerText'
  await fill(p, 'A subject', 'how tides work')
  await press(p, 'See what there is')
  await p.until(`/2 pages They take about 0.2 credits that were added to your account, and it has 0. The free ones of the day do not count for pages/.test(${text})`)
  assert.ok(!web.all.some(a => a.what.endsWith('/download')), 'nothing is fetched before the yes')
  await press(p, 'Fetch them')
  await p.until(`/how tides work 2 pages, fetched/.test(${text})`)
  assert.deepEqual(web.all.filter(a => a.what.endsWith('/download')).map(a => a.body), [{ max_price_micros: 200_000 }])

  const before = web.all.length
  await until('them to be found', async () => (await c.api<{ pages: unknown[] }>('/v1/web', 'POST', { text: 'moon pulls the sea' })).pages.length === 1)
  await c.type('moon pulls the sea', 'document.querySelectorAll(".left .row").length === 0')
  await s.key('Enter', ['Alt'])
  await s.until(`/Why tides come[^]*sea.example/.test(${view})`)
  assert.ok(await s.run('!!document.querySelector(".left .row [title=\\"Kept on this computer\\"]") && /Pages of the web that are kept on this computer/.test(document.querySelector(".tabs").innerText) && /^1 page kept here$/m.test(document.querySelector(".foot").innerText)'))
  assert.deepEqual([web.all.length, web.asked.length], [before, 0], 'nobody hears of it')

  // with the web they stand first, and when that is away they are what there is
  await press(p, 'Search the web')
  await until('the setting', async () => (kept().web as { on?: boolean })?.on === true)
  await s.key('Escape')
  await c.type('moon pulls the sea', 'document.querySelectorAll(".left .row").length === 0')
  await s.key('Enter', ['Alt'])
  await s.until(`/Only pages kept on this computer. Naget has a problem of its own[^]*Why tides come/.test(${view})`)
  assert.equal(web.asked.at(-1)!.query, 'moon pulls the sea')
  await s.key('Escape')

  await press(p, 'Find them with everything else')
  await c.type('moon pulls the sea', 'document.querySelector(".left .row b")?.textContent === "Why tides come"')

  // taken out, nothing of it stays
  await press(p, 'More about how tides work')
  await press(p, 'Take out of Crowler')
  await press(p, 'Take out it and 2 items?')
  await p.until(`!/how tides work/.test(${text})`)
  await c.type('moon pulls the sea ', 'document.querySelectorAll(".left .row").length === 0')
})

/** Presses a button as soon as it is there. */
const soon = async (p: Page, words: string) => { await p.until(`[...document.querySelectorAll('button')].some(b => b.innerText.trim() === ${JSON.stringify(words)})`); await press(p, words) }

test('a private collection is on another computer once its code is there', { skip: !existsSync(program) && 'what stands in for Naget’s program is not built: cargo build -p crowler-engine --example naget-local' }, async () => {
  const p = await c.settings('collections'), keep = 'The collection to keep at Naget', more = 'More about the private collection Boats and cranes'
  const made = await c.api<{ id: string }>('/v1/collections', 'POST', { name: 'Boats and cranes', folders: [join(c.at, 'files')], only: ['*.md'] })
  await until('the things in it', async () => (await c.api<{ items: number }>(`/v1/collections/${made.id}`)).items === 2)
  await p.until(`document.querySelector('[aria-label="${keep}"] [value="${made.id}"]')`)
  await put(p, keep, made.id)
  await p.until(`/2 items. Their words and details go there, encrypted/.test(${text})`)
  await press(p, 'Keep it there')
  await p.until(`/Boats and cranes 2 items from here, [\\d.]+ (bytes|KB) at Naget, synced just now/.test(${text})`)
  assert.equal(atNaget.indexes.size, 1)
  for (const f of atNaget.files.values()) assert.doesNotMatch(f.toString('latin1'), /crane|bolts|Marta/i)
  await press(p, 'Copy its code')
  const code = await until('the code', async () => c.noted.findLast(n => n[0] === 'copy')?.[1])
  assert.match(code, /^Boats and cranes crowler-[0-9a-f]{12}#[A-Za-z0-9+/]{43}=$/)
  // it is nowhere to be seen, and in no file
  assert.ok(!(await p.run<string>('document.body.innerHTML')).includes(code.split('#')[1]!) && !readFileSync(join(c.at, 'data/settings.json'), 'utf8').includes(code.split('#')[1]!))

  const other = await Crowler.start({ settings: { files: { on: false }, web: web.settings }, env: { NAGET_LOCAL_BIN: program } })
  try {
    const o = await other.settings('collections')
    await soon(o, 'Enter a key')
    // (also when the key is still on its way)
    await slowly(o, true)
    await fill(o, 'Key for Naget', 'my-own')
    await press(o, 'Keep')
    await fill(o, 'The code of a private collection', 'Boats crowler-1#abc')
    await press(o, 'Add it')
    await o.until(`/This is not the code of a private collection/.test(${text})`)
    await slowly(o, false)
    await fill(o, 'The code of a private collection', code)
    await press(o, 'Add it')
    await o.until(`/Boats and cranes 2 items from your other computers, [\\d.]+ (bytes|KB) at Naget, synced just now/.test(${text})`)

    // it is found there like anything else, and says that it is not there itself
    const s = other.search
    await until('it to be found', async () => (await other.find('forty bolts'))[0]?.item.title === 'crane plan.md')
    await other.type('forty bolts', 'document.querySelector(".left .row b")?.textContent === "crane plan.md"')
    await s.until('/^Boats and cranes › .+ › files$/.test(document.querySelector(".meta dd")?.textContent)')
    await s.until('/^It is on .+/.test(document.querySelector(".acts .far")?.innerText)')
    await s.key('Enter')
    await s.until('/This is on “.+”. Here is only what Crowler knows of it/.test(document.querySelector(".foot")?.innerText)')
    assert.ok(!other.noted.some(n => n[0] === 'open'))
    // (as a collection, and among the private ones)
    await o.until(`${text}.match(/Boats and cranes 2 items from your other computers/g)?.length === 2`)

    // what changes on one of them changes on the other
    writeFileSync(join(c.at, 'files/crane plan.md'), '# Crane at the west pier\n\nThe base needs sixty bolts.')
    // (a word that only the new text has: by “bolts” the old one may be found as well)
    await until('the change', async () => (await c.find('sixty'))[0]?.item.title === 'crane plan.md')
    const at = () => atNaget.indexes.values().next().value!.revision, before = at()
    // (what has just come may still be put away, and until then the button says “Stop”)
    await soon(p, 'Sync now')
    await until('it to be sent', async () => at() > before)
    await soon(o, 'Sync now')
    await until('it to be there', async () => (await other.find('sixty'))[0]?.item.title === 'crane plan.md')

    // deleted at Naget, the others hear of it. (The first computer has the collection still, and offers it again)
    const gone = `!document.querySelector('[aria-label="${more}"]')`
    await press(p, 'Delete it at Naget, too')
    await press(p, 'Delete it for all of them?')
    await p.until(gone)
    assert.equal(atNaget.indexes.size, 0)
    assert.equal((await c.find('sixty'))[0]?.item.title, 'crane plan.md')
    await soon(o, 'Sync now')
    await o.until(`/Boats and cranes Naget does not have this collection any more/.test(${text})`)
    await press(o, 'Take out of Crowler')
    await press(o, 'Take out it and 2 items?')
    await o.until(gone)
    await until('nothing of it', async () => !(await other.find('bolts')).length)
  } finally { await other.end() }
})
