import assert from 'node:assert/strict'
import { test } from 'node:test'
import { type Message, type From, ME, plain, reader, session, talks, titleOf } from '../../src/main/accounts/service'
import { Later, Refused, SignedOut, Web, serversOf } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

test('waits when a service says so, and goes on', async () => {
  let n = 0
  const s = service(() => (n++ < 2 ? new Response('', { status: 429, headers: { 'retry-after': '0.02' } }) : { ok: true }))
  assert.deepEqual(await new Web(s.fetch, 0).json('https://x.example/a'), { ok: true })
  assert.equal(s.asked.length, 3)
})

test('asks no more when told to come back much later, signed out or refused', async () => {
  const at = (status: number, headers = {}) => new Web(service(() => new Response('', { status, headers })).fetch, 0).json('https://x.example/a')
  await assert.rejects(at(429, { 'retry-after': '3600' }), Later)
  await assert.rejects(at(403, { 'retry-after': '3600' }), Later)
  await assert.rejects(at(401), SignedOut)
  await assert.rejects(at(403), Refused)
  assert.equal(await new Web(service(() => new Response('', { status: 404 })).fetch, 0).json('https://x.example/a', { allow: [404] }), null)
})

test('a key goes to its own host only, also when an answer leads elsewhere', async () => {
  const s = service(({ url }) => {
    if (url.pathname === '/file') return new Response(null, { status: 302, headers: { location: 'https://cdn.example/f?signed=1' } })
    if (url.pathname === '/down') return new Response(null, { status: 302, headers: { location: 'http://x.example/plain' } })
    if (url.pathname === '/round') return new Response(null, { status: 307, headers: { location: '/round' } })
    return { ok: true }
  })
  const web = new Web(s.fetch, 0)
  web.sign(/^x\.example$/, { authorization: 'Bearer k' })
  await web.json('https://x.example/file', { headers: { 'x-own': 'k' } })
  assert.deepEqual(s.asked.map(a => [a.url.href, a.headers.authorization, a.headers['x-own']]), [['https://x.example/file', 'Bearer k', 'k'], ['https://cdn.example/f?signed=1', undefined, undefined]])
  await assert.rejects(web.json('https://x.example/down'), Refused)
  await assert.rejects(web.json('https://x.example/round'), Refused)
})

test('one request at a time, with a pause between', async () => {
  let now = 0, most = 0
  const s = service(async () => { most = Math.max(most, ++now); await new Promise(go => setTimeout(go, 5)); now--; return {} })
  const web = new Web(s.fetch, 40), t = performance.now()
  await Promise.all([1, 2, 3, 4].map(n => web.json(`https://x.example/${n}`)))
  assert.equal(most, 1)
  assert.ok(performance.now() - t > 75)
})

test('stops while it waits', async () => {
  const stop = new AbortController(), web = new Web(service(() => new Response('', { status: 429, headers: { 'retry-after': '60' } })).fetch, 0, stop.signal)
  setTimeout(() => stop.abort(), 20)
  await assert.rejects(web.json('https://x.example/a'), { name: 'AbortError' })
})

test('a chat is cut where it was silent, the same each time', () => {
  const at = (h: number, who: string, text: string): Message => ({ id: `m${h}`, at: h * 3_600_000, who, text })
  const chat = { id: 'c1', name: 'general', group: true, people: ['Bo'], url: (m: Message) => `https://x.example/${m.id}`, place: 'Acme' }
  const all = [at(1, 'Ana', 'The kettle is broken.'), at(2, ME, 'Again?'), at(9, 'Bo', 'New kettle is here.'), at(10, 'Ana', '')]
  const { items, last } = talks(chat, all)
  assert.deepEqual(items.map(i => [i.id, i.author, i.url, i.extra?.messages]), [['c1:m1', 'Ana', 'https://x.example/m1', 2], ['c1:m9', 'Bo', 'https://x.example/m9', 1]])
  assert.equal(items[0]!.parts![0]!.text, 'Ana: The kettle is broken.\nMe: Again?')
  assert.deepEqual(items[0]!.people, ['Bo', 'Ana'])
  // read on from the last one with what is new: the same cuts
  assert.equal(last?.id, 'm9')
  const more = [...all, at(11, ME, 'Thanks!')]
  assert.deepEqual(talks(chat, more.filter(m => m.at >= last!.at)).items, talks(chat, more).items.slice(1))
  // a flood of messages makes several
  const flood = talks(chat, Array.from({ length: 100 }, (_, i) => ({ ...at(1, 'Ana', `Line ${i}`), id: `f${i}`, at: i * 1000 }))).items
  assert.deepEqual(flood.map(i => i.extra?.messages), [40, 40, 20])
})

test('a long talk with an assistant comes in parts', () => {
  const turns = Array.from({ length: 12 }, (_, i) => ({ who: i % 2 ? 'them' as const : 'me' as const, text: 'word '.repeat(1200), at: i * 1000 }))
  const s = session({ id: 't1', title: 'Boats' }, 'ChatGPT', turns)
  assert.deepEqual(s.map(i => [i.id, i.title, i.parts!.length]), [['t1', 'Boats', 6], ['t1#2', 'Boats (part 2)', 6]])
  assert.ok(s[1]!.parts![0]!.text!.startsWith('Me: word'))
})

test('html as text', () => {
  assert.equal(plain('<style>p{}</style><p>Fish &amp; chips&nbsp;<b>now</b></p><ul><li>one</li><li>two</li></ul><img src=x alt="a boat">'), 'Fish & chips now\n\n- one\n- two\na boat')
  assert.equal(titleOf('## The plan\nmore'), 'The plan')
  assert.ok(titleOf('word '.repeat(50)).length <= 90)
})

test('a server may be in a folder, or its page be typed', () => {
  assert.deepEqual(serversOf('git.example.org'), ['https://git.example.org'])
  assert.deepEqual(serversOf(' https://example.org/cloud/apps/?a=1#b '.trim()), ['https://example.org', 'https://example.org/cloud', 'https://example.org/cloud/apps'])
  assert.deepEqual(serversOf('http://example.org:8080'), ['https://example.org:8080'])
  assert.deepEqual(serversOf('http://nas.local/docs/'), ['http://nas.local', 'http://nas.local/docs'])
  assert.throws(() => serversOf('https://'))
})

test('a stranger that refuses a picture does not end the reading, the service itself does', async () => {
  const s = service(({ url }) => (url.host === 'ok.example' ? picture() : new Response('', { status: url.pathname === '/busy' ? 429 : 401, headers: { 'retry-after': '9999' } })))
  const shows = (...from: From[]) => reader({
    id: 'x', name: 'X', about: '', home: 'https://x.example', colour: '#000', version: 1, pause: 0, who: async () => null,
    async read(w) {
      w.web.sign(/^x\.example$/, { authorization: 'k' })
      const parts = []
      for (const [n, f] of from.entries()) { const got = await w.picture(`p${n}`, f); if (got) parts.push({ picture: got }) }
      await w.put({ id: 'a', kind: 'note', title: 'A', parts })
      return 'whole'
    },
  })
  const shelf = await new Shelf().read(shows('https://cdn.example/a', 'https://cdn.example/busy', 'https://cdn.example/b', 'https://ok.example/c', async () => new Uint8Array(await picture().arrayBuffer()), async () => null), s.fetch)
  assert.deepEqual([shelf.item('a').parts!.map(p => p.picture), shelf.done], [['p3', 'p4'], 'whole'])
  // after the longer pause it asked for, nothing more is asked of it
  assert.deepEqual(s.asked.map(a => a.url.href), ['https://cdn.example/a', 'https://cdn.example/busy', 'https://ok.example/c'])
  await assert.rejects(new Shelf().read(shows('https://x.example/a'), s.fetch), SignedOut)
  assert.equal((await new Shelf().read(shows('https://x.example/busy'), s.fetch)).done, 'part')
})
