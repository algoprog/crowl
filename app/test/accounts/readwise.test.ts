import assert from 'node:assert/strict'
import { test } from 'node:test'
import { readwise } from '../../src/main/accounts/readers/readwise'
import { Web } from '../../src/main/accounts/web'
import { Shelf, service } from './kit'

const key = 'made-up'
const highlight = (id: number, text: string, more = {}) => ({ id, is_deleted: false, is_discard: false, is_favorite: false, text, note: null, location: id, location_type: 'page', highlighted_at: '2026-01-02T00:00:00.000Z', created_at: '2026-01-02T00:00:00.000Z', updated_at: '2026-01-02T00:00:00.000Z', tags: [], ...more })
const book = (user_book_id: number, title: string, highlights: ReturnType<typeof highlight>[], more = {}) => ({ user_book_id, is_deleted: false, title, readable_title: title, author: 'Ana Li', source: 'kindle', category: 'books', document_note: '', summary: '', readwise_url: `https://readwise.io/bookreview/${user_book_id}`, source_url: null, book_tags: [], highlights, ...more })
const saved = (id: string, title: string, more = {}) => ({ id, url: `https://read.readwise.io/new/read/${id}`, source_url: `https://news.example/${id}`, title, author: 'Bo Kim', category: 'article', location: 'later', tags: {}, site_name: 'News', created_at: '2026-01-02T00:00:00.000Z', saved_at: '2026-01-02T00:00:00.000Z', updated_at: '2026-01-02T00:00:00.000Z', notes: '', summary: '', parent_id: null, html_content: '<p>Tar &amp; rope</p><script>x</script>', ...more })

function made() {
  const world = {
    books: [book(1, 'Boats', [highlight(20, 'Second'), highlight(7, 'First', { note: 'How true', tags: [{ name: 'sea' }], is_favorite: true }), highlight(30, 'Hidden', { is_discard: true })], { book_tags: [{ name: 'craft' }] }), book(2, 'Knots', [highlight(3, 'Over, under')])],
    saved: [saved('d1', 'Mend a hull', { notes: 'For spring', summary: 'How to.', tags: { sea: { name: 'sea' } } }), saved('d2', '', { location: 'archive', summary: 'A short piece about rope. And more.' }), saved('h1', 'x', { category: 'highlight', parent_id: 'd1' }), saved('f1', 'From a feed', { location: 'feed' })],
    changed: { books: [] as object[], saved: [] as object[] },
  }
  const s = service(({ url, headers, method }) => {
    assert.deepEqual([method, url.host], ['GET', 'readwise.io'])
    if (headers.authorization !== `Token ${key}`) return new Response('', { status: 401 })
    const q = url.searchParams, page = (all: object[]) => (q.get('pageCursor') || all.length < 2 ? { results: q.get('pageCursor') ? all.slice(1) : all, nextPageCursor: null } : { results: all.slice(0, 1), nextPageCursor: 'more' })
    if (url.pathname === '/api/v2/auth/') return new Response(null, { status: 204 })
    if (url.pathname === '/api/v2/export/') return page(q.has('updatedAfter') ? world.changed.books : world.books.filter(b => !q.has('ids') || q.get('ids')!.split(',').includes(`${b.user_book_id}`)))
    if (url.pathname === '/api/v3/list/') {
      assert.notEqual(q.get('location'), 'feed')
      return page((q.has('updatedAfter') ? world.changed.saved as typeof world.saved : world.saved).filter(d => d.location === q.get('location')).map(d => (q.has('withHtmlContent') ? d : { ...d, html_content: undefined })))
    }
  })
  return { ...s, world }
}

test('knows whether a key is valid', async () => {
  const who = (k: string) => readwise.who(new Web(made().fetch, 0), k, { server: '', address: '' })
  assert.deepEqual(await who(key), { name: 'Readwise', me: '' })
  await assert.rejects(who('wrong'), /sign-in has ended/)
})

test('reads books with their highlights, and saved documents with their text', async () => {
  const s = new Shelf()
  await s.read(readwise, made().fetch, { key })
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['book:1', 'book:2', 'doc:d1', 'doc:d2'], 'whole', []])
  const b = s.item('book:1')
  assert.deepEqual([b.title, b.author, b.place, b.starred, b.parts![0]!.place], ['Boats', 'Ana Li', 'Highlights / Books', true, 'Page 7'])
  assert.equal(s.text('book:1'), 'First\nNote: How true\nTags: sea\nSecond')
  assert.deepEqual(b.extra, { highlights: 2, source: 'kindle', labels: ['craft'] })
  const d = s.item('doc:d1')
  assert.deepEqual([d.kind, d.place, s.text('doc:d1')], ['bookmark', 'Reader / Later', 'Note: For spring\nHow to.\nTar & rope'])
  assert.deepEqual(d.extra, { what: 'article', site: 'News', labels: ['sea'], link: 'https://news.example/d1' })
  assert.deepEqual([s.item('doc:d2').title, s.item('doc:d2').place], ['A short piece about rope. And more.', 'Reader / Archive'])
})

test('asks for what changed only, and sees what is gone', async () => {
  const m = made(), s = new Shelf()
  await s.read(readwise, m.fetch, { key })
  m.asked.length = 0
  await s.read(readwise, m.fetch, { key })
  assert.deepEqual([m.asked.length, s.put, s.gone], [5, [], []])

  // a change comes with only what changed; the book is made again with all it has
  m.world.books[0]!.highlights.push(highlight(40, 'Third'))
  m.world.books.pop()
  m.world.changed = { books: [book(1, 'Boats', [highlight(40, 'Third')]), book(2, 'Knots', [], { is_deleted: true })], saved: [saved('d1', 'Mend any hull')] }
  await s.read(readwise, m.fetch, { key })
  assert.deepEqual([s.put, s.gone, s.item('doc:d1').title], [['book:1', 'doc:d1'], ['book:2'], 'Mend any hull'])
  assert.ok(s.text('book:1').startsWith('First') && s.text('book:1').endsWith('Third'))

  // Reader does not say what was deleted: that shows a week later
  m.world.changed = { books: [], saved: [] }
  m.world.saved.splice(1, 1)
  const c = JSON.parse(s.cursor)
  c.at.whole = 0
  s.cursor = JSON.stringify(c)
  await s.read(readwise, m.fetch, { key })
  assert.deepEqual([s.done, s.put, s.gone], ['whole', [], ['doc:d2']])
})

test('leaves out what the user does not want, and goes on without Reader', async () => {
  const s = new Shelf()
  await s.read(readwise, made().fetch, { key, account: { skip: ['books', 'archive'] } })
  assert.deepEqual([...s.items.keys()], ['doc:d1'])
  const m = made(), other = new Shelf()
  await other.read(readwise, async (url, init) => (url.includes('/v3/') ? new Response('', { status: 403 }) : m.fetch(url, init)), { key })
  assert.deepEqual([[...other.items.keys()], other.done, other.warnings], [['book:1', 'book:2'], 'part', ['Reader could not be read.']])
})
