import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import type { AddressInfo } from 'node:net'
import { after, before, test } from 'node:test'
import { Crowler, press, until } from './kit'

const said = (o: object) => `<script type="application/ld+json">${JSON.stringify({ '@context': 'https://schema.org', ...o })}</script>`
const page = (title: string, head: string, text: string) => `<!doctype html><title>${title}</title>${head}<main><h1>${title}</h1><p>${text}</p></main>`
const review = (author: string, stars: number, reviewBody: string) => ({ '@type': 'Review', author, reviewBody, reviewRating: { '@type': 'Rating', ratingValue: stars } })
const pages: Record<string, string> = {
  '/': page('Made-up shop', '', 'All that boils water: see <a href="/kettle">the kettle</a>, come to <a href="/evening">the evening</a>, or read <a href="/lime">how to get rid of lime</a>.'),
  '/kettle': page('Copper kettle', said({
    '@type': 'Product', name: 'Copper kettle', brand: { '@type': 'Brand', name: 'Samovara' }, description: 'Made by hand from one sheet of copper.', aggregateRating: { '@type': 'AggregateRating', ratingValue: 4.5, ratingCount: 1200 },
    offers: { '@type': 'Offer', price: 49, priceCurrency: 'EUR', availability: 'https://schema.org/InStock', priceSpecification: { '@type': 'UnitPriceSpecification', price: 59, priceCurrency: 'EUR', priceType: 'https://schema.org/ListPrice' } },
    review: [review('Ines', 5, 'It boils before I have found a cup.'), review('Paulo', 4, 'The handle gets warm.'), review('Hanne', 3, 'It sings like a nightingale, and not only when the water boils.')],
  }), 'It boils a litre of water in two minutes, and turns itself off when it is done with that.'),
  '/evening': page('An evening of tea', said({ '@type': 'Event', name: 'An evening of tea', startDate: '2027-01-21T18:30:00+00:00', endDate: '2027-01-21T21:00:00+00:00', eventStatus: 'https://schema.org/EventScheduled', location: { '@type': 'Place', name: 'The old boathouse' }, offers: { '@type': 'Offer', price: 0, priceCurrency: 'EUR' } }), 'Six sorts of tea from six mountains, and somebody who has walked up all of them.'),
  '/lime': page('How to get rid of lime', said({ '@type': 'Article', headline: 'How to get rid of lime', author: { '@type': 'Person', name: 'Rita Lopes' }, datePublished: '2026-10-05' }), 'Fill the kettle with one part of vinegar and two parts of water, and let it stand for a night.'),
}
let c: Crowler
const s = createServer((q, r) => { const p = pages[q.url ?? '/']; if (!p) { r.writeHead(404).end(); return } r.setHeader('content-type', 'text/html; charset=utf-8'); r.end(p) })

before(async () => {
  await new Promise<void>(go => s.listen(0, '127.0.0.1', go))
  c = await Crowler.start({ settings: { sites: [{ id: 'shop', name: 'Shop', start: [`http://127.0.0.1:${(s.address() as AddressInfo).port}/`], pause_ms: 0 }] } })
  // (nobody shows the window here, and one that is put away does not look again by itself: what is typed has to be there)
  await until('the pages', async () => (await c.find('water')).length === 3 && (await c.find('six mountains')).length === 1, 60_000)
})
after(async () => { await c?.end(); s.close(); s.closeAllConnections() })

const row = '(document.querySelector(".left .row .l2")?.textContent ?? "")', known = '(document.querySelector(".known")?.innerText ?? "")'

test('how a page is rated and what it costs stands in its row, and what else it says of itself beside it', async () => {
  const p = c.search
  await c.type('copper kettle', `/4\\.5 ?\\(1.200\\) · .*49/.test(${row})`)
  await p.until(`/Samovara/.test(${known})`)
  const top = await p.run<string>('document.querySelector(".known .top").innerText.replace(/\\s+/g, " ")')
  assert.match(top, /^Product .*4\.5 ?1.200 ratings .*49.*59.* In stock$/)
  assert.equal(await p.run('getComputedStyle(document.querySelector(".known .top s")).textDecorationLine'), 'line-through')
  // two of the reviews at first, then all
  assert.equal(await p.run('document.querySelectorAll(".known blockquote").length'), 2)
  await press(p, 'All 3 reviews', '.known')
  await p.until('document.querySelectorAll(".known blockquote").length === 3')
  // it is not told once more as text
  assert.equal(await p.run('/Structured details/i.test(document.body.innerText)'), false)
})

test('what only stands in a review is found, and shown at once', async () => {
  const p = c.search
  await c.type('nightingale', '[...document.querySelectorAll(".left .row b")].map(b => b.textContent).join() === "Copper kettle"')
  await p.until('document.querySelector(".known.here mark")?.innerText === "nightingale"')
  const seen = '(() => { const [m, v] = [".known.here mark", ".view"].map(q => document.querySelector(q).getBoundingClientRect()); return m.top > v.top && m.bottom < v.bottom })()'
  await p.until(seen)
})

test('an evening says when it is, and what is only a text keeps the rest folded up', async () => {
  const p = c.search
  await c.type('six mountains', `/2027.*Free/.test(${row})`)
  await p.until(`/(18|6):30.* to (21|9):00/.test(document.querySelector(".known .top")?.innerText.replace(/\\s+/g, " "))`)
  assert.match(await p.run<string>(known), /The old boathouse/)
  assert.doesNotMatch(await p.run<string>(known), /Scheduled/i)
  await c.type('parts of vinegar', 'document.querySelector(".left .row b")?.textContent === "How to get rid of lime"')
  await p.until('/^Article.*Rita Lopes/.test(document.querySelector(".known summary")?.innerText.replace(/\\s+/g, " "))')
  assert.equal(await p.run('document.querySelector(".known details").open'), false)
})
