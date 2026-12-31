import assert from 'node:assert/strict'
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { test } from 'node:test'
import { Crowler, press, until } from './windows/kit'

/** A PDF with one line in it. */
function pdf(line: string): string {
  const text = `BT /F1 18 Tf 40 100 Td (${line}) Tj ET`
  const parts = ['<</Type/Catalog/Pages 2 0 R>>', '<</Type/Pages/Kids[3 0 R]/Count 1>>', '<</Type/Page/Parent 2 0 R/MediaBox[0 0 500 200]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>', `<</Length ${text.length}>>stream\n${text}\nendstream`, '<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>']
  let all = '%PDF-1.4\n'
  const at = parts.map((p, i) => { const from = all.length; all += `${i + 1} 0 obj\n${p}\nendobj\n`; return from })
  const table = all.length
  return `${all}xref\n0 6\n0000000000 65535 f \n${at.map(a => `${String(a).padStart(10, '0')} 00000 n \n`).join('')}trailer<</Size 6/Root 1 0 R>>\nstartxref\n${table}\n%%EOF\n`
}

// what an installed Crowler needs beside its own pages: the engine, the PDF library, and what reads words in pictures
test('the packed app finds words in a text, a PDF and a picture, and a click opens its settings', { skip: !process.env.CROWLER_APP && 'say which with CROWLER_APP=…/Crowler.app/Contents/MacOS/Crowler' }, async () => {
  const c = await Crowler.start({ files: { 'plan.txt': 'The crane stands on the west pier.', 'letter.pdf': pdf('The harbour office opens at seven.') } })
  try {
    await until('the text and the PDF', async () => (await c.find('crane')).length === 1 && (await c.find('harbour office'))[0]?.item.title === 'letter.pdf')
    const sign = await c.search.run<string>(`(() => { const c = document.createElement('canvas'); c.width = 900; c.height = 260; const x = c.getContext('2d'); x.fillStyle = '#fff'; x.fillRect(0, 0, 900, 260); x.fillStyle = '#111'; x.font = '64px sans-serif'; x.fillText('Lighthouse closed', 60, 150); return c.toDataURL('image/png').split(',')[1] })()`)
    writeFileSync(join(c.at, 'files/sign.png'), Buffer.from(sign, 'base64'))
    await until('the words in the picture', async () => (await c.find('lighthouse'))[0]?.item.title === 'sign.png', 40_000)
    await c.type('west pier', 'document.querySelector(".left .row b")?.innerText === "plan.txt"')
    assert.deepEqual(await c.search.run('window.crowler.ask("about").then(a => a.packaged)'), true)
    await press(c.search, 'Settings', '.q')
    await (await c.page('settings.html')).until('document.querySelector(".in > *")')
  } finally { await c.end() }
})
