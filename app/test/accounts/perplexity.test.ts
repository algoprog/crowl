import assert from 'node:assert/strict'
import { test } from 'node:test'
import { perplexity } from '../../src/main/accounts/readers/perplexity'
import { Web } from '../../src/main/accounts/web'
import { type Asked, Shelf, picture, service } from './kit'
import { page } from './worlds/page'

const S3 = 'https://uploads.s3.amazonaws.com'
const entry = (uuid: string, query_str: string, answer: string, more: object = {}) => ({ uuid, query_str, entry_created_datetime: '2026-05-04T10:00:00.000001', blocks: [{ intended_usage: 'plan', plan_block: { goals: [{ description: 'Searching' }] } }, { intended_usage: 'ask_text', markdown_block: { answer, chunks: [answer] } }], ...more })

function world() {
  const o = {
    user: { id: 'u1', email: 'me@acme.example' } as object | null, odd: false,
    threads: {
      boats: [
        entry('e1', 'What is on this picture?', 'A pier.', { attachments: [`${S3}/a/1.jpg?sig=x`, `${S3}/a/2.pdf?sig=x`], blocks: [{ intended_usage: 'ask_text', markdown_block: { chunks: ['A ', 'pier.'] } }, { intended_usage: 'web_results', web_result_block: { web_results: [{ name: 'our-pier.jpg', url: `${S3}/a/1.jpg?sig=x`, is_attachment: true }, { name: 'plan.pdf', url: `${S3}/a/2.pdf?sig=x`, is_attachment: true }, { name: 'A page', url: 'https://strange.example/' }] } }] }),
        entry('e2', 'Draw it', '', { media_items: [{ image: `${S3}/made.jpg?sig=x`, source: 'generation', name: 'A pier at dusk' }, { image: 'https://strange.example/found.jpg', source: 'web' }] }),
      ],
      'what-is-tar-abc': [entry('e3', 'What is tar?', 'Sticky.')],
    } as Record<string, object[]>,
    list: [{ slug: 'boats', title: 'Boats', last_query_datetime: '2026-05-04T12:00:00', collection: { title: 'Harbour' } }, { slug: 'what-is-tar-abc', title: 'What is tar?', last_query_datetime: '2026-05-03T12:00:00' }],
  }
  const s = service((a: Asked) => {
    const p = a.url.pathname
    if (a.url.host === 'uploads.s3.amazonaws.com') return picture()
    if (p === '/api/auth/session') return o.user ? { user: o.user } : {}
    if (p === '/rest/thread/list_ask_threads') return o.odd ? { threads: [] } : o.list.slice(a.json.offset as number, (a.json.offset as number) + 50)
    const all = o.threads[decodeURIComponent(p.replace('/rest/thread/', ''))], from = Number(a.url.searchParams.get('cursor') ?? 0)
    return all && { entries: all.slice(from, from + 1), has_next_page: all.length > from + 1, next_cursor: String(from + 1), thread_metadata: {} }
  })
  const inside = page('https://www.perplexity.ai', s.fetch), shelf = new Shelf()
  const read = async () => { s.asked.length = 0; await shelf.read(perplexity, s.fetch, { window: inside.window }); return s.asked.map(a => a.url.pathname) }
  return Object.assign(o, s, { inside, shelf, read })
}

test('reads questions and answers, with pictures and names of files', async () => {
  const w = world(), s = w.shelf
  assert.deepEqual(await perplexity.who(new Web(w.fetch, 0, undefined, w.inside.window), '', { server: '', address: '' }), { name: 'me@acme.example', me: 'u1' })
  await w.read()
  assert.deepEqual([s.warnings, [...s.items.keys()]], [[], ['boats', 'what-is-tar-abc']])
  const b = s.item('boats')
  assert.deepEqual([b.kind, b.title, b.place, b.author, b.url, b.modified], ['session', 'Boats', 'Harbour', 'Perplexity', 'https://www.perplexity.ai/session/boats', Date.parse('2026-05-04T10:00:00Z')])
  assert.equal(s.text('boats'), 'Me: What is on this picture?\nFiles: plan.pdf\nour-pier.jpg\nPerplexity: A pier.\nMe: Draw it\nPerplexity: A picture\nA pier at dusk')
  assert.deepEqual([...s.pictures.keys()], ['e1.0', 'e2.made0'])
  assert.ok(w.asked.every(a => a.url.host !== 'strange.example'))
})

test('asks only for what changed, and says when it is signed out or answered oddly', async () => {
  const w = world(), s = w.shelf
  await w.read()
  assert.deepEqual([await w.read(), s.put], [['/api/auth/session', '/rest/thread/list_ask_threads'], []])
  w.list[1]!.last_query_datetime = '2026-05-05T12:00:00'
  w.threads['what-is-tar-abc']!.push(entry('e4', 'Why?', 'Resin.'))
  assert.deepEqual([(await w.read()).filter(p => p.endsWith('abc')).length, s.put], [2, ['what-is-tar-abc']])
  w.odd = true
  await assert.rejects(w.read(), /Perplexity answered in a form Crowler does not know \(the list of conversations\)/)
  w.user = null
  await assert.rejects(w.read(), /sign-in has ended/)
})
