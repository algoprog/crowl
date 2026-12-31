import assert from 'node:assert/strict'
import { mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { after, before, test } from 'node:test'
import { model } from './model'
import { naget } from './naget'
import { Crowler, picture, press, until, wait } from './kit'

const files = {
  'Harbour/crane plan.md': '# The new crane\n\nThe crane stands on the west pier. Its base needs forty bolts, and Marta orders them in March.\n',
  'Harbour/tide table.txt': 'High water at noon, low water at six. The west pier floods in spring.\n',
  'Kitchen/miso soup.txt': 'Warm the stock, but do not let it boil. Stir in the miso at the end.\n',
  'Kitchen/bread.txt': 'Four hundred grams of flour, a spoon of salt. Let it rest for a night.\n',
  'Pictures/red door.png': picture(320, 200, [180, 40, 30]),
  'Pictures/blue tiles.png': picture(200, 300, [30, 60, 170]),
  'Pictures/green field.png': picture(400, 160, [40, 140, 60]),
}
const pages = [
  { title: 'Spring tides explained', url: 'https://www.tides.example/spring', filtered_snippet: '# Spring tides explained\n\nAt **full moon** the high water stands higher. ![a buoy](https://tides.example/buoy.png)\n\n- See [the tables](https://tides.example/tables) of the west pier.', date: '2026-03-14', date_source: 'published' },
  { title: 'A pier in winter', url: 'https://piers.example/winter', snippet: 'Bread and miso for the crew.', date: '2026-11-02', date_source: 'crawled' },
]
let c: Crowler, llm: Awaited<ReturnType<typeof model>>, web: Awaited<ReturnType<typeof naget>>

before(async () => {
  llm = await model(last => (last.startsWith('Which short questions') ? 'Who orders the bolts?\nWhen does the pier flood?' : last.includes('Last question:') ? 'When are the bolts for the crane ordered?' : 'The base needs **forty bolts** [1].'))
  web = await naget(q => (q.includes('nothing') ? [] : q.includes('spent') ? 402 : pages))
  c = await Crowler.start({ files, settings: { llm: llm.settings, web: web.settings } })
  await until('the files', async () => { const s = await c.api<{ kinds: { image?: number }; reading: boolean; waiting: { words: number } }>('/v1/status'); return s.kinds.image === 3 && !s.reading && s.waiting.words === 0 }, 60_000)
})
after(async () => { await c?.end(); llm?.end(); web?.end() })

test('finds while one types, also by the beginning of a word', async () => {
  await c.type('cra', 'document.querySelector(".left .row b")?.innerText === "crane plan.md"')
  // the words that were found are marked, in the row and beside it
  assert.ok(await c.search.run('document.querySelectorAll(".left .row mark").length > 0'))
  await c.search.until('/forty bolts/.test(document.querySelector(".prev")?.innerText)')
  await c.type('west pier', 'document.querySelectorAll(".left .row").length === 2')
  assert.deepEqual((await c.rows()).sort(), ['crane plan.md', 'tide table.txt'])
})

test('the keys move, open, and what was opened comes first next time', async () => {
  await c.type('west pier', 'document.querySelectorAll(".left .row").length === 2')
  const [first, second] = await c.rows()
  await c.search.key('ArrowDown')
  assert.equal(await c.search.run('document.querySelector(".row.on b").textContent'), second)
  await c.search.key('Enter')
  const opened = await until('the file to be opened', async () => c.noted.find(n => n[0] === 'open'))
  assert.ok(opened[1]!.endsWith(second!))
  await until('it to come first', async () => { await c.type('west pier', 'document.querySelectorAll(".left .row").length === 2'); return (await c.rows())[0] === second })
  assert.notEqual(first, second)
  await c.search.key('Enter', [process.platform === 'darwin' ? 'Meta' : 'Control'])
  await until('its folder to be shown', async () => c.noted.some(n => n[0] === 'folder' && n[1]!.endsWith(second!)))
})

test('put away it rests, and shown again it has what came in meanwhile', async () => {
  const s = c.search
  await s.run('window.crowler.ask("search")')
  await c.type('gooseberry', '/Nothing found/.test(document.body.innerText)')
  // what moves as long as there is something to learn
  await s.run(`(() => { const b = document.createElement('div'); b.className = 'busy probe'; b.innerHTML = '<i></i>'; document.body.append(b) })()`)
  const moving = () => s.run<boolean>('document.querySelector(".probe i").getAnimations().some(a => a.playState === "running")')
  assert.ok(await moving())
  await s.run('window.crowler.ask("hide")')
  await until('it to rest', async () => !(await moving()))
  writeFileSync(join(c.at, 'files/jam.txt'), 'A pound of gooseberries to a pound of sugar.')
  await until('the engine to have it', async () => (await c.find('gooseberry')).length === 1)
  await wait(3500)
  assert.deepEqual(await c.rows(), [])
  await s.run('window.crowler.ask("search")')
  await until('the new file', async () => (await c.rows())[0] === 'jam.txt')
  assert.ok(await moving())
  await s.run('document.querySelector(".probe").remove()')
  rmSync(join(c.at, 'files/jam.txt'))
})

test('a button opens the settings, in every state of the window', async () => {
  const s = c.search, [mod, keys] = process.platform === 'darwin' ? ['Meta', '⌘,'] as const : ['Control', 'Ctrl+,'] as const
  // it is there as a whole, and nothing lies over it
  const at = async (state: string, what = '.q button[aria-label="Settings"]'): Promise<{ x: number; y: number }> => {
    const p = await s.run<{ x: number; y: number; there: boolean }>(`(b => { const r = b.getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2; return { x, y, there: r.width > 20 && r.right <= innerWidth && r.bottom <= innerHeight && document.elementFromPoint(x, y)?.closest('button') === b } })(document.querySelector(${JSON.stringify(what)}))`)
    assert.ok(p.there, `${what} can be clicked ${state}`)
    return p
  }
  await s.run('window.crowler.ask("search")')
  // the largest letters in the smallest window, and in its first row all that can stand there
  await c.api('/v1/settings', 'PATCH', { look: { scale: 1.5 } })
  await s.send('Emulation.setDeviceMetricsOverride', { width: 620, height: 480, deviceScaleFactor: 1, mobile: false })
  await c.type('crane', 'document.querySelector(".left .row b")?.innerText === "crane plan.md"')
  await at('beside results')
  await s.key('Enter', ['Alt'])
  await s.until('document.querySelector(".app.web .chip")')
  await at('beside pages of the web')
  await s.key('Escape')
  await s.key('p', [mod])
  await s.until('document.querySelector(".app.wall")')
  await at('over the pictures')
  await s.key('Escape')
  await s.until('document.querySelector(".app.find")')
  await s.key('g', [mod])
  await s.until('document.activeElement.matches(".within .find input")')
  await s.type('harb')
  await s.until('/^Harbour/.test(document.querySelector(".within .over .to b, .within .over .to")?.innerText.trim())')
  await s.key('Enter')
  // (without words nothing is asked yet)
  await c.type('')
  await s.key('Tab')
  await s.until('document.querySelectorAll(".app.ask .field .chip").length === 2')
  await at('beside a question')
  for (const what of ['Look in everything', 'Back to the search']) await at('beside a question', `.q button[aria-label="${what}"]`)
  assert.ok(await s.run('(f => f.querySelector("input").getBoundingClientRect().right < f.getBoundingClientRect().right + 1)(document.querySelector(".q .field"))'), 'what is typed keeps to its field')
  for (const what of ['Look in everything', 'Back to the search']) await press(s, what, '.q')
  await s.until('document.querySelector(".app.find")')
  // and when the first row is all there is
  await s.send('Emulation.clearDeviceMetricsOverride')
  await c.api('/v1/settings', 'PATCH', { look: { start_with: 'nothing' } })
  await c.type('', '!document.querySelector(".foot") && document.querySelector(".q").getBoundingClientRect().bottom < innerHeight + 1')
  const { x, y } = await at('alone')

  assert.equal(await s.run('document.querySelector(".q button[aria-label=Settings]").title'), `Settings (${keys})`)
  for (const type of ['mousePressed', 'mouseReleased']) await s.send('Input.dispatchMouseEvent', { type, x, y, button: 'left', clickCount: 1 })
  const p = await c.page('settings.html')
  await p.until('document.querySelector(".in > *")')
  assert.deepEqual(c.noted.findLast(n => n[0] === 'show'), ['show', 'settings.html#look'])
  await s.until('document.documentElement.classList.contains("resting")')
  // back in the search, what is typed goes where it belongs
  await c.api('/v1/settings', 'PATCH', { look: { start_with: null, scale: null } })
  await s.run('window.crowler.ask("search")')
  await s.until('!document.documentElement.classList.contains("resting") && document.activeElement.matches(".q input")')
})

test('tabs and times narrow, and say so when nothing is left', async () => {
  await c.type('t', 'document.querySelectorAll(".tabs [role=tab]").length > 2')
  const tabs = await c.search.run<string[]>('[...document.querySelectorAll(".tabs [role=tab]")].map(t => t.innerText.replace(/\\s*\\d+$/, ""))')
  assert.deepEqual(tabs.slice(0, 3), ['All', 'Files', 'Pictures'])
  await press(c.search, 'Pictures', '.tabs')
  await c.search.until('[...document.querySelectorAll(".left .row b")].every(b => /\\.png$/.test(b.innerText)) && document.querySelectorAll(".left .row").length > 1')
  await press(c.search, 'Any time', '.narrow')
  await press(c.search, 'Yesterday', '.narrow')
  await c.search.until('/only looking in a part/.test(document.querySelector(".blank")?.innerText)')
  await press(c.search, 'Look everywhere')
  await c.search.until('document.querySelectorAll(".left .row").length > 3')
})

test('each sort of things is a collection with parts, and one is found by its name', async () => {
  const s = c.search, MOD = process.platform === 'darwin' ? 'Meta' : 'Control'
  const list = '[...document.querySelectorAll(".within .over .to")].map(b => b.innerText.replace(/\\s+/g, " ").trim()).join("|")'
  const now = (name: string) => s.until(`document.querySelector(".within > button")?.innerText.trim() === ${JSON.stringify(name)}`)
  // (a file that came and went in a test before this one may still be on its way out)
  await until('what went to be gone', async () => (await c.api<{ id: string; items: number }[]>('/v1/automatic')).find(o => o.id === '@documents')?.items === 4)
  await c.type('', '!!document.querySelector(".within")')
  // by the keys, and with the keys through the list: what is in one is unfolded, and chosen
  await s.key('g', [MOD])
  await s.until(`${list} === 'Everything 10|Documents 4|Images 3'`)
  for (const k of ['ArrowDown', 'ArrowDown', 'ArrowRight']) await s.key(k)
  await s.until(`${list} === 'Everything 10|Documents 4|Harbour 2|Kitchen 2|Images 3'`)
  for (const k of ['ArrowDown', 'Enter']) await s.key(k)
  await now('Harbour')
  await s.until('[...document.querySelectorAll(".left .row b")].map(b => b.textContent).sort().join() === "crane plan.md,tide table.txt"')
  // the search goes on where it was
  assert.equal(await s.run('document.activeElement.matches(".q input")'), true)
  // by its name, by what people call it as well, and by that of a folder
  for (const [name, is] of [['pic', 'Images 3'], ['kit', 'Kitchen Documents 2']] as const) {
    await s.key('g', [MOD])
    await s.until('document.activeElement.matches(".within .find input")')
    await s.type(name)
    await s.until(`${list}.startsWith(${JSON.stringify(is)})`)
    await s.key('Enter')
    await now(is.split(' ')[0]!)
  }
  await s.until('document.querySelectorAll(".left .row").length === 2')
  // in the search field too, beside what is chosen, and one after the other where nobody has made any
  await c.type('in:images', 'document.querySelectorAll(".left .row").length === 5')
  await s.key('e', [MOD])
  await now('Everything')
  await s.until('document.querySelectorAll(".left .row").length === 3')
  await c.type('')
  await s.key('e', [MOD])
  await now('Documents')
  await s.key('e', [MOD])
  await now('Images')
  await s.key('e', [MOD])
  await now('Everything')
  // who does not want them has none
  await c.api('/v1/settings', 'PATCH', { look: { automatic_off: ['images'] } })
  await s.until(`!!document.querySelector('.within')`)
  await s.key('g', [MOD])
  await s.until(`${list} === 'Everything 10|Documents 4'`)
  await s.key('Escape')
  await c.api('/v1/settings', 'PATCH', { look: { automatic: false } })
  await s.until('!document.querySelector(".within")')
  await c.api('/v1/settings', 'PATCH', { look: { automatic: null, automatic_off: null } })
  await now('Everything')
})

test('answers a question from the files, and names them', async () => {
  await c.type('how many bolts does the crane need?')
  await c.search.key('Tab')
  await c.search.until('document.querySelector(".ans .next button")')
  assert.match(await c.search.run('document.querySelector(".ans section.now").innerText'), /forty bolts/)
  assert.match(await c.search.run('document.querySelector(".srcs").innerText'), /crane plan\.md/)
  // the model was handed the passage, and told what may be used
  assert.ok(llm.asked.some(m => JSON.stringify(m).includes('forty bolts, and Marta orders them')))
  // a follow-up is understood from the talk so far
  await c.search.run('document.querySelector(".q input").focus()')
  await c.search.type('and when are they ordered?')
  await c.search.key('Enter')
  await c.search.until('document.querySelectorAll(".ans section").length === 2 && document.querySelector(".ans .next button")')
  await c.search.key('Escape')
  await c.search.until('!document.querySelector(".ans")')
})

test('the web is searched when the user says so, and only then', async () => {
  const s = c.search, mod = process.platform === 'darwin' ? 'Meta' : 'Control'
  const says = (what: string, t: string) => s.until(`document.querySelector(${JSON.stringify(what)})?.innerText.replace(/\\s+/g, " ").includes(${JSON.stringify(t)})`)
  const queries = () => web.asked.map(a => a.query)
  // shown again after a while it begins anew: a question is no longer one that follows those of before
  await c.api('/v1/settings', 'PATCH', { look: { remember_seconds: 0 } })
  await c.type('something else')
  await until('a new beginning', async () => { await s.run('window.crowler.ask("search")'); await wait(150); return s.run('document.querySelector(".q input").value === ""') })
  await c.api('/v1/settings', 'PATCH', { look: { remember_seconds: null } })
  await c.type('high water', 'document.querySelector(".left .row b")?.innerText === "tide table.txt"')
  await s.key('Enter', ['Alt'])
  await says('.blank', 'Crowler can search the web, too')
  await s.key('Enter')
  await wait(200)
  assert.deepEqual(queries(), [], 'before the user has allowed it, nobody is asked')
  await press(s, 'Switch on web search')
  await s.until('document.querySelectorAll(".left .row").length === 2')
  assert.deepEqual([await c.rows(), queries(), web.asked[0]!.depth, web.asked[0]!.key], [['Spring tides explained', 'A pier in winter'], ['high water'], 'balanced', ''])
  assert.match(await s.run('document.querySelector(".left .row").innerText'), /14 Mar|Mar 14|March/)
  // what a page says is words: nothing in it is fetched, and no address in it can be clicked
  await says('.prev .view', 'Spring tides explained At full moon the high water stands higher. • See the tables of the west pier.')
  assert.equal(await s.run('document.querySelectorAll(".prev img, .prev a").length'), 0)
  // the date when it was only read is not told as that of the page
  await s.key('ArrowDown')
  await says('.prev', 'Bread and miso for the crew. Where piers.example/winter')
  assert.ok(!/Published/.test(await s.run('document.querySelector(".prev").innerText')))

  // other words wait for the key, and a time is a new question
  await s.type(' at the pier')
  await says('.foot', 'Search')
  await wait(400)
  assert.deepEqual(queries(), ['high water'])
  await s.key('Enter')
  await until('the second question', async () => queries()[1] === 'high water at the pier')
  await s.until('document.querySelector(".left .row.on b")?.textContent === "Spring tides explained"')
  await press(s, 'Any time', '.narrow')
  await press(s, 'Last 30 days', '.narrower')
  await until('the third', async () => web.asked[2]?.freshness?.after && !web.asked[2].freshness.before)
  await s.until('document.querySelector(".left .row")')
  await s.key('c', [mod, 'Shift'])
  await until('its address', async () => c.noted.some(n => n[0] === 'copy' && n[1] === 'https://www.tides.example/spring'))
  await s.key('Enter')
  await until('the page', async () => c.noted.some(n => n[0] === 'address' && n[1] === 'https://www.tides.example/spring'))

  // what one has that is like it, and an answer from both
  await s.key('l', [mod])
  await says('.field .chip', 'Like Spring tides explained')
  await s.until('[...document.querySelectorAll(".left .row b")].some(b => b.textContent === "tide table.txt")')
  await s.key('Escape')
  await c.type('How many bolts does the crane need?')
  await s.key('Enter', ['Alt'])
  await s.until('document.querySelector(".left .row b")?.textContent === "Spring tides explained"')
  const before = web.asked.length
  await s.key('Tab')
  await s.until('document.querySelector(".ans .next button")')
  assert.equal(web.asked.length, before, 'the same question a moment ago is known')
  assert.ok(await s.run('document.querySelector("button[aria-label=\\"Look on the web as well\\"]").ariaPressed === "true"'))
  await says('.foot', 'The question went to naget.com, too')
  assert.ok(llm.asked.some(m => JSON.stringify(m).includes('Spring tides explained (web page, tides.example, 2026-03-14)')))
  // a follow-up: the web is told what was typed, not what was answered
  await s.run('document.querySelector(".q input").focus()')
  await s.type('and when?')
  await s.key('Enter')
  await until('the web to be asked', async () => web.asked.length === before + 1)
  await s.until('document.querySelectorAll(".ans section").length === 2 && document.querySelector(".ans .next button")')
  const rewritten = llm.asked.map(m => String(m.at(-1)!.content)).filter(t => t.endsWith('Last question: and when?'))
  assert.ok(rewritten.length === 2 && rewritten.some(t => t === 'Question: How many bolts does the crane need?\nLast question: and when?'), rewritten.join('\n---\n'))
  await s.key('Escape')
  await s.until('!document.querySelector(".ans")')

  // nothing here, nothing there, and what goes wrong
  await c.type('gooseberry nothing')
  await press(s, 'Search the web')
  await says('.blank', 'Nothing found on the web for “gooseberry nothing”')
  await c.type('spent')
  await s.key('Enter')
  await says('.blank', 'The web could not be searched The free searches of today are used up')
  await s.key('Escape')
  await s.until('!document.querySelector(".field .chip")')
})

test('pins a result, and leaves out a file that is not wanted', async () => {
  const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
  await c.type('salt', 'document.querySelector(".left .row b")?.innerText === "bread.txt"')
  await c.search.key('k', [mod])
  await c.search.until('document.querySelector(".acts-menu input")')
  await c.search.type('pin')
  await c.search.key('Enter')
  await until('the pin', async () => (await c.find('salt'))[0]?.item && (await c.api<{ results: { item: { pinned: boolean } }[] }>('/v1/search', 'POST', { text: 'salt' })).results[0]!.item.pinned)
  await c.type('miso', 'document.querySelector(".left .row b")?.innerText === "miso soup.txt"')
  await c.search.key('k', [mod])
  await c.search.until('document.querySelector(".acts-menu input")')
  await c.search.type('leave out')
  await c.search.key('Enter')
  await until('it to be left out', async () => !(await c.find('miso')).length)
  await c.api('/v1/settings', 'PATCH', { files: { skip: null } })
  await until('it to be back', async () => (await c.find('miso')).length)
})

test('a result can be looked at, copied, dragged and compared', async () => {
  const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
  const act = async (name: string) => {
    await c.search.run('document.querySelector(".q input").focus()')
    await c.search.key('k', [mod])
    await c.search.until('document.querySelector(".acts-menu input")')
    await c.search.type(name)
    await c.search.key('Enter')
  }
  const noted = (what: string, end: string, more?: string) => until(`"${what}" of ${end}`, async () => c.noted.some(n => n[0] === what && n[1]!.endsWith(end) && (!more || n[2] === more)))
  const drag = (what: string) => c.search.run(`document.querySelector(${JSON.stringify(what)}).dispatchEvent(new DragEvent('dragstart', { bubbles: true, cancelable: true }))`)

  await c.type('crane', 'document.querySelector(".left .row b")?.innerText === "crane plan.md"')
  await act('copy path')
  await noted('copy', 'crane plan.md')
  if (process.platform === 'darwin') {
    await act('quick look')
    await noted('look', 'crane plan.md')
    // it hears the keys that close it only while Crowler is the app in front
    assert.equal(c.noted[c.noted.findIndex(n => n[0] === 'look') - 1]?.[0], 'in front')
  }
  await drag('.left .row')
  await noted('drag', 'crane plan.md', 'with a picture')
  // without search by meaning: by the words they share
  await act('find similar')
  await c.search.until('/^Like crane plan\\.md/.test(document.querySelector(".field .chip")?.innerText)')
  await c.search.until('document.querySelector(".left .row b")?.textContent === "tide table.txt"')
  assert.deepEqual(await c.rows(), ['tide table.txt'])
  await c.search.key('Escape')
  await c.search.until('!document.querySelector(".field .chip")')

  await c.type('red door', 'document.querySelector(".left .row b")?.innerText === "red door.png"')
  await act('copy picture')
  await noted('copy picture', '320 x 200')
  await c.search.until('document.querySelector(".prev .view img")?.naturalWidth > 0')
  await drag('.prev .view img')
  await noted('drag', 'red door.png', 'with a picture')
  // and when nothing is like it, that is said
  await act('find similar')
  await c.search.until('/Nothing is like “red door\\.png”/.test(document.querySelector(".blank")?.innerText)')
  await press(c.search, 'Back to the search')
  await c.search.until('!document.querySelector(".field .chip") && document.querySelectorAll(".left .row").length > 0')
})

test('what cannot be shown takes nothing else away', async () => {
  // a file no window has shown yet
  const odd = join(c.at, 'files/Kitchen/pancakes.txt')
  writeFileSync(odd, 'Milk, eggs and flour, and some patience with the first one.\n')
  await until('the file', async () => (await c.find('patience')).length === 1)
  await c.search.run(`(() => {
    const real = window.fetch
    window.fetch = async (u, o) => {
      const r = await real(u, o)
      if (!String(u).startsWith('/v1/item/')) return r
      const v = await r.clone().json()
      return v.item?.title === 'pancakes.txt' ? Response.json({ ...v, chunks: null }) : r
    }
    window.whole = () => { window.fetch = real }
  })()`)
  await c.type('patience', 'document.querySelector(".prev .view.empty")?.innerText === "This cannot be shown here."')
  assert.deepEqual([await c.rows(), await c.search.run('document.querySelectorAll(".prev .acts button").length')], [['pancakes.txt'], 3])
  // the next one is shown as ever
  await c.type('crane', '/forty bolts/.test(document.querySelector(".prev .view")?.innerText)')
  await c.search.run('window.whole()')
  rmSync(odd)
  await until('the file to be gone', async () => !(await c.find('patience')).length)
})

test('the wall shows pictures by their shape, and narrows them', async () => {
  await c.type('')
  await press(c.search, 'Picture wall')
  await c.search.until('document.querySelectorAll(".wall .tile .fig img").length === 3')
  await c.search.until('[...document.querySelectorAll(".wall .tile .fig img")].every(i => i.complete && i.naturalWidth > 0)')
  const shapes = await c.search.run<Record<string, number>>('Object.fromEntries([...document.querySelectorAll(".wall .tile")].map(t => { const f = t.querySelector(".fig").getBoundingClientRect(); return [t.querySelector("b").innerText, f.width / f.height] }))')
  assert.ok(Math.abs(shapes['red door.png']! - 1.6) < 0.1 && Math.abs(shapes['blue tiles.png']! - 0.667) < 0.1, JSON.stringify(shapes))
  await c.type('tiles', 'document.querySelectorAll(".wall .tile").length === 1')
  await c.search.run(`document.querySelector('.wall .tile img').dispatchEvent(new DragEvent('dragstart', { bubbles: true, cancelable: true }))`)
  await until('it to be dragged', async () => c.noted.some(n => n[0] === 'drag' && n[1]!.endsWith('blue tiles.png')))
  await c.search.key('Escape')
  await c.search.until('!document.querySelector(".wall")')
})

test('a pasted picture is a question, when pictures can be compared', async () => {
  // where they cannot, this is said, and nothing breaks
  await c.search.run(`(() => { const d = new DataTransfer(); d.items.add(new File([Uint8Array.from(atob('${picture(64, 64, [200, 30, 30]).toString('base64')}'), x => x.charCodeAt(0))], 'red.png', { type: 'image/png' })); dispatchEvent(new ClipboardEvent('paste', { clipboardData: d })) })()`)
  await c.search.until('/Searching with a picture is switched off/.test(document.querySelector(".foot").innerText)')
  await wait(100)
  await c.search.run('document.querySelector(".foot .bad").click()')
})

test('any file that is dropped or pasted is a question, and a folder says where to look', async () => {
  const away = join(c.at, 'elsewhere')
  mkdirSync(away)
  for (const [name, text] of [['pier.md', 'Marta wants forty bolts for the west pier, before it floods in spring.\n'], ['empty.txt', '\n'], ['stock.txt', 'Do not boil the miso, warm it in the stock.\n']] as const) writeFileSync(join(away, name), text)
  const hold = (type: string, file: string) => c.search.send('Input.dispatchDragEvent', { type, x: 300, y: 40, data: { items: [], files: [file], dragOperationsMask: 1 } })
  const drop = async (file: string) => {
    await hold('dragEnter', file)
    await hold('dragOver', file)
    await c.search.until('/Drop a file to find things like it/.test(document.querySelector(".dropping")?.innerText)')
    await hold('drop', file)
    await c.search.until('!document.querySelector(".dropping")')
  }
  const says = (what: string, t: string) => c.search.until(`document.querySelector(${JSON.stringify(what)})?.innerText.replace(/\\s+/g, " ").includes(${JSON.stringify(t)})`)
  const rows = (...all: string[]) => c.search.until(`[...document.querySelectorAll(".left .row b")].map(b => b.textContent).sort().join() === ${JSON.stringify(all.sort().join())}`)

  await c.type('bread')
  // (the last thing that was held here was a result, on its way out)
  await c.search.run('dispatchEvent(new PointerEvent("pointerdown"))')
  await drop(join(away, 'pier.md'))
  await says('.field .chip', 'Like pier.md')
  await rows('crane plan.md', 'tide table.txt')
  assert.equal((await c.find('Marta wants')).length, 1, 'it is not kept')
  // what is alike can be narrowed, like what a search finds
  await c.search.run('[...document.querySelectorAll(".tabs [role=tab]")].find(b => b.innerText === "Files").click()')
  await rows('crane plan.md', 'tide table.txt')
  await drop(join(c.at, 'files/Kitchen'))
  await says('.within > button', 'Kitchen')
  assert.equal(await c.search.run('document.querySelector(".field .chip")'), null)
  await c.search.run('[...document.querySelectorAll(".tabs [role=tab]")][0].click()')
  await rows('bread.txt', 'miso soup.txt')
  await drop(join(away, 'stock.txt'))
  await rows('miso soup.txt')
  await drop(join(away, 'pier.md'))
  await says('.blank', 'Nothing is like “pier.md”')
  // where nothing is read from, and what has nothing in it
  await drop(away)
  await says('.blank', 'Nothing from “elsewhere” is here')
  await press(c.search, 'Look everywhere')
  await drop(join(away, 'empty.txt'))
  await says('.blank', '“empty.txt” cannot be compared Crowler finds nothing in “empty.txt” that it could compare.')
  await press(c.search, 'Back to the search')
  await c.search.until('!document.querySelector(".field .chip") && document.querySelectorAll(".left .row").length > 0')

  // from where it has no path, it is handed over
  const paste = (more: string) => c.search.run(`(() => { const d = new DataTransfer(); ${more}; dispatchEvent(new ClipboardEvent('paste', { clipboardData: d })) })()`)
  await paste('d.items.add(new File(["Salt and flour, and a night of rest."], "dough.txt", { type: "text/plain" }))')
  await says('.field .chip', 'Like dough.txt')
  await rows('bread.txt')
  await c.search.key('Escape')
  await c.search.until('!document.querySelector(".field .chip")')
  // words that bring a picture of themselves along stay words
  await paste('d.setData("text/plain", "a table"); d.items.add(new File([new Uint8Array(9)], "image.png", { type: "image/png" }))')
  await wait(150)
  assert.deepEqual([await c.search.run('document.querySelector(".field .chip, .foot .bad")'), await c.search.run('document.querySelector(".foot .note")')], [null, null])
})
