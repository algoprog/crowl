import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { after, before, test } from 'node:test'
import { Crowler, until } from './kit'

const ships = `# Ships

What lay at the quay in June, each with its length.

| Ship | Metres |
| --- | ---: |
| Alcyone | 31 |
| Belle Poule | 44 |

The list is made with:

\`\`\`sh
harbour list | sort --by length
\`\`\`
`
/** Whether films can be opened here: Linux needs ffmpeg, and some editions of Windows have no player. */
const plays = process.platform === 'darwin' || (process.platform === 'win32' ? !!process.env.CROWLER_PLAYER : (() => { try { execFileSync('ffmpeg', ['-version'], { stdio: 'ignore' }); return true } catch { return false } })())
let c: Crowler
before(async () => {
  c = await Crowler.start({ files: { 'Harbour/ships.md': ships, 'Films/Summer in Brest.mp4': readFileSync(new URL('../../../crates/crowler-files/tests/films/harbour.mp4', import.meta.url)) } })
  await until('the note', async () => (await c.find('Alcyone')).length === 1, 60_000)
})
after(async () => { await c?.end() })

test('a table is drawn as one, and code as code', async () => {
  await c.type('belle poule', 'document.querySelector(".prev td mark")')
  const s = c.search
  assert.deepEqual(await s.run('[...document.querySelectorAll(".prev th")].map(h => h.textContent)'), ['Ship', 'Metres'])
  assert.deepEqual(await s.run('[...document.querySelectorAll(".prev tbody tr")].map(r => [...r.cells].map(c => c.textContent))'), [['Alcyone', '31'], ['Belle Poule', '44']])
  assert.equal(await s.run('document.querySelector(".prev pre").textContent'), 'harbour list | sort --by length')
  // what stands above it already is not said again, and no signs of Markdown are left
  const text = await s.run<string>('document.querySelector(".prev .view").innerText')
  assert.ok(/^ships\.md\s+What lay at the quay/.test(text) && !/---|```|^\|/m.test(text), text)
  const row = await s.run<string>('document.querySelector(".left .row .l2").textContent')
  assert.ok(row.includes('Belle Poule, 44') && !/---|```/.test(row), row)
})

test('a film is shown at the moment that was found, and its others beside it', { skip: !plays }, async () => {
  const s = c.search
  await until('the words in the film', async () => (await c.find('warm coat')).length === 1, 60_000)
  await c.type('warm coat', 'document.querySelector(".prev .film > img")?.naturalWidth > 0')
  assert.ok(await s.run('/^0:08 · /.test(document.querySelector(".left .row .l2").textContent)'))
  const at = () => s.run<string>('document.querySelector(".prev .pager span").textContent')
  assert.match(await at(), /^0:08 of 0:\d\d$/)
  assert.deepEqual(await s.run('[...document.querySelectorAll(".prev .strip button")].map(b => b.title)'), ['0:00', '0:04', '0:08'])
  await s.run('document.querySelector(".prev .strip button").click()')
  await s.until('/^0:00/.test(document.querySelector(".prev .pager span").textContent) && document.querySelector(".prev .film > img").naturalWidth > 0')
  await s.run('document.querySelector(".prev .pager button[aria-label=\\"Next moment\\"]").click()')
  await s.until('/^0:04/.test(document.querySelector(".prev .pager span").textContent)')
  // by its name it is shown from its beginning
  await c.type('brest', '/^0:00/.test(document.querySelector(".prev .pager span")?.textContent)')
})
